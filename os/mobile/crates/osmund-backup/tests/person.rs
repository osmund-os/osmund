//! Whole backups of a pretend person, put back on the same phone and on another one, and what a damaged, a strange or a
//! hostile file can do: nothing.

use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use osmund_backup::seal::{Key, Reader, Recipe, Writer};
use serde_json::{json, Value};

const PASS: &str = "four words in a row";

struct Person {
    dir: tempfile::TempDir,
}

impl Person {
    fn empty() -> Self {
        let dir = tempfile::Builder::new().prefix("obk").tempdir().unwrap();
        let p = Self { dir };
        for d in ["run", "bin", "root/etc", "home/Documents", "home/Pictures"] {
            fs::create_dir_all(p.at(d)).unwrap();
        }
        // The store: gives what is in "store", and writes down what it gets
        p.put("bin/telephony", &format!("#!/bin/bash\ncd {}\nif [ \"$1\" = copy ]; then shift; for k in \"$@\"; do grep -s \"\\\"kind\\\":\\\"$k\\\"\" store; done; exit 0; fi\ncat > got; shift; echo \"$*\" > got-kinds\necho '{{\"ok\":true,\"contacts\":1,\"calls\":1,\"texts\":2}}'\n", p.dir.path().display()));
        // NetworkManager, with one network
        p.put("bin/nmcli", &format!("#!/bin/bash\ncd {}\ncase \"$*\" in *'TYPE,UUID connection'*) cat networks 2>/dev/null ;; *802-11-wireless.ssid*) echo Home ;; *key-mgmt*) echo wpa-psk ;; *psk*) echo 'open sesame' ;; *edit*) echo \"$*\" >> nm-asked; cat >> nm-said ;; esac\n", p.dir.path().display()));
        p.put(
            "bin/tailscale",
            &format!(
                "#!/bin/bash\necho \"$*\" >> {0}/sent; cp \"$4\" {0}/arrived\n",
                p.dir.path().display()
            ),
        );
        for b in ["telephony", "nmcli", "tailscale"] {
            fs::set_permissions(p.at("bin").join(b), fs::Permissions::from_mode(0o755)).unwrap();
        }
        p.put(
            "root/etc/machine-id",
            &format!("{}\n", p.dir.path().display()),
        );
        p
    }
    fn full() -> Self {
        let p = Self::empty();
        p.put("store", "{\"kind\":\"contacts\",\"name\":\"Ann\"}\n{\"kind\":\"calls\",\"number\":\"1\"}\n{\"kind\":\"texts\",\"text\":\"hello\"}\n{\"kind\":\"texts\",\"text\":\"again\"}\n");
        p.put("networks", "802-11-wireless:abc\n802-3-ethernet:def\n");
        for (f, t) in [
            (".config/osmund/look", "light\n"),
            (".config/osmund/keyboard.json", "{\"size\":1}"),
            (".config/osmund/volume/media", "40"),
            (".config/osmund/home-grid.json", "{\"grid\":1}"),
            (".config/osmund/display-safe-areas.json", "{\"displays\":[]}"),
            (".config/osmund/assistant.key", "sk-secret"),
            (".config/osmund/new-thing.json", "who knows"),
            (".claude/.credentials.json", "{\"token\":1}"),
            (".local/share/osmund/keyboard/learned.json", "{\"words\":{\"brill\":{\"shown\":\"brill\",\"times\":4}},\"pairs\":{\"so\":{\"brill\":2}},\"emoji\":[\"x\"]}"),
            (".local/share/osmund/clock.json", "{\"alarms\":[{\"id\":4,\"hour\":7,\"minute\":30,\"label\":\"Up\",\"days\":[1,2],\"sound\":\"bells\",\"on\":true,\"snooze\":9,\"since\":5,\"snoozed\":null}],\"cities\":[\"Asia/Tokyo\"],\"last_id\":4}"),
            (".local/share/osmund/ai/t-1/thread.json", "{\"t\":1}"),
            (".local/share/osmund/ai/t-1/files/a.png", "png"),
            ("Documents/Notes/shopping.md", "Milk\n"),
            ("Documents/letter.txt", "Dear Ann"),
            ("Pictures/a b.jpg", "picture"),
            (".bashrc", "never"),
            ("Backups/old.osmund-backup", "never"),
        ] {
            p.put(&format!("home/{f}"), t);
        }
        // Bigger than a piece, and ending just at the end of one
        fs::write(p.at("home/Pictures/big.bin"), vec![7; (1 << 20) + 5]).unwrap();
        fs::write(p.at("home/Pictures/just.bin"), vec![8; 2 << 20]).unwrap();
        fs::write(p.at("home/Pictures/empty"), "").unwrap();
        symlink("/etc/passwd", p.at("home/Pictures/link")).unwrap();
        p
    }
    fn at(&self, f: &str) -> PathBuf {
        self.dir.path().join(f)
    }
    fn put(&self, f: &str, text: &str) {
        fs::create_dir_all(self.at(f).parent().unwrap()).unwrap();
        fs::write(self.at(f), text).unwrap();
    }
    fn read(&self, f: &str) -> String {
        fs::read_to_string(self.at(f)).unwrap_or_else(|_| "(none)".into())
    }
    fn command(&self, what: &str) -> Command {
        let d = self.dir.path();
        let mut c = Command::new(env!("CARGO_BIN_EXE_osmund-backup"));
        c.arg(what)
            .env_clear()
            .env("HOME", d.join("home"))
            .env("XDG_RUNTIME_DIR", d.join("run"))
            .env("OSMUND_TELEPHONY_HELPER", d.join("bin/telephony"))
            .env("OSMUND_BACKUP_ROOT", d.join("root"))
            .env("OSMUND_BACKUP_QUICK", "1")
            .env("OSMUND_BACKUP_ANY_DRIVE", "1")
            .env("OSMUND_BACKUP_CABLE", "127.0.0.1:0")
            .env("PATH", format!("{}:/usr/bin:/bin", d.join("bin").display()))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        c
    }
    fn ask(&self, q: &Value) -> Value {
        let mut c = self.command("ask").spawn().unwrap();
        c.stdin
            .take()
            .unwrap()
            .write_all(q.to_string().as_bytes())
            .unwrap();
        serde_json::from_slice(&c.wait_with_output().unwrap().stdout).unwrap()
    }
    fn good(&self, q: &Value) -> Value {
        let r = self.ask(q);
        assert_eq!(r["ok"], true, "{q}: {r}");
        r
    }
    fn told(&self) -> Value {
        serde_json::from_str(&self.read("run/backup.json")).unwrap_or(Value::Null)
    }
    /// Until the work that was asked for has ended.
    fn work(&self, q: &Value) -> Value {
        let r = self.ask(q);
        if r["ok"] != true {
            return r;
        }
        let end = Instant::now() + Duration::from_secs(40);
        loop {
            let t = self.told();
            if t.get("busy").is_some_and(Value::is_null) {
                return t;
            }
            assert!(Instant::now() < end, "it never ends: {t}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    fn backup(&self, kinds: &[&str]) -> PathBuf {
        self.good(&json!({"cmd": "pass", "pass": PASS}));
        self.good(&json!({"cmd": "set", "kinds": kinds, "folders": ["Documents", "Pictures"]}));
        let t = self.work(&json!({"cmd": "make"}));
        PathBuf::from(t["path"].as_str().unwrap_or_else(|| panic!("{t}")))
    }
    fn put_back(&self, file: &Path, kinds: &[&str]) -> Value {
        self.work(&json!({"cmd": "put", "path": file, "pass": PASS, "kinds": kinds}))
    }
}

const ALL: [&str; 11] = [
    "contacts", "calls", "texts", "alarms", "words", "settings", "home", "secrets", "notes", "ai",
    "files",
];

#[test]
fn onto_a_new_phone() {
    let (a, b) = (Person::full(), Person::empty());
    let file = a.backup(&ALL);
    let raw = fs::read(&file).unwrap();
    for open in ["Dear Ann", "sk-secret", "shopping", "contacts", "picture"] {
        assert!(
            !raw.windows(open.len()).any(|w| w == open.as_bytes()),
            "{open} can be read"
        );
    }
    assert_eq!(
        fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o600
    );
    // What is inside, before anything is done
    assert_eq!(
        b.ask(&json!({"cmd": "look", "path": file}))["error"],
        "passphrase"
    );
    assert!(
        b.ask(&json!({"cmd": "look", "path": file, "pass": "another passphrase"}))["error"]
            .as_str()
            .unwrap()
            .contains("not the passphrase")
    );
    let l = b.good(&json!({"cmd": "look", "path": file, "pass": PASS}));
    let count = |k: &str| {
        l["kinds"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"] == k)
            .map_or(0, |x| x["count"].as_u64().unwrap())
    };
    assert_eq!(
        (
            l["this"].as_bool(),
            count("texts"),
            count("alarms"),
            count("ai"),
            count("notes"),
            count("secrets")
        ),
        (Some(false), 2, 1, 1, 1, 4),
        "{l}"
    );
    assert_eq!(
        a.good(&json!({"cmd": "look", "path": file}))["this"],
        true,
        "this phone has its own key"
    );
    assert_eq!(b.read("home/Documents/letter.txt"), "(none)");

    let t = b.put_back(&file, &ALL);
    assert_eq!(t["left"].as_array().unwrap().len(), 1, "{t}");
    assert!(t["left"][0].as_str().unwrap().contains("another phone"));
    for f in [
        "look",
        "keyboard.json",
        "volume/media",
        "home-grid.json",
        "assistant.key",
        "new-thing.json",
    ] {
        let f = format!("home/.config/osmund/{f}");
        assert_eq!(a.read(&f), b.read(&f), "{f}");
    }
    for f in [
        "Documents/letter.txt",
        "Documents/Notes/shopping.md",
        "Pictures/a b.jpg",
        "Pictures/empty",
        ".local/share/osmund/ai/t-1/files/a.png",
        ".claude/.credentials.json",
    ] {
        assert_eq!(
            a.read(&format!("home/{f}")),
            b.read(&format!("home/{f}")),
            "{f}"
        );
    }
    for f in ["home/Pictures/big.bin", "home/Pictures/just.bin"] {
        assert_eq!(fs::read(a.at(f)).unwrap(), fs::read(b.at(f)).unwrap());
        assert_eq!(
            fs::metadata(a.at(f))
                .unwrap()
                .modified()
                .unwrap()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs(),
            fs::metadata(b.at(f))
                .unwrap()
                .modified()
                .unwrap()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs()
        );
    }
    assert!(!b.at("home/Pictures/link").exists() && !b.at("home/.bashrc").exists());
    assert_eq!(b.read("got").lines().count(), 4);
    let clock: Value =
        serde_json::from_str(&b.read("home/.local/share/osmund/clock.json")).unwrap();
    assert_eq!(
        (
            &clock["alarms"][0]["label"],
            &clock["alarms"][0]["id"],
            &clock["cities"][0]
        ),
        (&json!("Up"), &json!(1), &json!("Asia/Tokyo"))
    );
    assert!(
        clock["alarms"][0]["since"].as_i64().unwrap() > 5,
        "it doesn't ring for the past"
    );
    assert!(
        b.read("nm-said").contains("psk open sesame") && !b.read("nm-asked").contains("sesame"),
        "the password isn't in a command"
    );
    // The private ones are private
    assert_eq!(
        fs::metadata(b.at("home/.config/osmund/assistant.key"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
}

#[test]
fn secrets_only_when_asked_for() {
    let a = Person::full();
    let plain = a.backup(
        &ALL.iter()
            .copied()
            .filter(|k| *k != "secrets")
            .collect::<Vec<_>>(),
    );
    let r = Reader::open(fs::File::open(plain).unwrap()).unwrap();
    let key = r.key(PASS).unwrap();
    let list = String::from_utf8(r.list(&key).unwrap()).unwrap();
    let mut body = Vec::new();
    r.body(&key).unwrap().read_to_end(&mut body).unwrap();
    let body = String::from_utf8_lossy(&body);
    for s in [
        "assistant.key",
        "new-thing",
        "wifi",
        "credentials",
        "backup.key",
    ] {
        assert!(!list.contains(s), "{s}");
    }
    assert!(!body.contains("sk-secret") && !body.contains("sesame") && !body.contains("who knows"));
    // And the passphrase is nowhere on the phone
    let said = Command::new("grep")
        .args(["-r", PASS])
        .arg(a.at("home"))
        .arg(a.at("run"))
        .output()
        .unwrap();
    assert!(said.stdout.is_empty());
}

#[test]
fn onto_a_phone_in_use() {
    let a = Person::full();
    let file = a.backup(&ALL);
    // Life goes on
    a.put("home/Documents/letter.txt", "Dear Ann, again");
    a.put("home/Documents/Notes/shopping.md", "Milk\nBread\n");
    fs::remove_file(a.at("home/Pictures/a b.jpg")).unwrap();
    a.put("home/.config/osmund/look", "dark\n");
    a.put("home/.local/share/osmund/ai/t-1/thread.json", "{\"t\":2}");
    a.put("home/.local/share/osmund/keyboard/learned.json", "{\"words\":{\"brill\":{\"shown\":\"Brill\",\"times\":9},\"new\":{\"shown\":\"new\",\"times\":1}},\"pairs\":{},\"emoji\":[]}");
    let t = a.put_back(&file, &ALL);
    assert_eq!(t["wrong"], false, "{t}");
    assert_eq!(a.read("home/Documents/letter.txt"), "Dear Ann, again");
    assert_eq!(
        a.read("home/Documents/letter (from backup).txt"),
        "Dear Ann"
    );
    assert_eq!(a.read("home/Documents/Notes/shopping.md"), "Milk\nBread\n");
    assert_eq!(
        a.read("home/Documents/Notes/shopping (from backup).md"),
        "Milk\n"
    );
    assert_eq!(a.read("home/Pictures/a b.jpg"), "picture");
    assert!(
        !a.at("home/Pictures/big (from backup).bin").exists(),
        "the same file isn't there twice"
    );
    assert_eq!(
        a.read("home/.local/share/osmund/ai/t-1/thread.json"),
        "{\"t\":2}"
    );
    let w: Value =
        serde_json::from_str(&a.read("home/.local/share/osmund/keyboard/learned.json")).unwrap();
    assert_eq!(
        (
            &w["words"]["brill"]["times"],
            &w["words"]["new"]["times"],
            &w["pairs"]["so"]["brill"]
        ),
        (&json!(9), &json!(1), &json!(2))
    );
    let clock: Value =
        serde_json::from_str(&a.read("home/.local/share/osmund/clock.json")).unwrap();
    assert_eq!(
        clock["alarms"].as_array().unwrap().len(),
        1,
        "an alarm isn't there twice"
    );
    // Settings are replaced, and can be had back
    assert_eq!(a.read("home/.config/osmund/look"), "light\n");
    assert_eq!(a.good(&json!({"cmd": "state"}))["undo"], true);
    a.good(&json!({"cmd": "undo"}));
    assert_eq!(a.read("home/.config/osmund/look"), "dark\n");
    // Once more: nothing new, and no third copy
    let t = a.put_back(&file, &["files", "notes"]);
    assert!(
        t["note"]
            .as_str()
            .unwrap()
            .starts_with("Everything was here already"),
        "{t}"
    );
    assert!(!a.at("home/Documents/letter (from backup 2).txt").exists());
    // One kind alone
    let b = Person::empty();
    b.put_back(&file, &["notes"]);
    assert_eq!(b.read("home/Documents/Notes/shopping.md"), "Milk\n");
    assert!(!b.at("home/.config/osmund/look").exists() && !b.at("got").exists());
}

fn unchanged(p: &Person, what: &str) {
    let all = Command::new("find")
        .arg(p.at("home"))
        .args(["-type", "f", "-o", "-type", "l"])
        .output()
        .unwrap();
    assert!(
        all.stdout.is_empty(),
        "{what}: {}",
        String::from_utf8_lossy(&all.stdout)
    );
}

#[test]
fn a_damaged_backup_changes_nothing() {
    let (a, b) = (Person::full(), Person::empty());
    let good = fs::read(a.backup(&ALL)).unwrap();
    let bad = b.at("bad.osmund-backup");
    let mut tries: Vec<(String, Vec<u8>)> = Vec::new();
    for at in [
        0,
        5,
        16,
        33,
        50,
        70,
        90,
        110,
        122,
        200,
        70_000,
        good.len() / 2,
        good.len() - 200,
        good.len() - 30,
        good.len() - 20,
        good.len() - 1,
    ] {
        let mut x = good.clone();
        x[at] ^= 1;
        tries.push((format!("a bit at {at}"), x));
    }
    for n in [0, 10, 122, 1000, good.len() / 2, good.len() - 1] {
        tries.push((format!("cut at {n}"), good[..n].to_vec()));
    }
    // Two pieces changed over, and one left out
    let piece = (1 << 20) + 16;
    let mut x = good.clone();
    x[122..122 + 2 * piece].rotate_left(piece);
    tries.push(("pieces changed over".into(), x));
    let mut x = good.clone();
    x.drain(122..122 + piece);
    tries.push(("a piece left out".into(), x));
    tries.push(("something behind it".into(), [&good[..], &[0]].concat()));
    for (what, bytes) in tries {
        fs::write(&bad, bytes).unwrap();
        let t = b.put_back(&bad, &ALL);
        assert!(t["ok"] == false || t["wrong"] == true, "{what}: {t}");
        unchanged(&b, &what);
    }
}

/// A backup with a right passphrase whose list says what somebody made up.
fn forged(p: &Person, things: &[(&str, &str, &[u8])], lie: impl Fn(&mut Value)) -> PathBuf {
    let at = p.at("forged.osmund-backup");
    let recipe = Recipe {
        memory: 64,
        passes: 1,
        ..Recipe::new()
    };
    let mut w = Writer::new(
        fs::File::create(&at).unwrap(),
        &Key::make(PASS, recipe).unwrap(),
    )
    .unwrap();
    let mut list = Vec::new();
    for (kind, name, mut bytes) in things.iter().copied() {
        let (size, sha256) = w.add(&mut bytes, u64::MAX).unwrap();
        list.push(json!({"kind": kind, "name": name, "size": size, "sha256": sha256}));
    }
    let mut v = json!({"made": 1, "phone": "x", "things": list});
    lie(&mut v);
    w.end(v.to_string().as_bytes()).unwrap();
    at
}

#[test]
fn a_strange_backup_does_no_harm() {
    let b = Person::empty();
    for (kind, name) in [
        ("files", "../outside.txt"),
        ("files", "/tmp/outside.txt"),
        ("files", ".bashrc"),
        ("files", ".ssh/authorized_keys"),
        ("files", ".config/autostart/x.desktop"),
        ("files", "Documents/../../x"),
        ("files", "Documents/a\u{0}b"),
        ("settings", "../../.bashrc"),
        ("settings", "assistant.key"),
        ("secrets", "home/.ssh/id_ed25519"),
        ("ai", "../keyboard/learned.json"),
        ("contacts", "x.jsonl"),
        ("programs", "a/b"),
    ] {
        let f = forged(
            &b,
            &[
                ("files", "Documents/fine.txt", b"fine"),
                (kind, name, b"bad"),
            ],
            |_| (),
        );
        let t = b.put_back(
            &f,
            &["files", "settings", "secrets", "ai", "contacts", "programs"],
        );
        assert!(
            t["note"]
                .as_str()
                .is_some_and(|n| n.contains("doesn't have")),
            "{kind} {name}: {t}"
        );
        unchanged(&b, name);
    }
    // Sizes that aren't so, and the same name twice
    let one: [(&str, &str, &[u8]); 1] = [("files", "Documents/a.txt", b"abc")];
    for (what, lie) in [
        (
            "larger",
            Box::new(|v: &mut Value| v["things"][0]["size"] = json!(u64::MAX / 2))
                as Box<dyn Fn(&mut Value)>,
        ),
        ("smaller", Box::new(|v| v["things"][0]["size"] = json!(1))),
        (
            "another hash",
            Box::new(|v| v["things"][0]["sha256"] = json!("0".repeat(64))),
        ),
        (
            "twice",
            Box::new(|v| {
                let t = v["things"][0].clone();
                v["things"] = json!([t, t]);
            }),
        ),
        (
            "a huge setting",
            Box::new(
                |v| v["things"] = json!([{"kind": "settings", "name": "look", "size": 1_u64 << 40, "sha256": "0".repeat(64)}]),
            ),
        ),
        ("no list", Box::new(|v| *v = json!([1, 2]))),
    ] {
        let f = forged(&b, &one, lie);
        let t = b.put_back(&f, &["files", "settings"]);
        assert!(t["ok"] == false || t["wrong"] == true, "{what}: {t}");
        unchanged(&b, what);
    }
    // A link where a folder should be leads nowhere
    let out = tempfile::tempdir().unwrap();
    symlink(out.path(), b.at("home/Music")).unwrap();
    let f = forged(
        &b,
        &[
            ("files", "Music/song.mp3", b"la"),
            ("files", "Documents/fine.txt", b"fine"),
        ],
        |_| (),
    );
    let t = b.put_back(&f, &["files"]);
    assert_eq!(fs::read_dir(out.path()).unwrap().count(), 0);
    assert_eq!(
        (
            b.read("home/Documents/fine.txt").as_str(),
            t["left"].as_array().unwrap().len()
        ),
        ("fine", 1),
        "{t}"
    );
    // A file that is a link in the target: it is a name that is taken, and is not written through
    let target = out.path().join("target");
    fs::write(&target, "precious").unwrap();
    symlink(&target, b.at("home/Documents/linked.txt")).unwrap();
    let f = forged(
        &b,
        &[("files", "Documents/linked.txt", b"from backup")],
        |_| (),
    );
    b.put_back(&f, &["files"]);
    assert_eq!(fs::read_to_string(&target).unwrap(), "precious");
    assert_eq!(
        b.read("home/Documents/linked (from backup).txt"),
        "from backup"
    );
    // Asking for more memory than there is
    let mut raw = fs::read(&f).unwrap();
    raw[32..36].copy_from_slice(&u32::MAX.to_le_bytes());
    fs::write(&f, raw).unwrap();
    assert!(b.put_back(&f, &["files"])["error"]
        .as_str()
        .unwrap()
        .contains("more than this phone"));
    // Alarms and words that make no sense
    let f = forged(&b, &[("alarms", "alarms.json", br#"{"alarms":[{"id":1,"hour":99,"minute":1,"label":"","days":[],"sound":"x","on":true,"snooze":1,"since":0,"snoozed":null}],"cities":["../../etc/passwd"]}"#), ("words", "learned.json", b"[3]")], |_| ());
    b.put_back(&f, &["alarms", "words"]);
    let clock: Value =
        serde_json::from_str(&b.read("home/.local/share/osmund/clock.json")).unwrap_or_default();
    assert!(
        clock["alarms"].as_array().is_none_or(Vec::is_empty)
            && clock["cities"].as_array().is_none_or(Vec::is_empty),
        "{clock}"
    );
}

#[test]
fn by_itself_and_only_the_last_few() {
    let a = Person::full();
    let round = || {
        assert!(a
            .command("round-now")
            .stdin(Stdio::null())
            .status()
            .unwrap()
            .success())
    };
    let stick = a.at("stick");
    fs::create_dir(&stick).unwrap();
    round();
    assert!(!a.at("home/Backups/OSmund backups").exists());
    a.good(&json!({"cmd": "pass", "pass": PASS}));
    a.good(&json!({"cmd": "set", "every": "day", "keep": 2, "to": "drive", "place": stick, "called": "STICK", "kinds": ["notes"]}));
    let own = |all: bool| {
        let mut n: Vec<String> = fs::read_dir(stick.join("OSmund backups"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().into_string().unwrap())
            .filter(|n| all || n.starts_with("OSmund automatic"))
            .collect();
        n.sort();
        n
    };
    // Not without the charger
    a.put("root/sys/class/power_supply/b/type", "Battery\n");
    a.put("root/sys/class/power_supply/b/status", "Discharging\n");
    round();
    assert!(own(true).is_empty());
    a.put("root/sys/class/power_supply/b/status", "Charging\n");
    round();
    assert_eq!(own(true).len(), 1);
    round();
    assert_eq!(own(true).len(), 1, "once a day");
    // Another phone's, one with another passphrase and one by hand stay, however old
    for n in [
        "OSmund automatic backup 2001-01-01 0000.osmund-backup",
        "OSmund backup 2001-01-01 0000.osmund-backup",
    ] {
        fs::copy(
            a.at("home/Backups/old.osmund-backup"),
            stick.join("OSmund backups").join(n),
        )
        .unwrap();
    }
    for day in 1..4 {
        let f = own(false).pop().unwrap();
        fs::rename(
            stick.join("OSmund backups").join(f),
            stick.join(format!(
                "OSmund backups/OSmund automatic backup 2002-01-0{day} 0000.osmund-backup"
            )),
        )
        .unwrap();
        let mut plan: Value =
            serde_json::from_str(&a.read("home/.config/osmund/backup.json")).unwrap();
        plan["last"] = json!(5);
        plan["tried"] = json!(5);
        a.put("home/.config/osmund/backup.json", &plan.to_string());
        round();
    }
    let all = own(true);
    assert_eq!(all.len(), 4, "{all:?}");
    assert!(
        all.iter().any(|n| n.contains("2001"))
            && all.iter().any(|n| n.contains("2002-01-03"))
            && !all.iter().any(|n| n.contains("2002-01-02")),
        "{all:?}"
    );
    // The stick is gone: said, and nothing in its place
    fs::rename(&stick, a.at("away")).unwrap();
    let t = a.work(&json!({"cmd": "make"}));
    assert!(
        t["note"]
            .as_str()
            .unwrap()
            .contains("STICK isn't connected"),
        "{t}"
    );
    assert!(!stick.exists());
    // To a computer
    a.good(&json!({"cmd": "set", "to": "computer", "place": "100.64.0.9", "called": "laptop"}));
    let t = a.work(&json!({"cmd": "make"}));
    assert_eq!(t["note"], "Sent to laptop, and checked", "{t}");
    assert!(a.read("sent").contains("100.64.0.9:"));
    assert!(Reader::open(fs::File::open(a.at("arrived")).unwrap())
        .unwrap()
        .key(PASS)
        .is_ok());
    assert!(
        !a.at("home/.local/share/osmund/backup-send").exists(),
        "no copy is left behind"
    );
}

#[test]
fn a_passphrase_is_long_and_can_be_tried() {
    let a = Person::full();
    assert!(
        a.ask(&json!({"cmd": "make"}))["ok"] == false
            || a.told()["note"].as_str().is_some_and(|_| true)
    );
    assert!(a.ask(&json!({"cmd": "pass", "pass": "short"}))["error"]
        .as_str()
        .unwrap()
        .contains("at least"));
    a.good(&json!({"cmd": "pass", "pass": PASS}));
    a.good(&json!({"cmd": "is-pass", "pass": PASS}));
    assert_eq!(
        a.ask(&json!({"cmd": "is-pass", "pass": "something else"}))["ok"],
        false
    );
}

#[test]
fn over_the_cable() {
    let a = Person::full();
    let file = a.backup(&["notes"]);
    a.good(&json!({"cmd": "cable", "path": file}));
    let end = Instant::now() + Duration::from_secs(20);
    let url = loop {
        if let Some(u) = a.told()["busy"]["address"].as_str() {
            break u.to_string();
        }
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(20));
    };
    let curl = |args: &[&str]| {
        let o = Command::new("curl")
            .args(["-s", "--noproxy", "*", "--max-time", "10"])
            .args(args)
            .output()
            .unwrap();
        o.stdout
    };
    assert!(String::from_utf8(curl(&[&url]))
        .unwrap()
        .contains("Save the backup"));
    assert_eq!(curl(&[&format!("{url}/backup")]), fs::read(&file).unwrap());
    let other = format!("{}/00000000/backup", url.rsplit_once('/').unwrap().0);
    assert_eq!(curl(&[&other]), b"Nothing here");
    let bad = a.at("note.txt");
    fs::write(&bad, "this is no backup at all, only some words").unwrap();
    assert!(String::from_utf8(curl(&[
        "-T",
        bad.to_str().unwrap(),
        &format!("{url}/backup")
    ]))
    .unwrap()
    .contains("not an OSmund backup"));
    assert!(String::from_utf8(curl(&[
        "-T",
        file.to_str().unwrap(),
        &format!("{url}/backup")
    ]))
    .unwrap()
    .contains("on the phone"));
    assert_eq!(
        fs::read(a.at("home/Backups/From a computer 1.osmund-backup")).unwrap(),
        fs::read(&file).unwrap()
    );
    a.good(&json!({"cmd": "stop"}));
    while !a.told()["busy"].is_null() {
        assert!(Instant::now() < end + Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(50));
    }
}
