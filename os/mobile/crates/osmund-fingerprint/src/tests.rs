//! Everything that can be checked without the phone. The guard before the secure storage matters most.
use crate::guard::{self, Phone, Record};
use crate::reader::{Reader, Touches};
use crate::{elf, props::Props, sha256_file, stack, zip::Zip};
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Cursor, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

struct Dir(PathBuf);
impl Dir {
    fn new() -> Dir {
        static N: AtomicU32 = AtomicU32::new(0);
        let d = std::env::temp_dir().join(format!(
            "osfp-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&d).unwrap();
        Dir(d)
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run(program: &str, args: &[&str]) {
    assert!(
        Command::new(program)
            .args(args)
            .output()
            .unwrap()
            .status
            .success(),
        "{program} {args:?}"
    );
}

// --- the guard ---------------------------------------------------------------------------------------------

/// A persist partition with this in /ss/0.
fn persist(d: &Path, store: &[u8]) {
    let tree = d.join("tree");
    fs::create_dir_all(tree.join("ss")).unwrap();
    fs::write(tree.join("ss/0"), store).unwrap();
    let image = d.join("dev/sda1");
    let _ = fs::remove_file(&image);
    run(
        "mke2fs",
        &[
            "-q",
            "-t",
            "ext4",
            "-d",
            tree.to_str().unwrap(),
            image.to_str().unwrap(),
            "4M",
        ],
    );
}

fn phone(d: &Path) -> Phone {
    for p in ["dev", "block/sda1", "block/sdd4"] {
        fs::create_dir_all(d.join(p)).unwrap();
    }
    fs::write(
        d.join("block/sda1/uevent"),
        "DEVNAME=sda1\nPARTNAME=persist\n",
    )
    .unwrap();
    fs::write(
        d.join("block/sdd4/uevent"),
        "DEVNAME=sdd4\nPARTNAME=mfg_data\n",
    )
    .unwrap();
    fs::write(d.join("dev/sdd4"), b"calibration").unwrap();
    fs::write(d.join("mounts"), "/dev/sda9 / ext4 rw 0 0\n").unwrap();
    fs::write(d.join("boot"), "first\n").unwrap();
    persist(d, b"the store");
    Phone {
        files: d.join("files"),
        state: d.join("state"),
        run: d.join("run"),
        block: d.join("block"),
        dev: d.join("dev"),
        mounts: d.join("mounts"),
        boot_id: d.join("boot"),
        set_readonly: |dev| Ok(fs::set_permissions(dev, fs::Permissions::from_mode(0o400))?),
    }
}

fn why<T: std::fmt::Debug>(r: crate::Result<T>) -> String {
    r.unwrap_err().to_string()
}

fn answers(p: &Phone, last: &str) -> String {
    let r = Record::load(p).unwrap();
    format!(
        "\n{}\n{}\n{last}\n",
        &r.get("store")[..12],
        &r.get("mfg_data")[..12]
    )
}

fn agree(p: &Phone, typed: &str) -> crate::Result<&'static str> {
    guard::agree_with(p, &mut Cursor::new(typed.to_string()), &mut Vec::new())
}

fn agreed(d: &Path) -> Phone {
    let p = phone(d);
    guard::copy(&p).unwrap();
    agree(&p, &answers(&p, "write to the secure storage")).unwrap();
    p
}

fn restart(p: &Phone, boot: &str) {
    fs::remove_file(p.started()).unwrap();
    fs::write(&p.boot_id, boot).unwrap();
}

#[test]
fn storage_needs_copies_then_the_owner() {
    let d = Dir::new();
    let p = phone(&d.0);
    assert!(why(guard::before_storage(&p)).contains("has not agreed"));
    assert!(why(agree(&p, "")).contains("make the copies first"));
    let before = sha256_file(&d.0.join("dev/sda1")).unwrap();
    guard::copy(&p).unwrap();
    assert_eq!(fs::read(p.store()).unwrap(), b"the store");
    assert_eq!(fs::read(p.calibration()).unwrap(), b"calibration");
    assert_eq!(
        sha256_file(&d.0.join("dev/sda1")).unwrap(),
        before,
        "persist must not change"
    );
    assert!(why(guard::copy(&p)).contains("already made"));

    assert!(why(agree(&p, "\n000000000000\n")).contains("not the store/0"));
    assert!(why(agree(&p, &answers(&p, "yes"))).contains("not agreed"));
    assert!(why(agree(&p, "\n\n\nwrite to the secure storage\n")).contains("not the store/0"));
    assert!(why(guard::before_storage(&p)).contains("has not agreed"));
    assert!(!p.started().exists());

    agree(&p, &answers(&p, "write to the secure storage")).unwrap();
    assert!(why(agree(&p, "")).contains("already agreed"));
    guard::before_storage(&p).unwrap();
    assert!(p.started().exists());
}

#[test]
fn nobody_agrees_without_a_terminal() {
    // Tests, like scripts, have none
    let d = Dir::new();
    let p = phone(&d.0);
    guard::copy(&p).unwrap();
    if !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        assert!(why(guard::agree(&p)).contains("typing at a terminal"));
    }
}

#[test]
fn one_start_until_the_phone_restarts() {
    let d = Dir::new();
    let p = agreed(&d.0);
    guard::before_storage(&p).unwrap();
    guard::finished(&p);
    assert!(why(guard::before_storage(&p)).contains("already started"));
    restart(&p, "second\n");
    guard::before_storage(&p).unwrap();
}

#[test]
fn a_start_that_never_finished_costs_one_boot() {
    let d = Dir::new();
    let p = agreed(&d.0);
    guard::before_storage(&p).unwrap();
    restart(&p, "second\n");
    assert!(why(guard::before_storage(&p)).contains("never finished"));
    assert!(!p.started().exists());
    fs::write(&p.boot_id, "third\n").unwrap();
    guard::before_storage(&p).unwrap();
}

#[test]
fn a_changed_store_needs_the_owner_again() {
    let d = Dir::new();
    let p = agreed(&d.0);
    fs::write(p.store(), b"what Trusty wrote").unwrap();
    assert!(why(guard::before_storage(&p)).contains("agree again"));
    assert!(why(agree(&p, "\nno\n")).contains("not agreed"));
    agree(&p, "\nwrite to the secure storage\n").unwrap();
    guard::before_storage(&p).unwrap();
}

#[test]
fn android_having_run_stops_everything() {
    let d = Dir::new();
    let p = agreed(&d.0);
    persist(&d.0, b"Android was here");
    assert!(why(guard::before_storage(&p)).contains("Did Android run"));
    assert!(!p.started().exists());
}

#[test]
fn damage_and_mounts_stop_everything() {
    let d = Dir::new();
    let p = agreed(&d.0);
    fs::write(
        &p.mounts,
        format!("{} /mnt ext4 ro 0 0\n", p.dev.join("sda1").display()),
    )
    .unwrap();
    assert!(why(guard::before_storage(&p)).contains("persist is mounted"));
    fs::write(&p.mounts, "").unwrap();
    fs::remove_file(p.store()).unwrap();
    assert!(why(guard::before_storage(&p)).contains("is gone"));
    fs::write(p.state.join("record"), "").unwrap();
    assert!(why(guard::before_storage(&p)).contains("damaged"));
    assert!(why(guard::copy(&p)).contains("damaged"));
    assert!(stack::status(&p).contains("damaged"));
}

#[test]
fn an_empty_store_is_not_copied() {
    let d = Dir::new();
    let p = phone(&d.0);
    persist(&d.0, b"");
    assert!(why(guard::copy(&p)).contains("empty"));
    assert!(!Record::load(&p).unwrap().has("store"));
}

// --- the reader --------------------------------------------------------------------------------------------

fn touch(code: u16, value: i32) -> [u8; 24] {
    let mut e = [0; 24];
    e[16] = 3;
    e[18..20].copy_from_slice(&code.to_le_bytes());
    e[20..].copy_from_slice(&value.to_le_bytes());
    e
}
const FINGER: u16 = 0x39;

#[test]
fn touches_follow_each_finger() {
    let mut t = Touches::default();
    let sensor = [720, 2361, 120];
    let mut say = |events: &[(u16, i32)]| {
        events.iter().for_each(|(c, v)| t.event(&touch(*c, *v)));
        t.on(sensor)
    };
    assert_eq!(
        say(&[(0x2f, 0), (FINGER, 5), (0x35, 100), (0x36, 100)]),
        None
    );
    assert_eq!(
        say(&[(0x2f, 1), (0x35, 700), (0x36, 2300), (FINGER, 6)]),
        Some((700, 2300))
    );
    assert_eq!(say(&[(0x35, 730)]), Some((730, 2300)));
    assert_eq!(say(&[(0x2f, 99), (0x35, 0)]), Some((730, 2300)));
    assert_eq!(say(&[(0x2f, 1), (FINGER, -1)]), None);
}

/// fp-bridge as the reader sees it: "match" for a lit finger at an even x, "nomatch" for an odd one.
fn fake_bridge(door: UnixListener, light: PathBuf) {
    let (s, _) = door.accept().unwrap();
    let mut out = s.try_clone().unwrap();
    let mut send = |l: &str| out.write_all(format!("{l}\n").as_bytes()).unwrap();
    send("sensor 720 2361 120");
    let (mut fingers, mut running, mut left) = (vec!["7"], "", 2);
    for line in BufReader::new(s).lines().map_while(Result::ok) {
        let w: Vec<&str> = line.split(' ').collect();
        match w[0] {
            _ if !running.is_empty()
                && matches!(w[0], "auth" | "enroll" | "list" | "remove" | "unlock") =>
            {
                send("failed busy")
            }
            "list" => send(&format!("list {}", fingers.join(" "))),
            "auth" => running = "auth",
            "enroll" => running = "enroll",
            "unlock" => send("unlocked"),
            "remove" => {
                fingers.clear();
                send(&format!("removed {}", w[1]));
            }
            "cancel" if !running.is_empty() => {
                running = "";
                send("ended 5 0");
            }
            "down" => {
                assert_eq!(
                    fs::read_to_string(&light).unwrap(),
                    "1",
                    "a finger must be lit first"
                );
                send("touch 1 0");
                let good = w[1].parse::<i32>().unwrap() % 2 == 0;
                match running {
                    "auth" if good => {
                        running = "";
                        send("match 7");
                    }
                    "auth" => send("nomatch"),
                    "enroll" => {
                        left -= 1;
                        send(&format!("progress 7 {left}"));
                        if left == 0 {
                            running = "";
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

struct Desk {
    dir: Dir,
    glass: fs::File,
}

impl Desk {
    fn new(pin: &str) -> Desk {
        let dir = Dir::new();
        let at = |n: &str| dir.0.join(n);
        run("mkfifo", &[at("glass").to_str().unwrap()]);
        let glass = OpenOptions::new()
            .read(true)
            .write(true)
            .open(at("glass"))
            .unwrap();
        fs::write(at("light"), "0").unwrap();
        fs::write(
            at("checker"),
            format!("#!/bin/sh\n[ \"$(tr -d '\\0')\" = {pin} ]\n"),
        )
        .unwrap();
        fs::set_permissions(at("checker"), fs::Permissions::from_mode(0o755)).unwrap();
        let door = UnixListener::bind(at("bridge")).unwrap();
        let light = at("light");
        std::thread::spawn(move || fake_bridge(door, light));
        let r = Reader {
            socket: at("reader"),
            bridge: at("bridge"),
            owner_file: at("owner"),
            touchscreen: at("glass"),
            light: at("light"),
            pin_checker: at("checker"),
        };
        std::thread::spawn(move || r.serve());
        Desk { dir, glass }
    }
    fn ask(&self, question: &str) -> UnixStream {
        let path = self.dir.0.join("reader");
        let mut s = (0..50)
            .find_map(|_| {
                std::thread::sleep(Duration::from_millis(20));
                UnixStream::connect(&path).ok()
            })
            .unwrap();
        s.write_all(question.as_bytes()).unwrap();
        s
    }
    fn finger(&mut self, x: i32) {
        for (code, value) in [(0x2f, 0), (0x35, x), (0x36, 2361), (FINGER, 1)] {
            self.glass.write_all(&touch(code, value)).unwrap();
        }
        std::thread::sleep(Duration::from_millis(400));
        self.glass.write_all(&touch(FINGER, -1)).unwrap();
        std::thread::sleep(Duration::from_millis(200));
    }
    fn light(&self) -> String {
        fs::read_to_string(self.dir.0.join("light")).unwrap()
    }
}

fn all(mut s: UnixStream) -> String {
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let mut t = String::new();
    s.read_to_string(&mut t).unwrap();
    t
}

#[test]
fn the_reader_from_first_finger_to_forgetting() {
    let me = rustix::process::getuid().as_raw();
    if me < 1000 {
        return; // it answers people and root's setup, so this needs an ordinary user
    }
    let mut d = Desk::new("482615");
    assert_eq!(all(d.ask("verify\n\n")), "error no finger is added\n");
    assert_eq!(all(d.ask("list\n\n")), "{\"reader\": true, \"enrolled\": 0, \"x\": 720, \"y\": 2361, \"r\": 120, \"w\": 1440, \"h\": 3120, \"hbm\": true}\n");
    assert_eq!(all(d.ask("enroll\n000000\n")), "error wrong PIN\n");
    assert_eq!(all(d.ask("enroll\n\n")), "error wrong PIN\n");

    let s = d.ask("enroll\n482615\n");
    std::thread::sleep(Duration::from_millis(200));
    d.finger(720);
    d.finger(720);
    assert_eq!(
        all(s),
        "touch-down\nenroll-stage-passed 1\ntouch-up\ntouch-down\nenroll-completed\n"
    );
    assert_eq!(
        fs::read_to_string(d.dir.0.join("owner")).unwrap(),
        format!("{me}\n")
    );

    for (x, result) in [
        (720, "touch-down\nverify-match\n"),
        (721, "touch-down\nverify-no-match\n"),
        (720, "touch-down\nverify-match\n"),
    ] {
        let s = d.ask("verify\n\n");
        std::thread::sleep(Duration::from_millis(200));
        d.finger(x);
        assert_eq!(all(s), result);
        assert_eq!(d.light(), "0");
    }

    // PAM authentication via pam_exec.so: fails closed for strangers, succeeds on owner match
    let sock = d.dir.0.join("reader");
    let owner_path = d.dir.0.join("owner");
    assert_eq!(
        crate::finger::pam(&sock, &owner_path, None).unwrap(),
        std::process::ExitCode::FAILURE
    );
    assert_eq!(
        crate::finger::pam(&sock, &owner_path, Some("nobody-else")).unwrap(),
        std::process::ExitCode::FAILURE
    );
    if let Some(my_name) = crate::reader::user_name(me) {
        let sock_c = sock.clone();
        let owner_c = owner_path.clone();
        let name_c = my_name.clone();
        let h = std::thread::spawn(move || crate::finger::pam(&sock_c, &owner_c, Some(&name_c)));
        std::thread::sleep(Duration::from_millis(200));
        d.finger(720);
        assert_eq!(h.join().unwrap().unwrap(), std::process::ExitCode::SUCCESS);

        let sock_c = sock.clone();
        let owner_c = owner_path.clone();
        let h = std::thread::spawn(move || crate::finger::pam(&sock_c, &owner_c, Some(&my_name)));
        std::thread::sleep(Duration::from_millis(200));
        d.finger(721);
        assert_eq!(h.join().unwrap().unwrap(), std::process::ExitCode::FAILURE);
    }
    // The lock screen went away while waiting: the next question still works
    drop(d.ask("verify\n\n"));
    assert!(all(d.ask("list\n\n")).contains("\"enrolled\": 1"));
    assert_eq!(all(d.ask("unblock\n482615\n")), "done\n");
    assert_eq!(all(d.ask("forget\n482615\n")), "done\n");
    assert!(!d.dir.0.join("owner").exists());

    fs::write(d.dir.0.join("owner"), format!("{}\n", me + 1)).unwrap();
    assert_eq!(all(d.ask("list\n\n")), "error not allowed\n");
}

// --- files -------------------------------------------------------------------------------------------------

/// Looks a setting up the way Android's C library does.
fn find(b: &[u8], name: &str) -> Option<String> {
    let word = |at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap()) as usize;
    let mut node = 128;
    for part in name.split('.') {
        let mut at = word(node + 16);
        loop {
            if at == 0 {
                return None;
            }
            node = 128 + at;
            let n = word(node);
            let here = &b[node + 20..node + 20 + n];
            at = match (part.len(), part.as_bytes()).cmp(&(n, here)) {
                std::cmp::Ordering::Less => word(node + 8),
                std::cmp::Ordering::Greater => word(node + 12),
                std::cmp::Ordering::Equal => break,
            };
        }
    }
    let info = 128 + word(node + 4);
    assert!(b[info + 96..].starts_with(name.as_bytes()));
    let length = word(info) >> 24;
    Some(String::from_utf8(b[info + 4..info + 4 + length].to_vec()).unwrap())
}

#[test]
fn settings_are_found_and_changed() {
    let d = Dir::new();
    let mut p = Props::default();
    p.set_all("# a comment\nro.a=1\nro.b.c=two\nro.b=x=y\nvery.long=\nro.hardware=raven\n")
        .unwrap();
    let path = d.0.join("props");
    p.publish(&path).unwrap();
    p.set("ro.vendor.trusty.storage.fs_ready", "1").unwrap();
    p.set("ro.a", "changed").unwrap();
    assert!(p.set("a..b", "").is_err());
    let b = fs::read(&path).unwrap();
    for (n, v) in [
        ("ro.a", "changed"),
        ("ro.b.c", "two"),
        ("ro.b", "x=y"),
        ("very.long", ""),
        ("ro.hardware", "raven"),
        ("ro.vendor.trusty.storage.fs_ready", "1"),
    ] {
        assert_eq!(find(&b, n).as_deref(), Some(v), "{n}");
    }
    assert_eq!(find(&b, "ro.none"), None);
}

#[test]
fn a_zip_inside_a_zip() {
    let d = Dir::new();
    let at = |n: &str| d.0.join(n).display().to_string();
    let text = "the same words again and again. ".repeat(5000);
    fs::write(at("vendor.img"), &text).unwrap();
    let python = "import sys,zipfile as z\ni=z.ZipFile(sys.argv[2],'w',z.ZIP_DEFLATED);i.write(sys.argv[1],'vendor.img');i.close()\n\
                  o=z.ZipFile(sys.argv[3],'w',z.ZIP_STORED);o.writestr('x/first','1');o.write(sys.argv[2],'x/image-raven.zip');o.close()";
    run(
        "python3",
        &[
            "-I",
            "-c",
            python,
            &at("vendor.img"),
            &at("in.zip"),
            &at("out.zip"),
        ],
    );
    let outer = Zip::open(Path::new(&at("out.zip"))).unwrap();
    assert_eq!(
        outer.names().collect::<Vec<_>>(),
        ["x/first", "x/image-raven.zip"]
    );
    let inner = outer.inner("x/image-raven.zip").unwrap();
    inner.unpack("vendor.img", Path::new(&at("again"))).unwrap();
    assert_eq!(fs::read_to_string(at("again")).unwrap(), text);
    assert!(inner.unpack("nothing", Path::new(&at("no"))).is_err());
    assert!(Zip::open(Path::new(&at("vendor.img"))).is_err());
}

#[test]
fn programs_say_what_they_need() {
    let sh = elf::needs(&fs::read("/bin/sh").unwrap()).unwrap();
    assert!(
        sh.libraries.iter().any(|l| l.starts_with("libc.so")),
        "{sh:?}"
    );
    assert!(sh.interpreter.is_some());
    assert!(elf::needs(b"#!/bin/sh").is_err());
    assert!(elf::needs(&[b"\x7fELF\x02\x01".as_slice(), &[0xff; 200]].concat()).is_err());
}

#[test]
fn log_lines() {
    let line = |log: u8, level: u8| {
        [
            &[log, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, level][..],
            b"storage\0it works\n\0",
        ]
        .concat()
    };
    assert_eq!(
        stack::log_line(&line(0, 4)).as_deref(),
        Some("I storage: it works")
    );
    assert_eq!(stack::log_line(&line(0, 2)), None);
    assert_eq!(stack::log_line(&line(2, 6)), None);
    assert_eq!(stack::log_line(b"short"), None);
}

#[test]
fn biometric_provider_fails_closed_and_maps_reader_responses() {
    use crate::finger::MobileFingerprintProvider;
    use osmund_core::biometrics::{
        verify_biometric_user, BiometricCapability, BiometricKind, BiometricProvider,
        BiometricVerifyOutcome,
    };

    let d = Dir::new();
    let missing_sock = d.0.join("missing.sock");
    let owner_file = d.0.join("owner");

    // Missing socket & owner file must fail closed.
    let unavail = MobileFingerprintProvider::new(&missing_sock, &owner_file);
    assert_eq!(
        unavail.capability().unwrap(),
        BiometricCapability::unavailable(BiometricKind::Fingerprint)
    );
    assert!(unavail.enrolled_ids().unwrap().is_empty());
    assert_eq!(
        verify_biometric_user(&unavail, "root").unwrap(),
        BiometricVerifyOutcome::Unavailable
    );

    // Spawn a mock reader socket replying to `list` and `verify`.
    let sock_path = d.0.join("finger.sock");
    let listener = UnixListener::bind(&sock_path).unwrap();
    fs::write(&owner_file, "0\n").unwrap(); // uid 0 -> "root"

    let server = std::thread::spawn(move || {
        let replies = [
            "{\"reader\": true, \"enrolled\": 2, \"hbm\": true}\n",
            "{\"reader\": true, \"enrolled\": 2, \"hbm\": true}\n",
            "{\"reader\": true, \"enrolled\": 2, \"hbm\": true}\n",
            "verify-match\n",
            "verify-no-match\n",
            "verify-blocked\n",
            "verify-timeout\n",
        ];
        for reply in replies {
            let (mut conn, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(conn.try_clone().unwrap());
            let mut cmd = String::new();
            let mut pin = String::new();
            let _ = reader.read_line(&mut cmd);
            let _ = reader.read_line(&mut pin);
            conn.write_all(reply.as_bytes()).unwrap();
        }
    });

    let provider = MobileFingerprintProvider::new(&sock_path, &owner_file);
    let cap = provider.capability().unwrap();
    assert_eq!(cap.kind, BiometricKind::Fingerprint);
    assert!(cap.hardware_present);
    assert_eq!(cap.enrolled_count, 2);
    assert!(cap.hbm_illuminated);
    assert!(cap.ready);
    assert!(cap.is_usable());

    assert_eq!(
        provider.enrolled_ids().unwrap(),
        vec!["finger-0".to_string(), "finger-1".to_string()]
    );

    // Static-dispatch verification via osmund-core helper.
    assert_eq!(
        verify_biometric_user(&provider, "root").unwrap(),
        BiometricVerifyOutcome::Matched {
            id: "owner-0".to_string()
        }
    );

    // Direct provider verify outcome mappings.
    assert_eq!(
        provider.verify("root").unwrap(),
        BiometricVerifyOutcome::NoMatch
    );
    assert_eq!(
        provider.verify("root").unwrap(),
        BiometricVerifyOutcome::LockedOut
    );
    assert_eq!(
        provider.verify("root").unwrap(),
        BiometricVerifyOutcome::Cancelled
    );

    // Wrong user fails closed before touching socket.
    assert_eq!(
        provider.verify("not-the-owner").unwrap(),
        BiometricVerifyOutcome::Unavailable
    );

    server.join().unwrap();
}
