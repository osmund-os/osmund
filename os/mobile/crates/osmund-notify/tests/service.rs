//! The real service on a real bus of its own: an app on one side, the shell on the other. No screen and no sound.

use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use osmund_notify::bus::{self, Ears, Kind, Mouth, V};
use osmund_notify::watch::{NAME, PATH};
use serde_json::{json, Value};

const BIN: &str = env!("CARGO_BIN_EXE_osmund-notify");

struct Phone {
    dir: tempfile::TempDir,
    bus: Child,
    service: Option<Child>,
}

/// A folder of the test's own, which is its home and its runtime folder. Never the real one: whoever runs this may be
/// at a desktop that is in use, and what is started there works on it.
fn own() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().canonicalize().unwrap();
    assert!(
        !real.starts_with("/run"),
        "refused: {real:?} is not a folder of the test's own"
    );
    dir
}

impl Drop for Phone {
    fn drop(&mut self) {
        for c in [Some(&mut self.bus), self.service.as_mut()]
            .into_iter()
            .flatten()
        {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(t) = f() {
            return t;
        }
        assert!(Instant::now() < end, "waited in vain: {what}");
        sleep(Duration::from_millis(20));
    }
}

impl Phone {
    /// None where there is no D-Bus to test with.
    fn start() -> Option<Self> {
        let dir = own();
        // No service files and nothing of this desktop's environment: nothing can be started from this bus
        let at = dir.path().display();
        let conf = format!(
            r#"<busconfig><type>session</type><listen>unix:path={at}/bus</listen><policy context="default"><allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/></policy></busconfig>"#
        );
        fs::write(dir.path().join("bus.conf"), conf).unwrap();
        let bus = Command::new("dbus-daemon")
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", dir.path())
            .env("XDG_RUNTIME_DIR", dir.path())
            .args(["--nofork", "--nopidfile"])
            .arg(format!("--config-file={at}/bus.conf"))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let player = dir.path().join("player");
        fs::write(
            &player,
            format!("#!/bin/sh\necho x >> {}/played\n", dir.path().display()),
        )
        .unwrap();
        fs::set_permissions(&player, fs::Permissions::from_mode(0o755)).unwrap();
        let mut p = Self {
            dir,
            bus,
            service: None,
        };
        until("the bus", || p.path("bus").exists().then_some(()));
        p.serve();
        Some(p)
    }
    fn path(&self, name: &str) -> std::path::PathBuf {
        self.dir.path().join(name)
    }
    fn run(&self) -> Command {
        let mut c = Command::new(BIN);
        c.env_clear()
            .env("HOME", self.dir.path())
            .env("XDG_RUNTIME_DIR", self.dir.path())
            .env("OSMUND_NOTIFY_PLAYER", self.path("player"))
            .env("DBUS_SESSION_BUS_ADDRESS", self.address());
        c
    }
    fn address(&self) -> String {
        format!("unix:path={}", self.path("bus").display())
    }
    fn serve(&mut self) {
        let _ = fs::remove_file(self.path("notifications.json"));
        let log = fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(self.path("log"))
            .unwrap();
        let c = self
            .run()
            .arg("watch")
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap();
        self.service = Some(c);
        until("the service", || {
            (self.ask(json!({"cmd": "look"}))["ok"] == true).then_some(())
        });
    }
    fn end(&mut self) {
        let mut c = self.service.take().unwrap();
        c.kill().unwrap();
        c.wait().unwrap();
    }
    fn ask(&self, q: Value) -> Value {
        let mut c = self
            .run()
            .arg("ask")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        writeln!(c.stdin.take().unwrap(), "{q}").unwrap();
        serde_json::from_slice(&c.wait_with_output().unwrap().stdout).unwrap_or_default()
    }
    fn state(&self) -> Value {
        serde_json::from_slice(&fs::read(self.path("notifications.json")).unwrap()).unwrap()
    }
    /// As the shell sees them once the service has done what came before.
    fn notes(&self) -> Vec<Value> {
        self.ask(json!({"cmd": "look"}));
        let all = self.state()["groups"].as_array().unwrap().clone();
        all.iter()
            .flat_map(|g| g["notes"].as_array().unwrap().clone())
            .collect()
    }
    fn app(&self) -> App {
        let (ears, mouth) = bus::open(&self.address()).unwrap();
        App { ears, mouth }
    }
    fn played(&self) -> usize {
        fs::read_to_string(self.path("played")).map_or(0, |t| t.lines().count())
    }
}

struct App {
    ears: Ears,
    mouth: Mouth,
}

fn s(t: &str) -> V {
    V::Str(t.into())
}
fn hint(name: &str, kind: &str, v: V) -> V {
    V::List(vec![s(name), V::Var(kind.into(), Box::new(v))])
}

impl App {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &mut self,
        name: &str,
        replaces: u32,
        title: &str,
        body: &str,
        actions: &[&str],
        hints: Vec<V>,
        timeout: i32,
    ) -> u32 {
        let args = [
            s(name),
            V::U32(replaces),
            s(""),
            s(title),
            s(body),
            V::List(actions.iter().map(|a| s(a)).collect()),
            V::List(hints),
            V::I32(timeout),
        ];
        let n = self
            .mouth
            .ask(NAME, PATH, NAME, "Notify", "susssasa{sv}i", &args)
            .unwrap();
        self.ears.answer(n).unwrap()[0].int().unwrap() as u32
    }
    fn plain(&mut self, name: &str, title: &str) -> u32 {
        self.notify(name, 0, title, "", &[], vec![], -1)
    }
    /// The next signal, as its name and its values.
    fn hears(&mut self) -> (String, Vec<V>) {
        loop {
            let m = self.ears.hear().unwrap();
            if m.kind == Kind::Signal && m.face == NAME {
                return (m.what, m.body.unwrap());
            }
        }
    }
}

#[test]
fn an_app_and_its_notification() {
    let Some(p) = Phone::start() else { return };
    let mut a = p.app();
    let n = a
        .mouth
        .ask(NAME, PATH, NAME, "GetCapabilities", "", &[])
        .unwrap();
    let can = a.ears.answer(n).unwrap();
    assert!(can[0].list().contains(&s("actions")) && !can[0].list().contains(&s("body-markup")));
    let n = a.mouth.ask(NAME, PATH, NAME, "Nonsense", "", &[]).unwrap();
    assert!(a.ears.answer(n).is_err());
    let n = a
        .mouth
        .ask(NAME, PATH, NAME, "Notify", "s", &[s("x")])
        .unwrap();
    assert!(
        a.ears.answer(n).is_err(),
        "half a notification is refused, and the service lives"
    );

    let id = a.notify(
        "Shop",
        0,
        "Order\u{202e} 1",
        "<b>Sent</b> &amp; paid",
        &["default", "Open", "go", "Track"],
        vec![hint("urgency", "y", V::U32(2))],
        -1,
    );
    let note = &p.notes()[0];
    assert_eq!(
        (&note["title"], &note["body"], &note["urgency"]),
        (&json!("Order 1"), &json!("Sent & paid"), &json!(2))
    );
    assert_eq!(note["actions"], json!([{"id": "go", "name": "Track"}]));
    assert_eq!(note["card"], true);
    until("one sound", || (p.played() == 1).then_some(()));
    // Replaced: the same number, one in the list
    assert_eq!(
        a.notify("Shop", id, "Order 1", "Here", &["go", "Track"], vec![], -1),
        id
    );
    assert_eq!(p.notes().len(), 1);
    // A button, only on an unlocked phone
    assert_eq!(
        p.ask(json!({"cmd": "act", "id": id, "action": "go"}))["ok"],
        false
    );
    assert_eq!(
        p.ask(json!({"cmd": "act", "id": id, "action": "go", "unlocked": true}))["ok"],
        true
    );
    assert_eq!(
        a.hears(),
        ("ActionInvoked".into(), vec![V::U32(id), s("go")])
    );
    assert_eq!(
        a.hears(),
        ("NotificationClosed".into(), vec![V::U32(id), V::U32(2)])
    );
    assert!(p.notes().is_empty());
    // Taken back by the app; and by nobody else
    let id = a.plain("Shop", "Two");
    let mut b = p.app();
    let n = b
        .mouth
        .ask(
            NAME,
            PATH,
            NAME,
            "CloseNotification",
            "u",
            &[V::U32(id + 1)],
        )
        .unwrap();
    b.ears.answer(n).unwrap();
    assert_eq!(p.notes().len(), 1);
    a.mouth
        .ask(NAME, PATH, NAME, "CloseNotification", "u", &[V::U32(id)])
        .unwrap();
    assert_eq!(
        a.hears(),
        ("NotificationClosed".into(), vec![V::U32(id), V::U32(3)])
    );
    // Its time is up: it is told, and the person can still read it
    let id = a.notify("Shop", 0, "Three", "", &["go", "Track"], vec![], 1000);
    assert_eq!(
        a.hears(),
        ("NotificationClosed".into(), vec![V::U32(id), V::U32(1)])
    );
    until("no buttons", || {
        (p.notes()[0]["actions"] == json!([])).then_some(())
    });
    // The program ends: no button that nobody would hear
    b.notify("Shop", 0, "Four", "", &["go", "Track"], vec![], -1);
    assert_eq!(p.notes()[0]["actions"].as_array().unwrap().len(), 1);
    drop(b);
    until("the buttons go", || {
        (p.notes()[0]["actions"] == json!([])).then_some(())
    });
}

#[test]
fn pictures_are_ours_and_go_with_it() {
    let Some(p) = Phone::start() else { return };
    let mut a = p.app();
    // As a browser sends one. Our own sender has no bytes, so it is a file here
    let file = p.path("big picture.png");
    image::RgbImage::new(900, 600).save(&file).unwrap();
    let hints = vec![hint(
        "image-path",
        "s",
        s(&format!(
            "file://{}",
            file.display().to_string().replace(' ', "%20")
        )),
    )];
    let id = a.notify("Shop", 0, "Look", "", &[], hints, -1);
    let kept = p.notes()[0]["picture"].as_str().unwrap().to_string();
    assert!(kept != file.to_str().unwrap());
    let small = image::open(&kept).unwrap();
    assert!(small.width() == 168 && fs::metadata(&kept).unwrap().permissions().mode() & 0o77 == 0);
    a.notify(
        "Shop",
        0,
        "From the web",
        "",
        &[],
        vec![hint("image-path", "s", s("https://shop.example/p.png"))],
        -1,
    );
    assert_eq!(p.notes()[0]["picture"], "");
    // As a browser sends one: bare points
    let points = V::List(vec![
        V::I32(300),
        V::I32(300),
        V::I32(1200),
        V::Bool(true),
        V::I32(8),
        V::I32(4),
        V::Bytes(vec![90; 360_000]),
    ]);
    a.notify(
        "Shop",
        0,
        "Points",
        "",
        &[],
        vec![hint("image-data", "(iiibiiay)", points)],
        -1,
    );
    assert!(p.notes()[0]["picture"].as_str().unwrap().ends_with(".png"));
    // Far too much: an error for the app, and the service goes on
    let big = vec![hint("x", "ay", V::Bytes(vec![0; 25_000_000]))];
    let args = [
        s("Shop"),
        V::U32(0),
        s(""),
        s("Big"),
        s(""),
        V::List(vec![]),
        V::List(big),
        V::I32(-1),
    ];
    let n = a
        .mouth
        .ask(NAME, PATH, NAME, "Notify", "susssasa{sv}i", &args)
        .unwrap();
    assert!(a.ears.answer(n).is_err() && p.notes().len() == 3);
    p.ask(json!({"cmd": "away", "id": id}));
    until("its picture is gone", || {
        (!Path::new(&kept).exists()).then_some(())
    });
}

#[test]
fn kept_over_a_restart_and_private() {
    let Some(mut p) = Phone::start() else { return };
    let mut a = p.app();
    a.notify(
        "Shop",
        0,
        "Hush-hush",
        "xyzzy",
        &["go", "Track"],
        vec![],
        -1,
    );
    p.ask(json!({"cmd": "own", "app": "messages", "items": [{"tag": "1", "stamp": "1", "title": "Sam", "body": "plugh"}]}));
    p.ask(json!({"cmd": "set", "name": "lock", "value": "all"}));
    let seq = p.state()["seq"].clone();
    p.end();
    p.serve();
    let notes = p.notes();
    assert_eq!(notes.len(), 2);
    assert!(notes
        .iter()
        .all(|n| n["card"] == false && n["actions"] == json!([])));
    assert!(p.state()["seq"] == seq && p.state()["lock"]["how"] == "all");
    // What was there is not news when its source says it again
    p.ask(json!({"cmd": "own", "app": "messages", "items": [{"tag": "1", "stamp": "1", "title": "Sam", "body": "plugh"}]}));
    assert_eq!(p.state()["seq"], seq);
    for f in [
        "notifications.json",
        ".local/state/osmund/notifications/list.json",
        ".config/osmund/notifications.json",
    ] {
        let m = fs::metadata(p.path(f)).unwrap().permissions().mode();
        assert_eq!(m & 0o77, 0, "{f} is for its owner only");
    }
    let log = fs::read_to_string(p.path("log")).unwrap();
    for word in ["Hush", "xyzzy", "Sam", "plugh", "Shop"] {
        assert!(!log.contains(word), "{word} is in the log");
    }
}

#[test]
fn nobody_is_disturbed() {
    let Some(p) = Phone::start() else { return };
    let mut a = p.app();
    let hush = p.path("texts-quiet");
    assert!(!hush.exists());
    p.ask(json!({"cmd": "set", "name": "quiet", "value": true}));
    assert!(hush.exists() && p.state()["quiet"]["on"] == true);
    a.plain("Shop", "One");
    assert!(p.notes()[0]["card"] == false && p.notes()[0]["feel"] == false);
    p.ask(json!({"cmd": "set", "name": "quiet", "value": false}));
    assert!(!hush.exists());
    p.ask(json!({"cmd": "set", "name": "app", "app": "messages", "value": "quiet"}));
    assert!(hush.exists(), "a quiet Messages has no tone either");
    p.ask(json!({"cmd": "set", "name": "app", "app": "shop", "value": "off"}));
    assert!(p.notes().is_empty());
    assert_eq!(a.hears().1[0], V::U32(1));
    let id = a.plain("Shop", "Two");
    assert_eq!(
        a.hears(),
        ("NotificationClosed".into(), vec![V::U32(id), V::U32(4)])
    );
    assert!(p.notes().is_empty() && p.played() == 0);
    for bad in [
        json!({"name": "from", "value": "25:00"}),
        json!({"name": "app", "app": "nobody", "value": "off"}),
        json!({"name": "lock", "value": "x"}),
    ] {
        let mut q = bad.clone();
        q["cmd"] = json!("set");
        assert_eq!(p.ask(q)["ok"], false, "{bad}");
    }
    for bad in [
        json!({"cmd": "own", "app": "shop", "items": []}),
        json!({"cmd": "x"}),
        json!([]),
        json!("x"),
    ] {
        assert_eq!(p.ask(bad)["ok"], false);
    }
}

#[test]
fn a_phone_without_a_bus_still_has_its_own() {
    let dir = own();
    let mut c = Command::new(BIN)
        .arg("watch")
        .env_clear()
        .env("HOME", dir.path())
        .env("XDG_RUNTIME_DIR", dir.path())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let state = dir.path().join("notifications.json");
    let v: Value = until("the state", || {
        serde_json::from_slice(&fs::read(&state).ok()?).ok()
    });
    assert_eq!(v["apps_heard"], false);
    // It sleeps: no time on the processor while nothing happens
    let spent = || {
        let t = fs::read_to_string(format!("/proc/{}/stat", c.id())).unwrap();
        let f: Vec<u64> = t
            .rsplit_once(") ")
            .unwrap()
            .1
            .split(' ')
            .filter_map(|n| n.parse().ok())
            .collect();
        let t = fs::read_to_string(format!("/proc/{}/status", c.id())).unwrap();
        let woken = t
            .lines()
            .find(|l| l.starts_with("voluntary"))
            .unwrap()
            .to_string();
        (f.len() > 10, woken)
    };
    sleep(Duration::from_millis(500));
    let before = spent();
    sleep(Duration::from_secs(3));
    assert_eq!(before, spent(), "it was woken with nothing to do");
    let _ = c.kill();
    let _ = c.wait();
}
