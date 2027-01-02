//! The real command and watcher against a stand-in for the modem service, over its socket.
//! Numbers here are Ofcom's, kept for drama.

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::Shutdown;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{sleep, spawn};
use std::time::{Duration, Instant};

use rusqlite::Connection;
use serde_json::{json, Value};

const MO: &str = "+447700900123";
const SECRET: &str = "Meet at the harbour";

#[derive(Default)]
struct Inside {
    asked: Vec<Value>,
    lines: Vec<UnixStream>,
    calls: Vec<Value>,
    received: Vec<Value>,
    outgoing: HashMap<String, String>,
    no_service: bool,
    /// sent, failed, unknown, or lost: sent, but the answer never comes
    send_as: String,
    /// How many times to say a call is still being set up
    pending: u32,
    /// The store, to look at when a text is deleted here; and what was in it each time
    store: PathBuf,
    kept: Vec<Option<String>>,
    since: i64,
    dead: bool,
}

/// The modem service.
#[derive(Clone)]
struct Fake(Arc<Mutex<Inside>>, PathBuf);

impl Fake {
    fn start(&self) {
        self.on().dead = false;
        let listener = UnixListener::bind(&self.1).unwrap();
        let me = self.clone();
        spawn(move || {
            for line in listener.incoming() {
                if me.on().dead {
                    return;
                }
                let me = me.clone();
                spawn(move || me.one(line.unwrap()));
            }
        });
    }

    fn stop(&self) {
        let mut m = self.on();
        m.dead = true;
        for l in m.lines.drain(..) {
            l.shutdown(Shutdown::Both).unwrap();
        }
        drop(m);
        let _ = UnixStream::connect(&self.1); // so the listener looks up and ends
        fs::remove_file(&self.1).unwrap();
    }

    fn on(&self) -> MutexGuard<'_, Inside> {
        self.0.lock().unwrap()
    }

    fn one(&self, mut line: UnixStream) {
        let mut raw = String::new();
        BufReader::new(line.try_clone().unwrap())
            .read_line(&mut raw)
            .unwrap();
        let Ok(q) = serde_json::from_str::<Value>(&raw) else {
            return;
        };
        let mut m = self.on();
        m.asked.push(q.clone());
        if q["action"] == "subscribe" {
            writeln!(line, "{}", json!({"ok": true, "result": {}})).unwrap();
            writeln!(line, "{}", m.event()).unwrap();
            m.lines.push(line);
            return;
        }
        match m.act(&q) {
            Ok(Value::Null) => {}
            Ok(result) => {
                let _ = writeln!(line, "{}", json!({"ok": true, "result": result}));
            }
            Err(e) => {
                let _ = writeln!(line, "{}", json!({"ok": false, "error": e}));
            }
        }
    }

    fn change(&self, how: impl FnOnce(&mut Inside)) {
        let mut m = self.on();
        how(&mut m);
        m.tell();
    }

    fn ring(&self, id: &str, number: &str) {
        self.change(|m| {
            let since = m.since;
            m.calls.push(json!({"id": id, "number": number, "direction": "incoming", "state": "ringing-in", "since": since}));
        });
    }

    fn turn(&self, id: &str, state: &str) {
        self.change(|m| m.turn(id, state));
    }

    fn did(&self, action: &str) -> Vec<Value> {
        let m = self.on();
        m.asked
            .iter()
            .filter(|q| q["action"] == action)
            .cloned()
            .collect()
    }
}

impl Inside {
    fn status(&self) -> Value {
        let on = !self.no_service;
        let ids: Vec<&Value> = self.received.iter().map(|t| &t["id"]).collect();
        json!({"modem": {"stage": "running", "voice": on, "sms": on, "registration": if on { "home" } else { "searching" }, "tech": "LTE",
                         "operator": "Test", "signal": 60, "radio": "on", "sim": {"state": "ready"}},
               "calls": self.calls, "sms": {"received": ids},
               "audio": {"running": self.calls.iter().any(|c| c["state"] == "active"), "mute": false, "speaker_available": false}})
    }
    fn event(&self) -> Value {
        json!({"event": "status", "status": self.status()})
    }
    fn tell(&mut self) {
        let event = self.event();
        self.lines.retain_mut(|l| writeln!(l, "{event}").is_ok());
    }
    fn turn(&mut self, id: &str, state: &str) {
        self.since += 5;
        for c in self.calls.iter_mut().filter(|c| c["id"] == id) {
            c["state"] = json!(state);
            c["since"] = json!(self.since);
        }
    }

    fn act(&mut self, q: &Value) -> Result<Value, &'static str> {
        let id = q["id"].as_str().unwrap_or("").to_string();
        let token = q["request_id"].as_str().unwrap_or("").to_string();
        match q["action"].as_str().unwrap() {
            "status" => return Ok(self.status()),
            "dial" | "sms-send" if self.no_service => {
                return Err("Cellular service is not registered yet")
            }
            "dial" => {
                let id = format!("out{}", self.asked.len());
                self.calls.push(json!({"id": id, "number": q["number"], "direction": "outgoing", "state": "dialing", "since": self.since}));
                self.tell();
                return Ok(json!({ "call": id }));
            }
            "accept" => self.turn(&id, "active"),
            "hangup" if self.pending > 0 => {
                self.pending -= 1;
                return Err("Call setup is still pending");
            }
            "hangup" => self.turn(&id, "terminated"),
            "delete-call" => self.calls.retain(|c| c["id"] != id.as_str()),
            "sms-send" => {
                assert!(
                    token.len() == 32 && !self.outgoing.contains_key(&token),
                    "a token is used once"
                );
                let lost = self.send_as == "lost";
                let state = if lost { "sent" } else { &self.send_as }.to_string();
                self.outgoing.insert(token, state.clone());
                let error = if state == "failed" {
                    "The carrier rejected this message"
                } else {
                    ""
                };
                return Ok(if lost {
                    Value::Null
                } else {
                    json!({"state": state, "error": error})
                });
            }
            "sms-status" => {
                let state = self.outgoing.get(&token).map_or("unknown", String::as_str);
                return Ok(json!({"state": state, "error": ""}));
            }
            "sms-list" => return Ok(json!(self.received)),
            "sms-delete" => {
                let db = Connection::open(&self.store).unwrap();
                let sql = "SELECT text FROM texts WHERE modem_id=?";
                self.kept.push(db.query_row(sql, [&id], |r| r.get(0)).ok());
                if self.kept.len() == 1 {
                    return Err("busy"); // the first delete fails, so that text comes round again
                }
                self.received.retain(|t| t["id"] != id.as_str());
            }
            "dtmf" | "audio" => {}
            other => panic!("unknown action {other}"),
        }
        self.tell();
        Ok(json!({}))
    }
}

struct Phone {
    root: PathBuf,
    fake: Fake,
    watcher: Option<Child>,
}

impl Phone {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("osmund-telephony-{}-{n}", std::process::id()));
        for d in ["home", "run"] {
            fs::create_dir_all(root.join(d)).unwrap();
        }
        let inside = Inside {
            send_as: "sent".into(),
            store: root.join("data/comms.db"),
            since: 1_798_740_000,
            ..Inside::default()
        };
        let fake = Fake(Arc::new(Mutex::new(inside)), root.join("modem"));
        Self {
            root,
            fake,
            watcher: None,
        }
    }

    fn with_modem() -> Self {
        let p = Self::new();
        p.fake.start();
        p
    }

    fn watched(mut self) -> Self {
        let log = fs::File::create(self.root.join("log")).unwrap();
        let mut c = self.command();
        c.arg("watch").stdin(Stdio::null());
        c.stdout(log.try_clone().unwrap()).stderr(log);
        self.watcher = Some(c.spawn().unwrap());
        self.until("the watcher starts", |_| true);
        self
    }

    fn command(&self) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_osmund-telephony"));
        c.env("HOME", self.root.join("home"))
            .env("XDG_RUNTIME_DIR", self.root.join("run"))
            .env("OSMUND_TELEPHONY_STATE_DIR", self.root.join("data"))
            .env("OSMUND_MODEM_SOCKET", self.root.join("modem"))
            .env("OSMUND_TELEPHONY_PLAYER", "/bin/true");
        c
    }

    fn run(&self, args: &[&str]) -> Value {
        let out = self.command().args(args).output().unwrap();
        assert!(
            out.stderr.is_empty(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(v["ok"] == true, out.status.success());
        v
    }

    /// As the shell asks: on stdin.
    fn ask(&self, q: &Value) -> Value {
        let mut c = self.command();
        let mut child = c
            .arg("ask")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        writeln!(child.stdin.take().unwrap(), "{q}").unwrap();
        serde_json::from_slice(&child.wait_with_output().unwrap().stdout).unwrap()
    }

    fn state(&self) -> Option<Value> {
        let raw = fs::read_to_string(self.root.join("run/telephony.json")).ok()?;
        Some(serde_json::from_str(&raw).expect("the state file is always whole"))
    }

    fn until(&self, what: &str, test: impl Fn(&Value) -> bool) -> Value {
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            if let Some(s) = self.state().filter(|s| test(s)) {
                return s;
            }
            sleep(Duration::from_millis(10));
        }
        let log = fs::read_to_string(self.root.join("log")).unwrap_or_default();
        panic!("never happened: {what}\n{:?}\n{log}", self.state());
    }

    fn last(&self) -> Value {
        let t = self.run(&["sms-thread", MO]);
        t["messages"].as_array().unwrap().last().unwrap().clone()
    }
}

impl Drop for Phone {
    fn drop(&mut self) {
        if let Some(w) = &mut self.watcher {
            let _ = w.kill();
            let _ = w.wait();
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn save(p: &Phone, name: &str, number: &str) -> Value {
    p.ask(&json!({"cmd": "contact-save", "name": name, "numbers": [{"label": "Mobile", "number": number}]}))
}

fn in_progress(s: &Value) -> bool {
    !s["call"].is_null()
}

#[test]
fn contacts() {
    let p = Phone::new();
    let mo = p.ask(&json!({"cmd": "contact-save", "name": " Mo  Farah ", "email": "mo@example.com", "notes": "Runs", "favourite": true, "numbers": [
        {"label": "Mobile", "number": "07700 900123"}, {"label": "Work", "number": "020 7946 0123"}, {"label": "Home", "number": ""}]}));
    p.ask(&json!({"cmd": "contact-save", "name": "Édith"}));
    save(&p, "3 Mobile", "333");
    let all = p.run(&["contacts"])["contacts"].clone();
    let names: Vec<_> = all
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (&c["name"], &c["letter"]))
        .collect();
    assert_eq!(
        json!(names),
        json!([["Édith", "E"], ["Mo Farah", "M"], ["3 Mobile", "#"]])
    );
    assert_eq!(
        all[1]["numbers"].as_array().unwrap().len(),
        2,
        "an empty number is left out"
    );
    assert!(all[1]["find"].as_str().unwrap().contains("07700900123"));
    assert!(all[1]["pad"].as_str().unwrap().contains(" 32724"));

    assert_eq!(
        p.ask(&json!({"cmd": "contact-save", "name": ""}))["ok"],
        false
    );
    assert_eq!(save(&p, "X", "abc")["ok"], false);
    let again = p.ask(
        &json!({"cmd": "contact-save", "id": mo["id"], "name": "Mo", "numbers": all[1]["numbers"]}),
    );
    assert_eq!(again["id"], mo["id"]);

    let out = p.run(&["contacts-export"]);
    let path = out["path"].as_str().unwrap();
    assert_eq!((&out["count"], mode(Path::new(path))), (&json!(3), 0o600));
    assert_ne!(
        p.run(&["contacts-export"])["path"],
        out["path"],
        "a file is never replaced"
    );
    let back = p.run(&["contacts-import", path]);
    assert_eq!(
        (&back["added"], &back["already"]),
        (&json!(0), &json!(3)),
        "the same people are not added twice"
    );
    p.run(&["contact-delete", &mo["id"].to_string()]);
    assert_eq!(p.run(&["contacts-import", path])["added"], 1);
    assert_eq!(
        p.run(&["contacts-files"])["files"][0]["folder"],
        "Documents"
    );

    assert_eq!(mode(&p.root.join("data/comms.db")), 0o600);
    assert_eq!(mode(&p.root.join("data")), 0o700);
    assert_eq!(p.run(&["country", "es"])["country"], "ES");
    assert_eq!(p.run(&["country", "XX"])["ok"], false);
}

#[test]
fn no_modem_is_said_plainly() {
    let p = Phone::new().watched();
    let s = p.state().unwrap();
    assert!(s["modem"]["text"].as_str().unwrap().starts_with("No modem"));
    assert!(s["call"].is_null() && s["modem"]["calls"] == false);
    assert_eq!(p.run(&["status"])["present"], false);
    let r = p.run(&["dial", "999"]);
    let why = r["error"].as_str().unwrap();
    assert!(
        why.contains("999 did not go through") && why.contains("No modem"),
        "{why}"
    );
    p.run(&["sms-send", MO, "hello"]);
    assert_eq!(
        p.last()["state"],
        "failed",
        "it is kept, and marked as not sent"
    );
    assert_eq!(p.run(&["calls"])["groups"], json!([]), "nothing is made up");
}

#[test]
fn dialling() {
    let p = Phone::with_modem().watched();
    assert_eq!(p.run(&["dial", "not-a-number!"])["ok"], false);
    assert!(p.fake.did("dial").is_empty());
    for (typed, sent) in [
        ("999", "999"),
        ("112", "112"),
        ("101", "101"),
        ("111", "111"),
        ("07700 900123", MO),
    ] {
        p.fake.on().calls.clear();
        assert_eq!(p.run(&["dial", typed])["ok"], true);
        assert_eq!(
            p.fake.did("dial").last().unwrap()["number"],
            sent,
            "emergency numbers go as typed"
        );
    }
    let s = p.until("it dials", |s| {
        s["call"]["state"] == "dialling" && s["call"]["key"] == MO
    });
    let id = s["call"]["id"].as_str().unwrap().to_string();
    p.fake.turn(&id, "active");
    let s = p.until("they answer", |s| s["call"]["state"] == "active");
    assert!(s["call"]["answered"].is_i64());
    assert_eq!(
        (&s["audio"]["can_mute"], &s["audio"]["can_speaker"]),
        (&json!(true), &json!(false))
    );
    p.run(&["dtmf", "12#"]);
    assert_eq!(
        p.fake.did("dtmf"),
        [json!({"action": "dtmf", "id": id, "keys": "12#"})]
    );
    assert_eq!(p.run(&["mute", "on"])["ok"], true);

    p.fake.on().pending = 1; // End, before the modem can end it
    assert_eq!(p.run(&["hangup"])["ended"], 1);
    assert_eq!(p.fake.did("hangup").len(), 2);
    let s = p.until("it ends", |s| s["call"].is_null());
    assert_eq!(
        (&s["ended"]["id"], &s["ended"]["answered"]),
        (&json!(id), &json!(true))
    );
    p.until("the modem may forget it", |_| p.fake.on().calls.is_empty());

    p.fake.change(|m| m.no_service = true);
    assert_eq!(
        p.until("no service", |s| s["modem"]["calls"] == false)["modem"]["short"],
        "No service"
    );
    let tried = p.fake.did("dial").len();
    let r = p.run(&["dial", "999"]);
    assert!(r["error"].as_str().unwrap().contains("Use another phone"));
    assert_eq!(
        p.fake.did("dial").len(),
        tried + 1,
        "an emergency call is tried all the same"
    );
}

#[test]
fn incoming_calls() {
    let p = Phone::with_modem().watched();
    save(&p, "Mo", "07700 900123");
    p.fake.ring("a", MO);
    let s = p.until("it rings", in_progress);
    let c = &s["call"];
    assert!(
        c["ringing"] == true
            && c["incoming"] == true
            && c["name"] == "Mo"
            && c["number"] == "07700 900123"
    );
    assert!(p.fake.did("accept").is_empty(), "nothing answers by itself");
    assert_eq!(p.run(&["accept"])["ok"], true);
    p.until("it is answered", |s| {
        s["call"]["state"] == "active" && s["call"]["ringing"] == false
    });
    p.fake.turn("a", "terminated");
    assert_eq!(p.until("it is over", |s| !in_progress(s))["missed"], 0);

    p.fake.ring("b", MO);
    p.until("it rings again", in_progress);
    p.run(&["hangup"]);
    assert_eq!(
        p.until("it is declined", |s| !in_progress(s))["missed"],
        0,
        "declined is not missed"
    );

    for id in ["c", "d"] {
        p.fake.ring(id, "0044 7700 900123");
        p.until("it rings", in_progress);
        p.fake.turn(id, "terminated");
        p.until("they give up", |s| !in_progress(s));
    }
    p.fake.ring("e", "");
    assert_eq!(
        p.until("a withheld number", in_progress)["call"]["name"],
        "No caller ID"
    );
    p.fake.turn("e", "terminated");
    p.until("three are missed", |s| s["missed"] == 3);
    let groups = p.run(&["calls"])["groups"].clone();
    let short: Vec<_> = groups
        .as_array()
        .unwrap()
        .iter()
        .map(|g| (&g["name"], &g["kind"], &g["count"]))
        .collect();
    assert_eq!(
        json!(short),
        json!([
            ["No caller ID", "missed", 1],
            ["Mo", "missed", 2],
            ["Mo", "declined", 2]
        ])
    );
    p.run(&["calls-seen"]);
    p.until("they are seen", |s| s["missed"] == 0);

    p.fake.ring("f", MO);
    p.until("it rings", in_progress);
    p.fake.stop();
    let s = p.until("the modem goes", |s| s["modem"]["present"] == false);
    assert!(s["call"].is_null(), "a call can't be shown without a modem");
    p.fake.on().calls.clear();
    p.fake.start();
    p.until("the modem is back, and that call is over", |s| {
        s["modem"]["calls"] == true && s["missed"] == 1
    });
}

/// osmund-notify leaves the file while nobody wants to be disturbed. The sound's own file is there once it was played.
#[test]
fn texts_can_be_quiet_but_calls_ring() {
    let p = Phone::with_modem().watched();
    let run = p.root.join("run");
    let text = |id: &str| {
        let t = json!({"id": id, "number": MO, "text": "hi", "timestamp": "2026-12-31T18:00:00+00:00", "data": ""});
        p.fake.change(|m| m.received = vec![t]);
    };
    fs::write(run.join("texts-quiet"), "").unwrap();
    text("sit:a");
    p.until("it comes", |s| s["unread"] == 1);
    sleep(Duration::from_millis(200));
    assert!(!run.join("telephony-text.wav").exists());
    p.fake.ring("c1", MO);
    p.until("it rings", in_progress);
    let end = Instant::now() + Duration::from_secs(5);
    while !run.join("telephony-ring.wav").exists() {
        assert!(Instant::now() < end, "a call always rings");
        sleep(Duration::from_millis(20));
    }
    p.fake.turn("c1", "terminated");
    p.until("it is over", |s| !in_progress(s));
    fs::remove_file(run.join("texts-quiet")).unwrap();
    text("sit:b");
    p.until("another", |s| s["unread"] == 2);
    let end = Instant::now() + Duration::from_secs(5);
    while !run.join("telephony-text.wav").exists() {
        assert!(Instant::now() < end, "and now a text is heard");
        sleep(Duration::from_millis(20));
    }
}

#[test]
fn texts_are_stored_before_the_modem_forgets_them() {
    let p = Phone::with_modem().watched();
    p.fake.change(|m| {
        m.received = vec![
            json!({"id": "sit:a", "number": MO, "text": SECRET, "timestamp": "2026-12-31T18:00:00+00:00", "data": ""}),
            json!({"id": "sit:b", "number": "HMRC", "text": "", "timestamp": "2026-12-31T18:01:00+00:00", "data": "0a0b"}),
        ];
    });
    let s = p.until("both come", |s| {
        s["unread"] == 2 && p.fake.on().received.is_empty()
    });
    assert_eq!(s["arrived"]["name"], "HMRC");
    let kept = p.fake.on().kept.clone();
    let secret = Some(SECRET.to_string());
    assert_eq!(
        kept,
        [secret.clone(), secret, Some(String::new())],
        "in the store before every delete"
    );
    let threads = p.run(&["sms-list"])["threads"].clone();
    assert_eq!(
        (&threads[0]["count"], &threads[1]["count"]),
        (&json!(1), &json!(1)),
        "one that came round again is one text"
    );
    assert!(
        threads[0]["name"] == "HMRC"
            && threads[0]["last"]["picture"] == true
            && threads[0]["reply"] == false
    );
    assert!(threads[1]["reply"] == true && threads[1]["messages"][0]["text"] == SECRET);
    assert_eq!(p.run(&["sms-thread", "hmrc"])["name"], "HMRC");

    let raw = fs::read_to_string(p.root.join("run/telephony.json")).unwrap();
    assert!(
        !raw.contains(SECRET),
        "the lock screen's file has no message text"
    );
    assert_eq!(mode(&p.root.join("run/telephony.json")), 0o600);
    p.run(&["sms-read", "07700 900123"]);
    p.until("one is read", |s| s["unread"] == 1);
    let log = fs::read_to_string(p.root.join("log")).unwrap();
    assert!(log.contains("texts stored"));
    assert!(
        ![SECRET, "7700", "HMRC"].iter().any(|s| log.contains(s)),
        "{log}"
    );
}

#[test]
fn sending_and_trying_again() {
    let p = Phone::with_modem().watched();
    let r = p.run(&["sms-send", "07700 900123", "Hello", "from", "OSmund"]);
    assert_eq!(r["message"]["state"], "sent");
    let sent = p.fake.did("sms-send")[0].clone();
    assert_eq!(
        (&sent["text"], &sent["number"]),
        (&json!("Hello from OSmund"), &json!(MO))
    );

    p.fake.on().send_as = "failed".into();
    let r = p.ask(&json!({"cmd": "sms-send", "number": MO, "text": SECRET}));
    let id = r["message"]["id"].to_string();
    let end = Instant::now() + Duration::from_secs(8);
    while p.last()["state"] == "sending" && Instant::now() < end {
        sleep(Duration::from_millis(20));
    }
    let bad = p.last();
    assert!(bad["state"] == "failed" && bad["error"].as_str().unwrap().contains("rejected"));
    p.fake.on().send_as = "sent".into();
    assert_eq!(p.run(&["sms-retry", &id])["state"], "sent");
    let tries = p.fake.did("sms-send");
    assert_ne!(tries[1]["request_id"], tries[2]["request_id"]);
    assert_eq!(
        p.run(&["sms-thread", MO])["messages"]
            .as_array()
            .unwrap()
            .len(),
        2,
        "still one bubble"
    );
    p.run(&["sms-retry", &id]);
    assert_eq!(
        p.fake.did("sms-send").len(),
        3,
        "a text that went is not sent again"
    );

    p.fake.on().send_as = "lost".into();
    assert_eq!(
        p.run(&["sms-send", MO, "Lost"])["message"]["state"],
        "sent",
        "asks what became of it"
    );
    p.fake.on().send_as = "unknown".into();
    assert_eq!(
        p.run(&["sms-send", MO, "Who knows"])["message"]["state"],
        "unknown"
    );
    p.fake
        .on()
        .outgoing
        .values_mut()
        .for_each(|v| *v = "sent".into());
    let n = p.fake.did("sms-send").len();
    assert_eq!(
        p.run(&["sms-retry", &p.last()["id"].to_string()])["state"],
        "sent"
    );
    assert_eq!(
        p.fake.did("sms-send").len(),
        n,
        "it had gone, so it is not sent twice"
    );
    assert_eq!(p.run(&["sms-send", MO, " "])["ok"], false);
    assert_eq!(p.run(&["sms-send", "HMRC", "x"])["ok"], false);
}

#[test]
fn a_one_time_code_is_offered_for_a_while_on_an_unlocked_phone() {
    let p = Phone::new();
    let ask = |unlocked: bool| p.ask(&json!({"cmd": "code", "unlocked": unlocked}));
    let none = json!({"ok": true});
    assert_eq!(ask(true), none);
    let text = "Your one-time passcode is 204881. Never share it.";
    p.run(&["sms-receive", "Lloyds", text]);
    let said = ask(true);
    assert_eq!(said["code"], "204881");
    assert!(said["age_s"].as_i64().unwrap() < 5);
    assert_eq!(
        said.as_object().unwrap().len(),
        3,
        "the code and its age, never the text or who sent it"
    );
    assert_eq!(ask(false), none, "a locked phone says nothing");
    assert_eq!(
        p.run(&["code"]),
        none,
        "nor does one that isn't said to be unlocked"
    );
    let db = Connection::open(p.root.join("data/comms.db")).unwrap();
    db.execute("UPDATE texts SET at = at - 290", []).unwrap();
    assert_eq!(ask(true)["code"], "204881");
    db.execute("UPDATE texts SET at = at - 15", []).unwrap();
    assert_eq!(ask(true), none, "too old");
    db.execute("UPDATE texts SET at = at + 305", []).unwrap();
    p.run(&["sms-receive", "07700 900123", "Are you nearly here?"]);
    assert_eq!(ask(true), none, "only the newest text counts");
}

#[test]
fn long_threads_come_in_pages() {
    let p = Phone::new();
    p.run(&["sms-receive", "07700 900123", "n0"]);
    let db = Connection::open(p.root.join("data/comms.db")).unwrap();
    for i in 1..70 {
        let sql = "INSERT INTO texts(number,key,incoming,text,at,state,read) VALUES (?1,?1,1,?2,?3,'received',0)";
        db.execute(sql, (MO, format!("n{i}"), i)).unwrap();
    }
    let t = p.run(&["sms-list"])["threads"].clone();
    assert_eq!(
        t.as_array().unwrap().len(),
        1,
        "07700... and +447700... are one person"
    );
    assert!(
        t[0]["count"] == 70
            && t[0]["unread"] == 70
            && t[0]["messages"].as_array().unwrap().len() == 25
    );
    let page = p.run(&["sms-thread", MO]);
    let m = page["messages"].as_array().unwrap();
    assert!(page["more"] == true && m.len() == 60 && m[59]["text"] == "n69");
    let older = p.run(&["sms-thread", MO, &m[0]["id"].to_string()]);
    assert!(
        older["more"] == false
            && older["messages"].as_array().unwrap().len() == 10
            && older["messages"][9]["text"] == "n9"
    );
    p.run(&["sms-delete", &m[59]["id"].to_string()]);
    assert_eq!(p.run(&["sms-list"])["threads"][0]["last"]["text"], "n68");
    p.run(&["thread-delete", "07700900123"]);
    assert_eq!(p.run(&["sms-list"])["threads"], json!([]));
}
