//! Whole updates on a pretend phone: a folder with its files, and stand-ins for systemd, the shell and the network.
//! The power is cut by killing the program after each change it makes to the disk, one after another.

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::{symlink, PermissionsExt};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use ed25519_dalek::SigningKey;
use osmund_update::pack::{make, Making, Rules};
use osmund_update::{bundle, disk};
use serde_json::{json, Value};

const SCREENS: &str = "usr/share/osmund/mobile/quickshell";

/// Only ever used here
fn test_key(n: u8) -> SigningKey {
    SigningKey::from_bytes(&[n; 32])
}

fn put(root: &Path, path: &str, text: &str, mode: u32) {
    let at = root.join(path);
    fs::create_dir_all(at.parent().unwrap()).unwrap();
    fs::write(&at, text).unwrap();
    fs::set_permissions(&at, fs::Permissions::from_mode(mode)).unwrap();
}

/// What version `v` of OSmund has in it.
fn files(v: u32) -> Vec<(String, String, u32)> {
    let shell = format!("#!/bin/sh\n# {v}\necho '{{\"nodes\":9000}}'\n");
    let ok = format!("#!/bin/sh\n# {v}\nexit 0\n");
    let mut out = vec![
        (
            format!("{SCREENS}/phone-session.qml"),
            format!("session {v}"),
            0o644,
        ),
        (
            format!("{SCREENS}/panels/Same.qml"),
            "the same".into(),
            0o644,
        ),
        (
            format!("{SCREENS}/panels/Only{v}.qml"),
            "a page".into(),
            0o644,
        ),
        ("usr/local/bin/osmund-shell".into(), shell, 0o755),
        ("usr/local/bin/osmund-clock".into(), ok.clone(), 0o755),
        ("usr/local/bin/osmund-modemd".into(), ok, 0o755),
        (
            "usr/lib/osmund/update-keys".into(),
            format!("{}\n", disk::hex(test_key(7).verifying_key().as_bytes())),
            0o644,
        ),
        ("usr/lib/osmund/clock".into(), format!("helper {v}"), 0o755),
        (
            "etc/osmund/modem.conf".into(),
            format!("apn = auto\n# {v}\n"),
            0o644,
        ),
        (
            "etc/osmund/mobile/foot.ini".into(),
            format!("font {v}"),
            0o644,
        ),
        (
            "etc/systemd/system/osmund-modemd.service".into(),
            "[Service]".into(),
            0o644,
        ),
        (
            "etc/systemd/system/osmund-phone.service".into(),
            "[Service]\n".into(),
            0o644,
        ),
    ];
    if v >= 2 {
        out.push((
            "etc/systemd/system/osmund-new.service".into(),
            "[Service]".into(),
            0o644,
        ));
    }
    if v == 2 {
        out.push(("usr/lib/osmund/going".into(), "goes away".into(), 0o755));
    }
    out
}

struct Phone {
    dir: tempfile::TempDir,
    bundles: PathBuf,
}

static COUNT: AtomicU32 = AtomicU32::new(0);

impl Phone {
    fn root(&self) -> PathBuf {
        self.dir.path().join("root")
    }
    /// A phone that was set up by hand with version 1.
    fn new() -> Self {
        let dir = tempfile::Builder::new().prefix("opu").tempdir().unwrap();
        let (root, bin) = (dir.path().join("root"), dir.path().join("bin"));
        for (path, text, mode) in files(1) {
            put(&root, &path, &text, mode);
        }
        put(
            &root,
            "etc/osmund/device.conf",
            "DEVICE_ID=\"google-raven\"\n",
            0o644,
        );
        put(&root, "proc/sys/kernel/random/boot_id", "boot-1\n", 0o644);
        put(
            &root,
            "proc/net/route",
            "Iface Destination\nwlan0\t00000000\t0101\n",
            0o644,
        );
        put(&root, "proc/bus/input/devices", "N: Name=\"touch\"\nB: ABS=661800000000000 3\n\nB: ABS=ff20000000000000 0\nB: ABS=260800000000003\n", 0o644);
        put(
            &root,
            "sys/class/power_supply/battery/type",
            "Battery\n",
            0o644,
        );
        put(
            &root,
            "sys/class/power_supply/battery/capacity",
            "80\n",
            0o644,
        );
        put(
            &root,
            "sys/class/power_supply/battery/status",
            "Charging\n",
            0o644,
        );
        put(
            &root,
            "run/osmund-modem/state.json",
            r#"{"modem":{"stage":"running"},"calls":[]}"#,
            0o644,
        );
        put(
            &root,
            "run/osmund/buttons.json",
            r#"{"seq":1,"screen_off":true}"#,
            0o644,
        );
        fs::create_dir_all(root.join("run/osmund-phone")).unwrap();
        fs::create_dir_all(root.join("var/lib/osmund")).unwrap();
        put(&root, "var/lib/osmund/setup-done", "1", 0o644);
        put(&root, "var/lib/osmund/setup-user", "nobody", 0o644);
        let d = dir.path().display();
        // Says what it was asked, and fails for what a test names in "broken"
        put(
            &bin,
            "systemctl",
            &format!("#!/bin/sh\necho \"$*\" >> {d}/asked\n! grep -qsxF -- \"$*\" {d}/broken\n"),
            0o755,
        );
        put(&bin, "udevadm", "#!/bin/sh\n", 0o755);
        let bundles = dir.path().join("bundles");
        fs::create_dir(&bundles).unwrap();
        Self { dir, bundles }
    }
    fn command(&self, args: &[&str]) -> Command {
        let d = self.dir.path();
        let mut c = Command::new(env!("CARGO_BIN_EXE_osmund-update"));
        c.args(args)
            .env("OSMUND_UPDATE_ROOT", self.root())
            .env("OSMUND_UPDATE_PATIENCE", "1")
            .env("OSMUND_UPDATE_SELF", "/bin/true")
            .env("OSMUND_UPDATE_HOUR", "3")
            .env("PATH", format!("{}/bin:/usr/bin:/bin", d.display()))
            .env("TMPDIR", d)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        c
    }
    fn ask_with(&self, q: &Value, more: &[u8], env: &[(&str, &str)]) -> Value {
        let mut c = self.command(&["serve"]);
        let mut child = c
            .envs(env.iter().copied())
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let _ = stdin.write_all(format!("{q}\n").as_bytes());
        let _ = stdin.write_all(more);
        drop(stdin);
        let out = child.wait_with_output().unwrap();
        serde_json::from_slice(&out.stdout).unwrap_or(Value::Null)
    }
    fn ask(&self, q: &Value) -> Value {
        self.ask_with(q, &[], &[])
    }
    fn bundle_of(
        &self,
        number: u32,
        v: u32,
        change: impl FnOnce(&Path, &mut Rules),
        keys: &[SigningKey],
    ) -> PathBuf {
        let n = COUNT.fetch_add(1, Ordering::SeqCst);
        let stage = self.bundles.join(format!("stage-{n}"));
        for (path, text, mode) in files(v) {
            put(&stage, &path, &text, mode);
        }
        let mut rules: Rules = serde_json::from_value(json!({
            "needs": [[format!("{SCREENS}/"), "shell"], ["usr/local/bin/osmund-modemd", "unit:osmund-modemd.service"]],
            "folders": [SCREENS],
            "start": ["osmund-new.service multi-user.target"],
            "tries": ["usr/local/bin/osmund-clock --help"],
        }))
        .unwrap();
        change(&stage, &mut rules);
        let out = self.bundles.join(format!("{n}.update"));
        make(
            &Making {
                root: &stage,
                rules: &rules,
                history: None,
                number: number.into(),
                name: format!("0.{number}"),
                phones: vec!["google-raven".into()],
                from: 0,
                made: 1,
                notes: vec![format!("News {number}")],
            },
            keys,
            &out,
        )
        .unwrap();
        out
    }
    fn bundle(&self, v: u32) -> PathBuf {
        self.bundle_of(v, v, |_, _| (), &[test_key(7)])
    }
    fn take(&self, file: &Path) -> Value {
        let b = fs::read(file).unwrap();
        self.ask_with(&json!({"cmd": "file", "size": b.len()}), &b, &[])
    }
    fn install(&self, file: &Path) -> Value {
        let r = self.take(file);
        if r["ok"] == true {
            self.ask(&json!({"cmd": "install"}))
        } else {
            r
        }
    }
    fn state(&self) -> Value {
        self.ask(&json!({"cmd": "state"}))
    }
    fn number(&self) -> u64 {
        self.state()["version"]["number"].as_u64().unwrap()
    }
    fn asked(&self) -> String {
        fs::read_to_string(self.dir.path().join("asked")).unwrap_or_default()
    }
    fn broken(&self, what: &str) {
        fs::write(self.dir.path().join("broken"), what).unwrap();
    }
    fn restart(&self, n: u32, env: &[(&str, &str)]) -> bool {
        put(
            &self.root(),
            "proc/sys/kernel/random/boot_id",
            &format!("boot-{n}\n"),
            0o644,
        );
        put(&self.root(), "var/lib/osmund/boot-pending", "x", 0o644);
        let _ = fs::remove_file(self.dir.path().join("asked"));
        let s = self
            .command(&["guard"])
            .envs(env.iter().copied())
            .output()
            .unwrap();
        s.status.success()
    }
    /// What programs find at the installed names.
    fn seen(&self) -> BTreeMap<String, String> {
        fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
            for e in fs::read_dir(dir).into_iter().flatten().flatten() {
                let (at, path) = (
                    e.path(),
                    e.path()
                        .strip_prefix(root)
                        .unwrap()
                        .to_str()
                        .unwrap()
                        .to_string(),
                );
                if path.starts_with("usr/lib/osmund-system")
                    || path.contains("/.")
                    || path.contains("osmund-update-")
                    || path.contains(".wants")
                    || path == "etc/osmund/device.conf"
                {
                    continue;
                }
                match fs::metadata(&at) {
                    Ok(m) if m.is_dir() => walk(root, &at, out),
                    Ok(_) => drop(out.insert(path, fs::read_to_string(&at).unwrap())),
                    Err(_) => {}
                }
            }
        }
        let mut out = BTreeMap::new();
        for top in ["usr", "etc"] {
            walk(&self.root(), &self.root().join(top), &mut out);
        }
        out
    }
    fn steps(&self) -> u32 {
        fs::read_to_string(self.dir.path().join("steps"))
            .unwrap_or_default()
            .parse()
            .unwrap_or(0)
    }
    fn is(&self, v: u32) -> bool {
        self.seen()
            == files(v)
                .into_iter()
                .map(|f| (f.0, f.1))
                .collect::<BTreeMap<_, _>>()
    }
}

#[test]
fn from_a_phone_set_up_by_hand_and_back() {
    let p = Phone::new();
    assert!(p.is(1));
    let two = known(p.bundle(2));
    assert_eq!(p.take(&two)["ok"], true);
    assert_eq!(p.state()["waiting"]["notes"], json!(["News 2"]));
    assert!(p.is(1), "nothing changes before a yes");
    assert_eq!(p.ask(&json!({"cmd": "install"})), json!({"ok": true}));
    assert!(p.is(2), "{:?}", p.seen());
    let s = p.state();
    assert_eq!(
        (&s["version"]["name"], &s["back"]["name"], &s["waiting"]),
        (&json!("0.2"), &json!("As it was before"), &Value::Null),
        "{s}"
    );
    let asked = p.asked();
    assert!(
        asked.contains("try-restart osmund-modemd.service")
            && asked.contains("start osmund-new.service")
            && asked.contains("daemon-reload"),
        "{asked}"
    );
    assert!(p
        .root()
        .join("etc/systemd/system/sysinit.target.wants/osmund-update-guard.service")
        .is_symlink());
    assert!(p.root().join("usr/lib/osmund-system/keeper").is_file());

    let three = known(p.bundle(3));
    assert_eq!(p.install(&three)["ok"], true);
    assert!(p.is(3));
    assert!(
        !p.root().join("usr/lib/osmund-system/trees/before").exists(),
        "only the one before is kept"
    );
    assert_eq!(p.ask(&json!({"cmd": "back"}))["ok"], true);
    assert!(p.is(2));
    assert_eq!(p.state()["back"]["name"], "0.3", "and forward again");
    // The same and an older one
    assert!(p.install(&two)["error"]
        .as_str()
        .unwrap()
        .contains("already"));
    let one = p.bundle_of(1, 1, |_, _| (), &[test_key(7)]);
    assert_eq!(p.take(&one)["ok"], true);
    assert_eq!(p.state()["waiting"]["older"], true);
    assert!(p.ask(&json!({"cmd": "install"}))["error"]
        .as_str()
        .unwrap()
        .contains("older"));
    assert!(p.is(2));
    assert_eq!(p.ask(&json!({"cmd": "install", "older": true}))["ok"], true);
    assert!(p.is(1));
}

#[test]
fn nothing_unsigned_damaged_or_for_others_is_opened() {
    let p = Phone::new();
    let good = fs::read(p.bundle(2)).unwrap();
    let no = |bytes: &[u8], what: &str| {
        let f = p.bundles.join("bad.update");
        fs::write(&f, bytes).unwrap();
        let r = p.install(&f);
        assert_eq!(r["ok"], false, "{what}");
        assert!(p.is(1) && p.state()["waiting"].is_null(), "{what}");
        assert!(
            !p.root().join("usr/lib/osmund-system/trees").exists(),
            "{what}: nothing was unpacked"
        );
        r["error"].as_str().unwrap().to_string()
    };
    let other = fs::read(p.bundle_of(2, 2, |_, _| (), &[test_key(9)])).unwrap();
    assert!(no(&other, "another key").contains("not signed"));
    assert!(no(b"hello", "no update at all").contains("not an OSmund update"));
    no(&good[..good.len() - 1], "cut short");
    no(&[&good[..], b"x"].concat(), "something behind it");
    // One bit anywhere: in the magic, the key, the signature, the list and the packed files
    for at in (0..good.len())
        .step_by(good.len() / 60 + 1)
        .chain([17, 20, 60, 118, 119, 121])
    {
        let mut b = good.clone();
        b[at] ^= 4;
        no(&b, &format!("a bit at {at}"));
    }
    // A key nobody trusts beside one that signed something else
    let mut b = good.clone();
    b[20..52].copy_from_slice(test_key(9).verifying_key().as_bytes());
    no(&b, "the key's name changed");
    // For another phone
    put(
        &p.root(),
        "etc/osmund/device.conf",
        "DEVICE_ID=\"fairphone\"\n",
        0o644,
    );
    let r = p.install(&p.bundle(2));
    assert!(
        r["error"].as_str().unwrap().contains("another phone"),
        "{r}"
    );
    // No key on the phone: nothing at all
    put(
        &p.root(),
        "etc/osmund/device.conf",
        "DEVICE_ID=\"google-raven\"\n",
        0o644,
    );
    put(
        &p.root(),
        "usr/lib/osmund/update-keys",
        "# none yet\n",
        0o644,
    );
    assert!(p.install(&p.bundle(2))["error"]
        .as_str()
        .unwrap()
        .contains("no key"));
}

#[test]
fn a_second_key_takes_over() {
    let p = Phone::new();
    let hex = |n| disk::hex(test_key(n).verifying_key().as_bytes());
    // Version 2, signed by the old key, brings the new one; version 3 is signed by the new one alone
    let two = p.bundle_of(
        2,
        2,
        |s, _| {
            put(
                s,
                "usr/lib/osmund/update-keys",
                &format!("{}\n{}\n", hex(7), hex(8)),
                0o644,
            )
        },
        &[test_key(7)],
    );
    let three = p.bundle_of(3, 3, |_, _| (), &[test_key(8)]);
    assert!(p.install(&three)["error"]
        .as_str()
        .unwrap()
        .contains("not signed"));
    assert_eq!(p.install(&two)["ok"], true);
    assert_eq!(p.install(&three)["ok"], true);
}

#[test]
fn lists_that_lie_go_no_further() {
    let list = |change: &dyn Fn(&mut Value)| {
        let mut v = json!({"format": 1, "phones": ["google-raven"], "number": 2, "name": "x", "packed": {"size": 1, "sha256": "a".repeat(64)},
            "files": [{"path": "usr/lib/osmund/x", "size": 1, "sha256": "a".repeat(64), "mode": 0o755}]});
        change(&mut v);
        let head = bundle::head(v.to_string().as_bytes(), &[test_key(7)]);
        bundle::read_head(&mut head.as_slice(), &[test_key(7).verifying_key()]).map(|_| ())
    };
    assert!(list(&|_| ()).is_ok());
    for (what, change) in [
        (
            "path",
            Box::new(|v: &mut Value| v["files"][0]["path"] = json!("etc/shadow"))
                as Box<dyn Fn(&mut Value)>,
        ),
        (
            "up",
            Box::new(|v| v["files"][0]["path"] = json!("usr/lib/osmund/../../../etc/shadow")),
        ),
        (
            "setuid",
            Box::new(|v| v["files"][0]["mode"] = json!(0o4755)),
        ),
        (
            "writable",
            Box::new(|v| v["files"][0]["mode"] = json!(0o777)),
        ),
        (
            "hash",
            Box::new(|v| v["files"][0]["sha256"] = json!("../x")),
        ),
        (
            "huge",
            Box::new(|v| v["files"][0]["size"] = json!(1_u64 << 40)),
        ),
        ("zero", Box::new(|v| v["number"] = json!(0))),
        ("format", Box::new(|v| v["format"] = json!(2))),
        (
            "twice",
            Box::new(|v| {
                let f = v["files"][0].clone();
                v["files"] = json!([f, f]);
            }),
        ),
        (
            "in a file",
            Box::new(|v| {
                let mut f = v["files"][0].clone();
                f["path"] = json!("usr/lib/osmund/x/y");
                v["files"] = json!([v["files"][0], f]);
            }),
        ),
        (
            "needs",
            Box::new(|v| v["files"][0]["needs"] = json!("unit:ssh.service")),
        ),
        (
            "start",
            Box::new(|v| v["start"] = json!(["ssh.service multi-user.target"])),
        ),
        (
            "folder",
            Box::new(|v| v["folders"] = json!(["usr/lib/osmund"])),
        ),
        ("tries", Box::new(|v| v["tries"] = json!(["bin/sh -c x"]))),
    ] {
        assert!(list(&change).is_err(), "{what}");
    }
    // Lengths that promise more than there is take no memory and no time
    let mut b = bundle::MAGIC.to_vec();
    b.extend(1_u32.to_le_bytes());
    b.extend([0; 96]);
    b.extend(u32::MAX.to_le_bytes());
    assert!(bundle::read_head(&mut b.as_slice(), &[test_key(7).verifying_key()]).is_err());
}

#[test]
fn what_people_changed_stays_theirs() {
    let p = Phone::new();
    put(&p.root(), "etc/osmund/modem.conf", "apn = mine\n", 0o600);
    assert_eq!(p.install(&p.bundle(2))["ok"], true);
    let read = |f: &str| fs::read_to_string(p.root().join(f)).unwrap();
    assert_eq!(read("etc/osmund/modem.conf"), "apn = mine\n");
    assert_eq!(
        p.state()["kept"],
        json!(["etc/osmund/mobile/foot.ini", "etc/osmund/modem.conf"])
    );
    assert_eq!(
        read("etc/osmund/mobile/foot.ini"),
        "font 1",
        "one nobody has in a list of old versions counts as changed"
    );
    // Edited through the link, as an editor does
    let p = Phone::new();
    for f in ["etc/osmund/modem.conf", "etc/osmund/mobile/foot.ini"] {
        fs::remove_file(p.root().join(f)).unwrap();
    }
    assert_eq!(p.install(&p.bundle(2))["ok"], true);
    assert!(p.root().join("etc/osmund/modem.conf").is_symlink());
    fs::write(p.root().join("etc/osmund/modem.conf"), "apn = edited\n").unwrap();
    fs::remove_file(p.root().join("etc/osmund/mobile/foot.ini")).unwrap();
    // And a program put there by hand is taken over, but is there again on the way back
    fs::remove_file(p.root().join("usr/lib/osmund/clock")).unwrap();
    put(&p.root(), "usr/lib/osmund/clock", "by hand", 0o755);
    assert_eq!(p.install(&p.bundle(3))["ok"], true);
    assert_eq!(
        fs::read_to_string(p.root().join("etc/osmund/modem.conf")).unwrap(),
        "apn = edited\n"
    );
    assert!(
        !p.root().join("etc/osmund/mobile/foot.ini").exists(),
        "taken away stays away"
    );
    assert_eq!(
        fs::read_to_string(p.root().join("usr/lib/osmund/clock")).unwrap(),
        "helper 3"
    );
    assert_eq!(p.ask(&json!({"cmd": "back"}))["ok"], true);
    assert_eq!(
        fs::read_to_string(p.root().join("usr/lib/osmund/clock")).unwrap(),
        "by hand"
    );
}

/// Installs version 2 on phones set up by hand where nothing was changed, so that every file is taken over.
fn plain() -> (Phone, PathBuf) {
    let p = Phone::new();
    let b = p.bundle_of(2, 2, |_, _| (), &[test_key(7)]);
    (p, known(b))
}

/// The same update again, with the old settings files named in it.
fn known(b: PathBuf) -> PathBuf {
    let keys = [test_key(7)];
    let bytes = fs::read(&b).unwrap();
    let head = bundle::read_head(&mut bytes.as_slice(), &[keys[0].verifying_key()]).unwrap();
    let mut m = head.manifest;
    for f in &mut m.files {
        for v in 1..4 {
            if let Some(o) = files(v).into_iter().find(|o| o.0 == f.path) {
                f.was.push(
                    disk::pour(&mut o.1.as_bytes(), &mut std::io::sink())
                        .unwrap()
                        .1,
                );
            }
        }
    }
    let mut out = bundle::head(&serde_json::to_vec(&m).unwrap(), &keys);
    out.extend(&bytes[usize::try_from(head.length).unwrap()..]);
    fs::write(&b, out).unwrap();
    b
}

/// Cuts the power after every change `go` makes, and looks each time at what the phone then is.
fn cut(what: &str, before: &(dyn Fn() -> (Phone, PathBuf) + Sync), go: &Value, old: u32, new: u32) {
    let (p, _b) = before();
    let steps = p.dir.path().join("steps");
    let steps = steps.to_str().unwrap();
    assert_eq!(
        p.ask_with(go, &[], &[("OSMUND_UPDATE_STEPS", steps)])["ok"],
        true,
        "{what}"
    );
    let all = p.steps();
    assert!(all > 10 && p.is(new), "{what}: {all}");
    let next = AtomicU32::new(1);
    let switched = AtomicU32::new(0);
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| loop {
                let n = next.fetch_add(1, Ordering::SeqCst);
                if n > all {
                    return;
                }
                let (p, _b) = before();
                let r = p.ask_with(go, &[], &[("OSMUND_UPDATE_CUT", &n.to_string())]);
                let why = format!("{what}: cut after change {n} of {all}");
                // Whole at the moment of the cut: never a bit of each
                assert!(p.is(old) || p.is(new), "{why}: {:?}", p.seen());
                // At the next start it is one or the other, and nothing is left half done. A cut in there as well
                if n.is_multiple_of(3) {
                    p.restart(2, &[("OSMUND_UPDATE_CUT", &(n % 7 + 1).to_string())]);
                    assert!(p.is(old) || p.is(new), "{why}, and then at the start");
                }
                assert!(p.restart(3, &[]), "{why}: the start");
                let now_new = p.is(new);
                assert!(now_new || p.is(old), "{why}: {:?}", p.seen());
                if now_new {
                    switched.fetch_add(1, Ordering::SeqCst);
                } else {
                    assert_ne!(r["ok"], true, "{why}: it had said that it was done");
                }
                let s = p.state();
                assert_eq!(s["restart"], false, "{why}");
                // And the phone can still be updated
                let b = known(p.bundle_of(9, 3, |_, _| (), &[test_key(7)]));
                assert_eq!(p.install(&b)["ok"], true, "{why}");
                assert!(p.is(3), "{why}: {:?}", p.seen());
            });
        }
    });
    let n = switched.load(Ordering::SeqCst);
    println!("{what}: {all} cuts, {n} of them after the update counted");
    assert!(n > 0 && n < all);
}

fn waiting() -> (Phone, PathBuf) {
    let (p, b) = plain();
    assert_eq!(p.take(&b)["ok"], true);
    (p, b)
}

#[test]
fn the_power_goes_at_every_step_of_the_first_update() {
    cut("first update", &waiting, &json!({"cmd": "install"}), 1, 2);
}

#[test]
fn the_power_goes_at_every_step_of_a_later_update() {
    let before = || {
        let (p, b) = plain();
        assert_eq!(p.install(&b)["ok"], true);
        let b = known(p.bundle(3));
        assert_eq!(p.take(&b)["ok"], true);
        (p, b)
    };
    cut("later update", &before, &json!({"cmd": "install"}), 2, 3);
}

#[test]
fn the_power_goes_at_every_step_of_going_back() {
    let before = || {
        let (p, b) = plain();
        assert_eq!(p.install(&b)["ok"], true);
        (p, b)
    };
    cut("going back", &before, &json!({"cmd": "back"}), 2, 1);
}

#[test]
fn what_does_not_work_is_taken_back() {
    // Its screens don't load
    let (p, _) = plain();
    let b = p.bundle_of(
        2,
        2,
        |s, _| {
            put(
                s,
                "usr/local/bin/osmund-shell",
                "#!/bin/sh\necho 'no such page' >&2\nexit 1\n",
                0o755,
            )
        },
        &[test_key(7)],
    );
    let r = p.install(&b);
    assert!(r["error"].as_str().unwrap().contains("no such page"), "{r}");
    assert!(p.is(1) && !p.asked().contains("restart"));
    // They load, and nothing is on them
    let b = p.bundle_of(
        2,
        2,
        |s, _| {
            put(
                s,
                "usr/local/bin/osmund-shell",
                "#!/bin/sh\necho '{\"nodes\":3}'\n",
                0o755,
            )
        },
        &[test_key(7)],
    );
    assert_eq!(p.install(&b)["ok"], false);
    // A program that doesn't start
    let b = p.bundle_of(
        2,
        2,
        |s, _| {
            put(
                s,
                "usr/local/bin/osmund-clock",
                "#!/bin/sh\nexit 3\n",
                0o755,
            )
        },
        &[test_key(7)],
    );
    assert!(p.install(&b)["error"]
        .as_str()
        .unwrap()
        .contains("osmund-clock"));
    assert!(p.is(1));
    // A service that doesn't come back after the switch
    let (p, b) = plain();
    p.broken("try-restart osmund-modemd.service");
    let r = p.install(&b);
    assert!(
        r["error"].as_str().unwrap().contains("Everything is back"),
        "{r}"
    );
    assert!(p.is(1));
    let s = p.state();
    assert_eq!(
        (&s["failed"]["name"], &s["wrong"]),
        (&json!("0.2"), &json!(true))
    );
    assert!(
        !p.root()
            .join("etc/systemd/system/multi-user.target.wants/osmund-new.service")
            .is_symlink(),
        "what it switched on is off again"
    );
    // The modem was there before, and isn't after: a pretend service that breaks it
    let (p, b) = plain();
    put(&p.dir.path().join("bin"), "systemctl", &format!("#!/bin/sh\ncase \"$*\" in 'try-restart osmund-modemd.service') echo '{{}}' > {}/run/osmund-modem/state.json ;; esac\n", p.root().display()), 0o755);
    let r = p.install(&b);
    assert!(
        r["error"].as_str().unwrap().contains("phone network"),
        "{r}"
    );
    assert!(p.is(1));
}

#[test]
fn it_waits_for_calls_alarms_and_the_battery() {
    let (p, b) = plain();
    assert_eq!(p.take(&b)["ok"], true);
    let now = i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs(),
    )
    .unwrap();
    let root = p.root();
    let reasons = |what: &str| {
        let r = p.ask(&json!({"cmd": "install"}));
        assert!(p.is(1), "{what}");
        r["wait"].as_array().map_or(Vec::new(), |w| {
            w.iter()
                .map(|w| w["id"].as_str().unwrap().to_string())
                .collect::<Vec<_>>()
        })
    };
    let calm = r#"{"modem":{"stage":"running"},"calls":[]}"#;
    put(
        &root,
        "run/osmund-modem/state.json",
        r#"{"modem":{"stage":"running"},"calls":[{"state":"active"}]}"#,
        0o644,
    );
    assert_eq!(reasons("a call"), ["call"]);
    fs::remove_file(root.join("run/osmund-modem/state.json")).unwrap();
    assert_eq!(reasons("nobody can tell"), ["call"]);
    put(&root, "run/osmund-modem/state.json", calm, 0o644);
    put(
        &root,
        "run/osmund-phone/telephony.json",
        r#"{"call":{"ringing":true}}"#,
        0o644,
    );
    assert_eq!(reasons("ringing"), ["call"]);
    fs::remove_file(root.join("run/osmund-phone/telephony.json")).unwrap();
    put(
        &root,
        "run/osmund-phone/clock.json",
        r#"{"rings":[{"id":1}]}"#,
        0o644,
    );
    put(
        &root,
        "run/osmund-phone/clock-next",
        &format!("{}\n", now + 500),
        0o644,
    );
    put(
        &root,
        "sys/class/power_supply/battery/capacity",
        "9\n",
        0o644,
    );
    put(
        &root,
        "run/osmund-phone/apps.json",
        r#"{"apps":[{"id":1}]}"#,
        0o644,
    );
    assert_eq!(reasons("three"), ["ringing", "alarm", "battery"]);
    put(
        &root,
        "run/osmund-phone/clock-next",
        &format!("{}\n", now + 700),
        0o644,
    );
    assert_eq!(reasons("later than ten minutes"), ["ringing", "battery"]);
    // No shell that can be changed: the session has to start again, and apps would close
    let r = p.ask(&json!({"cmd": "install", "anyway": ["ringing", "battery"]}));
    assert_eq!(r["wait"][0]["id"], "apps", "{r}");
    assert!(p.is(1));
    // Never by itself
    assert_eq!(p.ask(&json!({"cmd": "how", "how": "night"}))["ok"], true);
    assert!(p.command(&["round"]).status().unwrap().success());
    assert!(p.is(1));
    assert_eq!(
        p.ask(&json!({"cmd": "install", "anyway": ["ringing", "battery", "apps"]}))["ok"],
        true
    );
    assert!(p.is(2));
}

/// Answers for the program that changes shells, and counts.
fn keeper(p: &Phone, good: bool) -> std::sync::Arc<AtomicU32> {
    let n = std::sync::Arc::new(AtomicU32::new(0));
    let count = n.clone();
    let door = UnixListener::bind(p.root().join("run/osmund-phone/shell-keeper.sock")).unwrap();
    std::thread::spawn(move || {
        for s in door.incoming().flatten() {
            let mut line = String::new();
            let _ = BufReader::new(&s).read_line(&mut line);
            let r = if line.trim() != "change" {
                json!({"ok": true})
            } else {
                count.fetch_add(1, Ordering::SeqCst);
                json!({"ok": good, "error": "the new lock screen did not appear"})
            };
            let _ = writeln!(&s, "{r}");
        }
    });
    n
}

#[test]
fn the_shell_changes_with_apps_open() {
    let (p, b) = plain();
    let n = keeper(&p, true);
    put(
        &p.root(),
        "run/osmund-phone/apps.json",
        r#"{"apps":[{"id":1}]}"#,
        0o644,
    );
    assert_eq!(p.install(&b)["ok"], true);
    assert_eq!(n.load(Ordering::SeqCst), 1);
    assert!(
        p.is(2) && !p.asked().contains("restart osmund-phone"),
        "{}",
        p.asked()
    );
    // One that doesn't come up
    let (p, b) = plain();
    let n = keeper(&p, false);
    let r = p.install(&b);
    assert!(
        r["error"]
            .as_str()
            .unwrap()
            .contains("lock screen did not appear"),
        "{r}"
    );
    assert!(p.is(1) && !p.asked().contains("restart osmund-phone"));
    assert_eq!(
        n.load(Ordering::SeqCst),
        1,
        "the old one was never gone, so nothing is changed back"
    );
}

#[test]
fn what_needs_a_restart_is_kept_after_a_good_one() {
    let with_restart = |p: &Phone| {
        known(p.bundle_of(
            2,
            2,
            |_, r| {
                r.needs
                    .insert(0, ("usr/lib/osmund/".into(), "phone".into()))
            },
            &[test_key(7)],
        ))
    };
    let door = |p: &Phone| {
        put(
            &p.root(),
            "etc/osmund/mobile/compositor.conf",
            "exec sway",
            0o644,
        )
    };
    // Good
    let (p, _) = plain();
    door(&p);
    assert_eq!(p.install(&with_restart(&p))["ok"], true);
    assert_eq!(p.state()["restart"], true);
    assert!(p.ask(&json!({"cmd": "back"}))["error"]
        .as_str()
        .unwrap()
        .contains("Restart the phone first"));
    assert!(p.restart(2, &[]));
    assert!(
        !p.root().join("var/lib/osmund/boot-pending").exists(),
        "or the rescue would keep the next start from taking it back"
    );
    assert_eq!(p.number(), 2);
    assert!(p.command(&["settle"]).status().unwrap().success());
    assert_eq!(
        (&p.state()["restart"], &p.state()["back"]["number"]),
        (&json!(false), &json!(0))
    );
    assert!(p.restart(3, &[]) && p.number() == 2);
    // The start never says that it went well: the next one has the old version
    let (p, _) = plain();
    door(&p);
    assert_eq!(p.install(&with_restart(&p))["ok"], true);
    assert!(p.restart(2, &[]) && p.number() == 2);
    assert!(p.restart(3, &[]));
    assert!(
        p.asked().contains("--force reboot"),
        "systemd had read the new files already"
    );
    p.restart(4, &[]);
    assert!(
        p.seen().iter().all(|(k, v)| k.contains("compositor.conf")
            || files(1).iter().any(|f| f.0 == *k && f.1 == *v)),
        "{:?}",
        p.seen()
    );
    assert!(p.state()["failed"]["why"]
        .as_str()
        .unwrap()
        .contains("did not come up"));
    // It comes up, and the modem doesn't
    let (p, _) = plain();
    door(&p);
    assert_eq!(p.install(&with_restart(&p))["ok"], true);
    assert!(p.restart(2, &[]));
    put(
        &p.root(),
        "run/osmund-modem/state.json",
        r#"{"modem":{"stage":"sim"},"calls":[]}"#,
        0o644,
    );
    let out = p.command(&["settle"]).output().unwrap();
    assert!(
        out.status.success() && p.asked().contains("--force reboot"),
        "{}",
        p.asked()
    );
    assert_eq!(p.number(), 0);
}

#[test]
fn graphics_and_drivers_come_along_for_the_right_kernel() {
    let with = |p: &Phone, kernel: &str, magic: &str| {
        let (folder, text) = (
            format!("usr/lib/modules/{kernel}/extra"),
            format!("ELF vermagic={magic} SMP\0"),
        );
        let b = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            p.bundle_of(
                2,
                2,
                |s, r| {
                    put(s, &format!("{folder}/lwis.ko"), &text, 0o644);
                    put(s, "opt/osmund-mesa/lib/libEGL.so.1", "a library", 0o644);
                    put(s, "opt/osmund-mesa/lib/libEGL.so", "a library", 0o644);
                    r.folders.push("opt/osmund-mesa".into());
                    r.needs
                        .push(("usr/lib/modules/".into(), "drivers phone".into()));
                },
                &[test_key(7)],
            )
        }));
        b.ok().map(known)
    };
    let (p, _) = plain();
    put(
        &p.root(),
        "proc/sys/kernel/osrelease",
        "7.4.0-osmund\n",
        0o644,
    );
    put(
        &p.root(),
        "usr/lib/modules/7.4.0-osmund/extra/lwis.ko",
        "by hand",
        0o644,
    );
    put(&p.root(), "opt/osmund-mesa/old", "by hand", 0o644);
    put(
        &p.dir.path().join("bin"),
        "depmod",
        &format!(
            "#!/bin/sh\necho \"depmod $*\" >> {}/asked\n",
            p.dir.path().display()
        ),
        0o755,
    );
    // One that says it is for another kernel than its folder can't even be made
    assert!(with(&p, "7.4.0-osmund", "7.3.0").is_none());
    let r = p.install(&with(&p, "7.5.0-osmund", "7.5.0-osmund").unwrap());
    assert!(
        r["error"].as_str().unwrap().contains("another kernel"),
        "{r}"
    );
    assert_eq!(
        p.install(&with(&p, "7.4.0-osmund", "7.4.0-osmund").unwrap())["ok"],
        true
    );
    let at = |f: &str| fs::read_to_string(p.root().join(f)).unwrap_or_default();
    assert!(at("usr/lib/modules/7.4.0-osmund/extra/lwis.ko").contains("vermagic"));
    assert_eq!(
        at("opt/osmund-mesa/lib/libEGL.so") + &at("opt/osmund-mesa/old"),
        "a library"
    );
    assert!(p.asked().contains("-a 7.4.0-osmund"));
    assert_eq!(p.state()["restart"], true, "drivers are loaded at a start");
    // That start goes wrong twice: the old drivers are back, and so is their list
    assert!(p.restart(2, &[]) && p.restart(3, &[]));
    assert_eq!(
        at("usr/lib/modules/7.4.0-osmund/extra/lwis.ko") + &at("opt/osmund-mesa/old"),
        "by handby hand"
    );
    assert!(p.asked().contains("-a 7.4.0-osmund"), "{}", p.asked());
}

#[test]
fn a_service_that_was_switched_off_gets_its_name_back() {
    let (p, b) = plain();
    assert_eq!(p.install(&b)["ok"], true);
    let at = p.root().join("etc/systemd/system/osmund-modemd.service");
    fs::remove_file(&at).unwrap(); // what "systemctl disable" does
    assert!(p.restart(2, &[]));
    assert!(at.exists());
}

#[test]
fn a_changed_screens_folder_comes_along_whole() {
    let (p, b) = plain();
    put(
        &p.root(),
        &format!("{SCREENS}/Mine.qml"),
        "tried by hand",
        0o644,
    );
    symlink("Mine.qml", p.root().join(SCREENS).join("Link.qml")).unwrap();
    assert_eq!(p.install(&b)["ok"], true);
    assert!(p.is(2), "nothing of the old screens is mixed in");
    assert_eq!(p.ask(&json!({"cmd": "back"}))["ok"], true);
    assert_eq!(
        fs::read_to_string(p.root().join(SCREENS).join("Link.qml")).unwrap(),
        "tried by hand"
    );
}

#[test]
fn from_the_feed_at_night() {
    let (p, b) = plain();
    let feed = p.dir.path().join("feed.json");
    let url = |f: &Path| format!("file://{}", f.display());
    let list = b.with_extension("update-list");
    let bytes = fs::read(&b).unwrap();
    let n = bundle::read_head(&mut bytes.as_slice(), &[test_key(7).verifying_key()])
        .unwrap()
        .length;
    fs::write(&list, &bytes[..usize::try_from(n).unwrap()]).unwrap();
    let release = |number: u32, head: &Path, whole: &Path| {
        json!({"tag_name": format!("mobile-v0.{number}"), "assets": [
        {"name": "osmund-mobile-google-raven.update-list", "browser_download_url": url(head)},
        {"name": "osmund-mobile-google-raven.update", "browser_download_url": url(whole)}]})
    };
    // The newest in the feed is signed by nobody we know: it is passed over
    let bad = p.bundle_of(5, 3, |_, _| (), &[test_key(9)]);
    fs::write(&feed, json!([release(5, &bad.with_extension("update-list"), &bad), {"tag_name": "linux-v9"}, release(2, &list, &b)]).to_string()).unwrap();
    let env = [
        ("OSMUND_UPDATE_FEED", url(&feed)),
        ("OSMUND_UPDATE_PROTOCOL", "=file".to_string()),
    ];
    let round = |hour: &str| {
        assert!(p
            .command(&["round"])
            .envs(env.iter().map(|(a, b)| (*a, b.as_str())))
            .env("OSMUND_UPDATE_HOUR", hour)
            .status()
            .unwrap()
            .success())
    };
    round("3");
    let s = p.state();
    assert_eq!(
        (&s["waiting"]["number"], &s["waiting"]["ready"]),
        (&json!(2), &json!(false)),
        "{s}"
    );
    assert!(p.is(1), "it asks unless told otherwise");
    p.ask(&json!({"cmd": "how", "how": "night"}));
    round("14");
    assert!(p.is(1), "not in the day");
    put(
        &p.root(),
        "sys/class/power_supply/battery/status",
        "Discharging\n",
        0o644,
    );
    round("3");
    assert!(p.is(1), "not without the charger");
    put(
        &p.root(),
        "sys/class/power_supply/battery/status",
        "Charging\n",
        0o644,
    );
    put(
        &p.root(),
        "proc/net/route",
        "Iface Destination\nrmnet0\t00000000\t0101\n",
        0o644,
    );
    round("3");
    assert!(p.is(1), "not over mobile data");
    put(
        &p.root(),
        "proc/net/route",
        "Iface Destination\nwlan0\t00000000\t0101\n",
        0o644,
    );
    round("3");
    assert!(p.is(2), "{}", p.state());
    assert!(p.state()["note"].as_str().unwrap().contains("in the night"));
    // Back by hand: the night leaves it alone from then on
    assert_eq!(p.ask(&json!({"cmd": "back"}))["ok"], true);
    let q = json!({"cmd": "look"});
    p.ask_with(
        &q,
        &[],
        &[
            ("OSMUND_UPDATE_FEED", &env[0].1),
            ("OSMUND_UPDATE_PROTOCOL", "=file"),
        ],
    );
    assert_eq!(p.state()["waiting"]["number"], 2);
    round("3");
    assert!(p.is(1));
}
