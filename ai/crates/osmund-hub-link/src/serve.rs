//! Who may come in, and one thread per connection.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use osmund_ai_core::link::auth::{self, Envelope, Signed};
use osmund_ai_core::link::*;
use osmund_ai_core::{Event, EventKind, WatchLine};
use osmund_headless::link as tailnet;
use p256::SecretKey;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::guard::{self, held, Bucket, Nonces};
use crate::hub;
use crate::ops::{Ask, Sight};
use crate::settings::{self, Paired, Phone, Settings};

const CALLERS: usize = 16;
const PER_DEVICE: usize = 4;
/// From the first byte to the end of a request
const PATIENCE: Duration = Duration::from_secs(15);
/// For the bytes of a file, which may come over a slow line
const UPLOAD_PATIENCE: Duration = Duration::from_secs(300);
const UPLOADS_KEPT: Duration = Duration::from_secs(3600);
const UPLOADS_MOST: u64 = 10 * MAX_ATTACHMENT;
const LOOK_AGAIN: Duration = Duration::from_secs(30);
/// Asking the companion about policy starts Python, about a second's work: only when a policy file changed, and this often
const ASK_AGAIN: Duration = Duration::from_secs(600);
const POLICY: [&str; 4] =
    ["/etc/osmund/ai-policy.toml", "/etc/osmund/managed/ai.json", "/etc/obuntu/ai-policy.toml", "/etc/obuntu/managed/ai.json"];

struct Server {
    key: SecretKey,
    nonces: Nonces,
    callers: AtomicUsize,
    each: Mutex<HashMap<String, usize>>,
    /// A newer watch from the same phone ends the older one.
    watches: Mutex<HashMap<String, u64>>,
    next_watch: AtomicU64,
    asks: Bucket<String>,
    starts: Bucket<String>,
    strangers: Bucket<String>,
    pairings: Bucket<&'static str>,
    wrong_passwords: Bucket<&'static str>,
    one_message: Mutex<()>,
    one_pairing: Mutex<()>,
    uploading: Mutex<()>,
}

/// Counts someone for as long as it lives.
struct Seat<'a>(&'a Server, Option<String>);

impl Drop for Seat<'_> {
    fn drop(&mut self) {
        match &self.1 {
            None => {
                self.0.callers.fetch_sub(1, Ordering::SeqCst);
            }
            Some(d) => {
                let mut each = held(&self.0.each);
                if let Some(n) = each.get_mut(d) {
                    *n -= 1;
                    if *n == 0 {
                        each.remove(d);
                    }
                }
            }
        }
    }
}

/// On, allowed by the phone companion and by organisation policy. The unit's ExecCondition too.
pub fn allowed() -> bool {
    switched_on() && hub::run(&hub::companion(), &["allowed".into()], None).is_ok_and(|(ok, _)| ok)
}

fn switched_on() -> bool {
    Settings::load().enabled && settings::companion_on()
}

fn policy_files() -> [Option<SystemTime>; 4] {
    POLICY.map(|p| fs::metadata(p).and_then(|m| m.modified()).ok())
}

pub fn testing() -> bool {
    std::env::var("OSMUND_TESTING").is_ok_and(|v| v == "1")
}

/// Tests that ask for a lot in a short time say how many times the usual limits they need.
fn limit(usual: u32) -> u32 {
    let times = std::env::var("OSMUND_HUB_LINK_LIMITS").ok().and_then(|v| v.parse().ok()).filter(|_| testing());
    usual * times.unwrap_or(1)
}

/// The address to listen on: Tailscale's, and nothing else will do.
fn address() -> Result<IpAddr, String> {
    let said = tailnet::address()?;
    let a: IpAddr = said.parse().map_err(|_| "Tailscale isn't connected".to_string())?;
    if client::is_tailnet(a) || (testing() && a.is_loopback()) {
        Ok(a)
    } else {
        Err(format!("{a} isn't a Tailscale address"))
    }
}

pub fn serve() -> Result<(), String> {
    if !allowed() {
        return Err("AI Hub on your phone is off, or not allowed".into());
    }
    let port = std::env::var("OSMUND_HUB_LINK_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(DEFAULT_PORT);
    let _ = fs::remove_dir_all(uploads());
    let server = Arc::new(Server {
        key: settings::identity()?,
        nonces: Nonces::new().map_err(|e| e.to_string())?,
        callers: AtomicUsize::new(0),
        each: Mutex::default(),
        watches: Mutex::default(),
        next_watch: AtomicU64::new(0),
        asks: Bucket::new(limit(40), limit(120)),
        starts: Bucket::new(limit(10), limit(20)),
        strangers: Bucket::new(10, 10),
        pairings: Bucket::new(10, 10),
        wrong_passwords: Bucket::new(5, 1),
        one_message: Mutex::default(),
        one_pairing: Mutex::default(),
        uploading: Mutex::default(),
    });
    let at = loop {
        match address() {
            Ok(a) => break a,
            Err(why) => {
                eprintln!("osmund-hub-link: waiting for Tailscale: {why}");
                thread::sleep(LOOK_AGAIN);
                if !switched_on() {
                    return Ok(());
                }
            }
        }
    };
    let door = TcpListener::bind((at, port)).map_err(|e| format!("{at}:{port}: {e}"))?;
    println!("osmund-hub-link: open to your paired phones at {at}:{port}");
    thread::spawn(move || {
        let (mut files, mut asked) = (policy_files(), Instant::now());
        loop {
            thread::sleep(LOOK_AGAIN);
            let now = policy_files();
            let ask = now != files || asked.elapsed() >= ASK_AGAIN;
            if ask {
                (files, asked) = (now, Instant::now());
            }
            if !(if ask { allowed() } else { switched_on() }) {
                println!("osmund-hub-link: switched off");
                std::process::exit(0);
            }
            // Another address: start again there. None for now: the old one is unreachable anyway.
            if address().is_ok_and(|a| a != at) {
                std::process::exit(1);
            }
            clear_uploads();
        }
    });
    for c in door.incoming() {
        let Ok(c) = c else {
            thread::sleep(Duration::from_millis(100));
            continue;
        };
        if server.callers.fetch_add(1, Ordering::SeqCst) >= CALLERS {
            server.callers.fetch_sub(1, Ordering::SeqCst);
            continue;
        }
        let server = Arc::clone(&server);
        let _ = thread::Builder::new().name("caller".into()).spawn(move || {
            let _seat = Seat(&server, None);
            server.visit(c);
        });
    }
    Ok(())
}

/// Reads with one deadline for everything, so a caller can't sit there sending a byte at a time.
struct Until<'a>(&'a TcpStream, Instant);

impl Read for Until<'_> {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        let left = self.1.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.0.set_read_timeout(Some(left))?;
        self.0.read(b)
    }
}

fn refusal(e: &LinkError) -> Value {
    json!({"error": e.message, "code": e.code})
}

/// Turned away before anything is read. What they sent is thrown away, or the words wouldn't arrive.
fn at_the_door(c: &TcpStream, code: Code, words: &str) {
    let _ = auth::write_frame(&mut &*c, refusal(&LinkError::new(code, words)).to_string().as_bytes());
    let _ = c.shutdown(Shutdown::Write);
    let _ = io::copy(&mut Until(c, Instant::now() + Duration::from_secs(1)).take(1 << 20), &mut io::sink());
}

/// The answers to one request, numbered and signed.
struct Answers<'a> {
    stream: &'a TcpStream,
    key: &'a SecretKey,
    nonce: String,
    n: u64,
}

impl Answers<'_> {
    fn send(&mut self, mut v: Value) -> io::Result<()> {
        guard::blank_secrets(&mut v);
        let mut body = v.to_string();
        if body.len() > MAX_ANSWER / 3 {
            body = refusal(&LinkError::new(Code::TooBig, "That is too much to send to a phone.")).to_string();
        }
        let frame = Signed::new(self.key, &self.nonce, self.n, body);
        self.n += 1;
        auth::write_frame(&mut &*self.stream, &serde_json::to_vec(&frame).map_err(io::Error::other)?)
    }
    fn ok(&mut self, v: Value) -> io::Result<()> {
        self.send(json!({"ok": true, "data": v}))
    }
}

impl Server {
    fn visit(&self, c: TcpStream) {
        let _ = c.set_nodelay(true);
        let _ = c.set_write_timeout(Some(Duration::from_secs(30)));
        let Ok(from) = c.peer_addr() else { return };
        // Tailscale's word first. Nothing they send is read before it, and they aren't told why.
        let node = match tailnet::caller(from) {
            Ok(n) if self.strangers.has_room(n.clone()) => n,
            Ok(_) => return at_the_door(&c, Code::Limited, "Too many tries. Wait a minute."),
            Err(why) => {
                if self.strangers.take(from.ip().to_string()) {
                    eprintln!("osmund-hub-link: {}: {why}", from.ip());
                }
                return;
            }
        };
        let set = Settings::load();
        if !set.enabled || !settings::companion_on() {
            return;
        }
        let list = settings::paired();
        let named = set.phones.iter().filter(|(_, p)| p.node == node);
        let (here, removed): (Vec<_>, Vec<_>) = named.partition(|(id, _)| list.iter().any(|d| d.id == **id));
        let pairing = settings::pairing_open();
        if here.is_empty() && !pairing {
            return if removed.is_empty() {
                at_the_door(&c, Code::Unpaired, "This phone isn't paired with the computer.")
            } else {
                at_the_door(&c, Code::Revoked, "This phone was removed on the computer.")
            };
        }
        let Ok(raw) = auth::read_frame(&mut Until(&c, Instant::now() + PATIENCE), MAX_REQUEST) else { return };
        let v: Value = serde_json::from_slice(&raw).unwrap_or(Value::Null);
        if v.get("pairkey").is_some() || v.get("pair").is_some() {
            let said = if pairing { self.pair(&v, from, &node) } else {
                Err(LinkError::new(Code::Unpaired, "Make a new pairing code on the computer first."))
            };
            let _ = auth::write_frame(&mut &c, said.unwrap_or_else(|e| refusal(&e)).to_string().as_bytes());
            return;
        }
        let Ok(e) = serde_json::from_value::<Envelope>(v) else { return };
        if !auth::good_nonce(&e.nonce) {
            return;
        }
        let mut answers = Answers { stream: &c, key: &self.key, nonce: e.nonce.clone(), n: 0 };
        if let Err(err) = self.request(&e, &node, &set, &list, &mut answers) {
            let mut v = refusal(&err);
            if err.code == Code::Stale {
                v["epoch"] = self.nonces.epoch.clone().into();
                v["now"] = auth::now().into();
            }
            let _ = answers.send(v);
        }
        // Waits for the phone to take it: closing with something unread would cut the answer off
        let _ = c.shutdown(Shutdown::Write);
        let _ = io::copy(&mut Until(&c, Instant::now() + Duration::from_secs(1)).take(1 << 20), &mut io::sink());
    }

    /// A request that says it is from a paired phone.
    fn request(&self, e: &Envelope, node: &str, set: &Settings, list: &[Paired], answers: &mut Answers) -> hub::Result<()> {
        let refuse = |code, words: &str| Err(LinkError::new(code, words));
        let device = list.iter().find(|d| d.id == e.device);
        let signed = device.is_some_and(|d| auth::unb64u(&d.key).is_some_and(|k| e.verify(&k)));
        let Some(device) = device.filter(|_| signed && e.v == VERSION) else {
            self.strangers.take(node.into());
            guard::log(&printable(&e.device), "", "", "", "wrong key");
            return if set.phones.get(&e.device).is_some_and(|p| p.node == node) && device.is_none() {
                refuse(Code::Revoked, "This phone was removed on the computer.")
            } else {
                refuse(Code::Unpaired, "The computer doesn't know this phone. Pair it again.")
            };
        };
        // The right key from the wrong device is a copied key
        let Some(phone) = set.phones.get(&device.id).filter(|p| p.node == node) else {
            self.strangers.take(node.into());
            guard::log(&device.id, &device.name, "", "", "another device");
            return refuse(Code::NotAllowed, "This phone's key came from another Tailscale device. Choose the phone's device on the computer, or pair again.");
        };
        if !self.nonces.fresh(&device.id, &e.epoch, e.ts, &e.nonce) {
            return refuse(Code::Stale, "That request is old.");
        }
        if !phone.on {
            return refuse(Code::NotAllowed, "AI Hub isn't switched on for this phone. On the computer: Connect, Phone companion, AI Hub on your phone.");
        }
        let req: Request = serde_json::from_str(&e.body)
            .map_err(|_| LinkError::new(Code::BadRequest, "The computer doesn't know that request. Update both."))?;
        if !self.asks.take(device.id.clone()) || (starts_work(&req) && !self.starts.take(device.id.clone())) {
            guard::log(&device.id, &device.name, op_name(&req), "", "limited");
            return refuse(Code::Limited, "That was a lot at once. Wait a minute.");
        }
        let _seat = {
            let mut each = held(&self.each);
            let n = each.entry(device.id.clone()).or_default();
            if *n >= PER_DEVICE {
                return refuse(Code::Limited, "This phone has too many connections open.");
            }
            *n += 1;
            drop(each);
            Seat(self, Some(device.id.clone()))
        };
        if auth::now().saturating_sub(phone.last_seen) > 60 {
            let _ = Settings::change(|s| {
                if let Some(p) = s.phones.get_mut(&device.id) {
                    p.last_seen = auth::now();
                }
            });
        }
        let ask = Ask { phone, id: &device.id, name: &device.name, uploads: uploads().join(&device.id) };
        let done = self.carry_out(&req, &ask, device, answers);
        let result = done.as_ref().map_or_else(|e| json!(e.code).as_str().unwrap_or("failed").to_string(), |()| "ok".into());
        if result != "ok" || !is_reading(&req) {
            guard::log(&device.id, &device.name, op_name(&req), thread_of(&req), &result);
        }
        done
    }

    fn carry_out(&self, req: &Request, ask: &Ask, device: &Paired, answers: &mut Answers) -> hub::Result<()> {
        // An answer that can't be delivered has nobody to hear about it
        let sent = |r: io::Result<()>| r.or(Ok(()));
        match req {
            Request::Watch { after } => {
                self.watch(after.as_ref(), ask.phone, device, answers);
                Ok(())
            }
            Request::Attach(a) => self.upload(a, &ask.uploads, answers),
            Request::Attachment { id, attachment } => {
                let (meta, bytes) = ask.attachment(id, attachment)?;
                sent(answers.ok(meta).and_then(|()| auth::write_frame(&mut &*answers.stream, &bytes)))
            }
            _ => {
                // One message at a time, so the same one sent twice at once is still one
                let _one = starts_work(req).then(|| held(&self.one_message));
                let v = ask.answer(req)?;
                sent(answers.ok(v))
            }
        }
    }

    // ---- pairing: the companion's, with its checks ------------------------------------------

    fn pair(&self, v: &Value, from: SocketAddr, node: &str) -> hub::Result<Value> {
        let refuse = |code, words: &str| Err(LinkError::new(code, words));
        let _one = held(&self.one_pairing);
        if !self.pairings.take("all") {
            return refuse(Code::Limited, "Too many tries. Wait a minute.");
        }
        let relay = |body: &str| hub::json(&hub::companion(), &["pair-relay".into()], Some(body.as_bytes()));
        let Some(ask) = v.get("pair") else {
            let v = relay("")?;
            return serde_json::from_str(v.get("body").and_then(Value::as_str).unwrap_or(""))
                .map_err(|_| hub::failed("The phone companion didn't answer."));
        };
        if !self.wrong_passwords.has_room("all") {
            return refuse(Code::Limited, "Too many wrong passwords. Wait a few minutes, then make a new code.");
        }
        let v = relay(&ask.to_string())?;
        let body: Value = serde_json::from_str(v.get("body").and_then(Value::as_str).unwrap_or("")).unwrap_or(Value::Null);
        let words = body.get("error").and_then(Value::as_str).unwrap_or("The code is wrong or too old. Make a new one.");
        match v.get("status").and_then(Value::as_u64) {
            Some(200) => {}
            Some(403) => {
                self.wrong_passwords.take("all");
                if !self.wrong_passwords.has_room("all") {
                    let _ = hub::run(&hub::companion(), &["pair-cancel".into()], None);
                }
                guard::log("", "", "pair", "", "wrong password");
                return refuse(Code::WrongPassword, "That isn't the login password of this computer's user.");
            }
            Some(429) => return refuse(Code::Limited, words),
            Some(409) | Some(426) => return refuse(Code::NotAllowed, words),
            _ => {
                self.strangers.take(node.into());
                guard::log("", "", "pair", "", "refused");
                return refuse(Code::Unpaired, "The code is wrong or too old. Make a new one.");
            }
        }
        let id = body.get("device").and_then(Value::as_str).unwrap_or("").to_string();
        let node_name = tailnet::devices()
            .ok()
            .and_then(|(_, all)| all.into_iter().find(|d| d.id == node))
            .map_or_else(|| from.ip().to_string(), |d| d.name);
        let phone = Phone { node: node.into(), node_name, ..Default::default() };
        guard::log(&id, body.get("name").and_then(Value::as_str).unwrap_or(""), "pair", "", "ok");
        Settings::change(|s| s.phones.insert(id, phone)).map_err(|_| hub::failed("The computer couldn't keep that."))?;
        Ok(v)
    }

    // ---- files --------------------------------------------------------------------------------

    fn upload(&self, a: &AttachReq, mine: &std::path::Path, answers: &mut Answers) -> hub::Result<()> {
        let bad = |w: &str| LinkError::new(Code::BadRequest, w);
        if a.size == 0 || !["picture", "file", "text"].contains(&a.kind.as_str()) || a.sha256.len() != 64 {
            return Err(bad("That isn't something to attach."));
        }
        if a.size > MAX_ATTACHMENT || (a.kind == "text" && a.size > 64 * 1024) {
            return Err(LinkError::new(Code::TooBig, "That is too big: 20 MB at most, and 64 KB of selected text."));
        }
        let disk = |_| hub::failed("The computer couldn't keep that file.");
        let _one = held(&self.uploading);
        clear_uploads();
        if size_of(mine) + a.size > UPLOADS_MOST {
            return Err(LinkError::new(Code::Limited, "Too many files are waiting. Send the message, or wait an hour."));
        }
        let first = if a.kind == "text" { 's' } else { 'f' };
        let id = format!("{first}{}", auth::b64u(&auth::random::<15>().map_err(disk)?).replace(['-', '_'], "0"));
        let dir = mine.join(&id);
        settings::private_dir(&dir).map_err(disk)?;
        let got = (|| {
            use std::os::unix::fs::OpenOptionsExt;
            let mut f = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(dir.join(safe_name(&a.name))).map_err(disk)?;
            answers.ok(json!({"go": true})).map_err(disk)?;
            let mut from = Until(answers.stream, Instant::now() + UPLOAD_PATIENCE);
            let mut len = [0u8; 4];
            let cut = |_| bad("The file didn't arrive whole.");
            from.read_exact(&mut len).map_err(cut)?;
            if u32::from_be_bytes(len) as u64 != a.size {
                return Err(bad("The file isn't as big as you said."));
            }
            let (mut left, mut sum, mut buf) = (a.size as usize, Sha256::new(), vec![0u8; 64 * 1024]);
            while left > 0 {
                let want = left.min(buf.len());
                let n = from.read(&mut buf[..want]).map_err(cut)?;
                if n == 0 {
                    return Err(bad("The file didn't arrive whole."));
                }
                sum.update(&buf[..n]);
                f.write_all(&buf[..n]).map_err(disk)?;
                left -= n;
            }
            let sum: String = sum.finalize().iter().map(|b| format!("{b:02x}")).collect();
            if sum != a.sha256.to_ascii_lowercase() { Err(bad("The file changed on the way.")) } else { Ok(()) }
        })();
        if got.is_err() {
            let _ = fs::remove_dir_all(&dir);
        }
        got?;
        let _ = answers.ok(json!({"upload": id}));
        Ok(())
    }

    // ---- live events --------------------------------------------------------------------------

    fn watch(&self, after: Option<&Cursor>, phone: &Phone, device: &Paired, answers: &mut Answers) {
        let me = self.next_watch.fetch_add(1, Ordering::SeqCst);
        held(&self.watches).insert(device.id.clone(), me);
        let mut args = vec!["threads", "watch", "--jsonl", "--cursor"];
        if after.is_some() {
            args.push("--after=-");
        }
        let child = Command::new(hub::ai())
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        let Ok(child) = child else {
            let _ = answers.send(refusal(&hub::failed("The AI Hub isn't installed on the computer.")));
            return;
        };
        let mut child = Ends(child);
        if let Some(mut i) = child.0.stdin.take() {
            let _ = i.write_all(json!(after.cloned().unwrap_or_default()).to_string().as_bytes());
        }
        let Some(lines) = child.0.stdout.take() else { return };
        // A short line-up: when the phone is slow, the hub's command waits, and nothing piles up
        let (tx, rx) = mpsc::sync_channel::<String>(64);
        thread::spawn(move || {
            for l in BufReader::new(lines).lines().map_while(io::Result::ok) {
                if tx.send(l).is_err() {
                    break;
                }
            }
        });
        if answers.ok(Value::Null).is_err() {
            return;
        }
        let mut sight = Sight::new(&phone.permissions);
        // Threads the phone asked about are told as gone when it can't see them, whatever the reason
        let asked: HashSet<&String> = after.iter().flat_map(|c| c.keys()).collect();
        let mut last_word = Instant::now();
        let mut looked = Instant::now();
        loop {
            let line = match rx.recv_timeout(Duration::from_millis(500)) {
                Ok(l) => Some(l),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(_) => return,
            };
            if looked.elapsed() >= Duration::from_millis(500) {
                looked = Instant::now();
                // Removed, switched off or allowed something else: it ends here, and the phone asks again
                let now = Settings::load();
                let same = now.enabled
                    && settings::companion_on()
                    && now.phones.get(&device.id).is_some_and(|p| {
                        p.on && p.node == phone.node && p.permissions == phone.permissions
                    })
                    && settings::paired().contains(device)
                    && held(&self.watches).get(&device.id) == Some(&me);
                if !same {
                    return;
                }
            }
            let mut frames = Vec::new();
            if let Some(v) = line.and_then(|l| serde_json::from_str::<Value>(&l).ok()) {
                if let Some(all) = v.get("cursor").and_then(Value::as_object) {
                    let project = |id: &str| v.pointer("/projects").and_then(|p| p.get(id)).and_then(Value::as_str).unwrap_or("");
                    let (seen, hidden): (Vec<_>, Vec<_>) = all.iter().partition(|(id, _)| sight.sees(project(id)));
                    let cursor: serde_json::Map<_, _> = seen.into_iter().map(|(k, v)| (k.clone(), v.clone())).collect();
                    frames.push(json!({ "cursor": cursor }));
                    frames.extend(hidden.iter().filter(|(id, _)| asked.contains(id)).map(|(id, _)| {
                        let event = Event {
                            kind: EventKind::Status,
                            text: "deleted".into(),
                            data: json!({"status": "deleted"}),
                            ..Default::default()
                        };
                        json!(WatchLine { thread_id: id.to_string(), event })
                    }));
                } else {
                    let project = v.get("project").and_then(Value::as_str).unwrap_or("").to_string();
                    if let Ok(w) = serde_json::from_value::<WatchLine>(v) {
                        // No project: it was gone before this watch began
                        let ours = sight.sees(&project) || (project.is_empty() && w.is_deleted() && asked.contains(&w.thread_id));
                        if ours {
                            frames.push(json!(w));
                        }
                    }
                }
            }
            if frames.is_empty() && last_word.elapsed() >= Duration::from_secs(PING_SECS) {
                frames.push(json!({"ping": auth::now()}));
            }
            for f in frames {
                last_word = Instant::now();
                if answers.send(f).is_err() {
                    return;
                }
            }
        }
    }
}

/// A command that ends when we do.
struct Ends(Child);
impl Drop for Ends {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn uploads() -> PathBuf {
    settings::state_dir().join("uploads")
}

/// Every upload's folder, over all phones.
fn each_upload(phone: &std::path::Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(phone).into_iter().flatten().flatten().map(|d| d.path())
}

fn clear_uploads() {
    for phone in each_upload(&uploads()) {
        for up in each_upload(&phone) {
            let made = fs::metadata(&up).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
            if made.elapsed().is_ok_and(|a| a > UPLOADS_KEPT) {
                let _ = fs::remove_dir_all(up);
            }
        }
    }
}

fn size_of(phone: &std::path::Path) -> u64 {
    each_upload(phone).flat_map(|u| each_upload(&u)).filter_map(|f| fs::metadata(f).ok()).map(|m| m.len()).sum()
}

/// A file name of our own from theirs: no folders, nothing hidden, not too long. The hub cleans the
/// name people see.
fn safe_name(s: &str) -> String {
    let last = s.rsplit(['/', '\\']).next().unwrap_or("");
    let mut n: String = last.chars().filter(|c| !c.is_control()).collect();
    while n.len() > 150 {
        n.remove(0);
    }
    let n = n.trim_start_matches(['.', ' ']).to_string();
    if n.is_empty() { "attachment".into() } else { n }
}

/// Something a stranger sent, for the log.
fn printable(s: &str) -> String {
    s.chars().filter(char::is_ascii_alphanumeric).take(16).collect()
}

fn starts_work(r: &Request) -> bool {
    use Request::*;
    matches!(r, New(_) | Send(_) | Queue(_) | Steer(_) | Delegate(_) | Switch { .. } | Retry { .. })
}

fn is_reading(r: &Request) -> bool {
    use Request::*;
    matches!(r, Hello | List { .. } | Show { .. } | Groups | Projects | Providers | Models | Accounts | Usage | RulesGet { .. } | Diff { .. })
}

fn thread_of(r: &Request) -> &str {
    use Request::*;
    match r {
        Show { id, .. } | Switch { id, .. } | Cancel { id, .. } | Retry { id } | Settle { id, .. } | Archive { id, .. }
        | Delete { id } | Group { id, .. } | Rename { id, .. } | Diff { id } | Apply { id, .. } | Discard { id }
        | Attachment { id, .. } => id,
        Send(m) | Queue(m) | Steer(m) => &m.id,
        Delegate(d) => &d.id,
        RulesSet { target, .. } | RulesGet { target, .. } => target,
        _ => "",
    }
}

fn op_name(r: &Request) -> &'static str {
    use Request::*;
    match r {
        Hello => "hello", List { .. } => "list", Show { .. } => "show", Watch { .. } => "watch", New(_) => "new", Send(_) => "send",
        Queue(_) => "queue", Steer(_) => "steer", Delegate(_) => "delegate", Switch { .. } => "switch", Cancel { .. } => "cancel",
        Retry { .. } => "retry", Settle { .. } => "settle", Archive { .. } => "archive", Delete { .. } => "delete",
        Group { .. } => "group", Rename { .. } => "rename", Diff { .. } => "diff", Apply { .. } => "apply", Discard { .. } => "discard",
        Groups => "groups", Projects => "projects", Providers => "providers", Models => "models", Accounts => "accounts",
        Usage => "usage", RulesGet { .. } => "rules_get", RulesSet { .. } => "rules_set", Attach(_) => "attach",
        Attachment { .. } => "attachment",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upload_names() {
        for (from, to) in [("a.png", "a.png"), ("../../.ssh/authorized_keys", "authorized_keys"), ("..", "attachment"), ("", "attachment"),
                           (".bashrc", "bashrc"), ("a\0b\n.txt", "ab.txt"), ("c:\\x\\y.txt", "y.txt"), ("/", "attachment")] {
            assert_eq!(safe_name(from), to, "{from:?}");
        }
        assert!(safe_name(&"é".repeat(400)).len() <= 150);
    }
}
