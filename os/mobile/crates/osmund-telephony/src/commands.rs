//! What the shell and the command line can ask for. Each takes a JSON object and gives one back.

use std::fs;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::bell;
use crate::code::find;
use crate::modem::{Call, CallState, IncomingText, Modem, Sent};
use crate::numbers::{countries, dialable, known_country, shown, textable, EMERGENCY};
use crate::store::{write_new, Outgoing, Places, Store, LABELS};
use crate::vcard::{self, Card, Number, Version};
use crate::watch::service;
use crate::{now, said, Problem, Result};

pub const HELP: &str = "Calls, texts and contacts for OSmund's phone.

  telephony status                       what the modem can do right now, in plain words
  telephony watch                        stay running: follow the modem, keep telephony.json true
  telephony dial <number>                telephony hangup [id]     telephony accept [id]
  telephony dtmf <keys>                  telephony mute on|off     telephony speaker on|off
  telephony call-volume <0-100>          how loud the other person is
  telephony record on|off                keep both sides of this call in Recordings/Calls
  telephony silence                      stop ringing, but leave the call
  telephony calls                        the call in progress and recent calls, grouped
  telephony calls-seen                   telephony calls-delete <number>
  telephony sms-list                     threads, newest first
  telephony sms-thread <number> [before] one thread's messages
  telephony sms-send <number> <text>     telephony sms-retry <id>  telephony sms-delete <id>
  telephony sms-read <number>            telephony thread-delete <number>
  telephony sms-receive <number> <text>  store a text as if it had just come
  telephony ask with {\"cmd\": \"code\", \"unlocked\": true}  the one-time code in the newest text, for
                                         five minutes. The keyboard offers it; it is kept nowhere
  telephony contacts                     telephony contact-delete <id>
  telephony contacts-files               telephony contacts-import <file.vcf>
  telephony contacts-export [file] [3.0|4.0]
  telephony copy [contacts] [calls] [texts]       for a backup: each as a line of JSON, all from one moment
  telephony put-back [contacts] [calls] [texts]   adds what isn't here yet from such lines on stdin
  telephony country [GB]                 where numbers without a country code belong
  telephony ask                          one request as JSON on stdin: {\"cmd\": \"sms-send\", ...}. The shell
                                         uses this, so numbers and text stay out of the process list";

/// The names of a command's arguments on the command line, or `None` for a command that isn't one.
/// `contact-save` and `contact-star` take JSON only.
pub fn arguments(cmd: &str) -> Option<&'static [&'static str]> {
    Some(match cmd {
        "status" | "code" | "silence" | "calls" | "calls-seen" | "sms-list" | "contacts"
        | "contacts-files" | "contact-save" | "contact-star" => &[],
        "dial" | "calls-delete" | "sms-read" | "thread-delete" => &["number"],
        "hangup" | "accept" | "sms-retry" | "sms-delete" | "contact-delete" => &["id"],
        "dtmf" => &["keys"],
        "mute" | "speaker" | "record" | "call-volume" => &["value"],
        "sms-thread" => &["number", "before"],
        "sms-send" | "sms-receive" => &["number", "text"],
        "contacts-import" => &["path"],
        "contacts-export" => &["path", "version"],
        "country" => &["country"],
        _ => return None,
    })
}

/// One field of a request.
struct Ask<'a>(&'a Value);

impl Ask<'_> {
    fn text(&self, name: &str) -> &str {
        self.0[name].as_str().unwrap_or("").trim()
    }
    fn number(&self, name: &str) -> Option<i64> {
        let v = &self.0[name];
        v.as_i64()
            .or_else(|| v.as_f64().map(|f| f as i64))
            .or_else(|| v.as_str()?.parse().ok())
    }
    fn on(&self, name: &str) -> bool {
        self.0[name] == true
    }
}

pub fn run(cmd: &str, request: &Value, modem: &impl Modem, places: &Places) -> Result<Value> {
    let q = Ask(request);
    let mut store = Store::open(places)?;
    let number = q.text("number");
    let done = match cmd {
        "status" => match modem.status() {
            Ok(s) => return Ok(service(Some(&s))),
            Err(Problem::NoModem(why)) => {
                let mut v = service(None);
                v["text"] = json!(format!("{why}. Calls and texts are not available"));
                return Ok(v);
            }
            Err(e) => return Err(e),
        },
        "calls" => return store.calls(),
        "sms-list" => return store.threads(),
        "code" => return code(&store, q.on("unlocked")),
        "sms-thread" => return store.thread(number, q.number("before")),
        "contacts" => return store.contacts(),
        "contacts-files" => return Ok(card_files(places)),
        "contacts-export" => return export(&store, &q),
        "silence" => {
            store.nudge("silence");
            return Ok(json!({}));
        }
        "dial" => dial(&store, modem, number)?,
        "hangup" => hang_up(&store, modem, q.text("id"))?,
        "accept" => accept(&store, modem, q.text("id"))?,
        "dtmf" => tones(modem, places, q.text("id"), q.text("keys"))?,
        "mute" | "speaker" | "record" => {
            let on = match q.text("value") {
                "on" => true,
                "off" => false,
                _ => return said("Say on or off"),
            };
            match cmd {
                "mute" => modem.mute(on)?,
                "speaker" => modem.speaker(on)?,
                _ => modem.record(on)?,
            }
            json!({})
        }
        "call-volume" => {
            let Ok(level) = q.text("value").parse::<u8>() else {
                return said("Say a volume from 0 to 100");
            };
            modem.volume(level)?;
            json!({})
        }
        "calls-seen" => json!({ "seen": store.calls_seen()? }),
        "calls-delete" => json!({ "deleted": store.delete_calls(number)? }),
        "sms-send" => send(&store, modem, &q)?,
        "sms-retry" => retry(&store, modem, &q)?,
        "sms-delete" => json!({ "deleted": store.delete_text(q.number("id").unwrap_or(0))? }),
        "sms-read" => json!({ "read": store.mark_read(number)? }),
        "thread-delete" => json!({ "deleted": store.delete_thread(number)? }),
        "sms-receive" => receive(&store, number, q.text("text"))?,
        "contact-save" => save(&store, &q)?,
        "contact-star" => {
            store.star(q.number("id").unwrap_or(0), q.on("on"))?;
            json!({})
        }
        "contact-delete" => {
            json!({ "deleted": store.delete_contact(q.number("id").unwrap_or(0))? })
        }
        "contacts-import" => import(&store, q.text("path"))?,
        "country" => country(&mut store, q.text("country"))?,
        _ => return said("That is not something telephony does"),
    };
    store.nudge("changed");
    Ok(done)
}

// ---- Calls

fn dial(store: &Store, modem: &impl Modem, number: &str) -> Result<Value> {
    let number = dialable(number, &store.country)?;
    let id = modem.dial(&number).map_err(|e| {
        if EMERGENCY.contains(&number.as_str()) {
            Problem::Said(format!(
                "The call to {number} did not go through. {e}. Use another phone now"
            ))
        } else {
            e
        }
    })?;
    let mut call = store.who(&number)?;
    call["id"] = json!(id);
    call["state"] = json!("dialling");
    Ok(json!({ "call": call }))
}

fn hang_up(store: &Store, modem: &impl Modem, id: &str) -> Result<Value> {
    store.nudge("silence");
    let status = modem.status()?;
    let mut calls: Vec<&Call> = status
        .live()
        .filter(|c| id.is_empty() || c.id == id)
        .collect();
    // End means the call in progress, not the one that rings behind it
    if id.is_empty() && calls.iter().any(|c| !c.state.rings_here()) {
        calls.retain(|c| !c.state.rings_here());
    }
    for c in &calls {
        if c.state.rings_here() {
            store.declined(&c.id)?;
        }
        let mut tries = 0;
        while let Err(e) = modem.hang_up(&c.id) {
            // A call that is still being set up can't be ended yet, and End must end it
            if matches!(e, Problem::Unsure(_)) || tries == 20 {
                return Err(e);
            }
            if !modem.status()?.live().any(|l| l.id == c.id) {
                break;
            }
            tries += 1;
            thread::sleep(Duration::from_millis(400));
        }
    }
    Ok(json!({ "ended": calls.len() }))
}

fn accept(store: &Store, modem: &impl Modem, id: &str) -> Result<Value> {
    let status = modem.status()?;
    let ringing = |c: &&Call| c.state.rings_here() && (id.is_empty() || c.id == id);
    let Some(call) = status.live().find(ringing) else {
        return said("That call has ended");
    };
    store.nudge("silence"); // the ringtone lets go of the speaker before the call takes it
    modem.accept(&call.id)?;
    Ok(json!({}))
}

fn tones(modem: &impl Modem, places: &Places, id: &str, keys: &str) -> Result<Value> {
    let fine = |b: u8| b.is_ascii_digit() || b == b'*' || b == b'#';
    if keys.is_empty() || keys.len() > 32 || !keys.bytes().all(fine) {
        return said("Only 0 to 9, * and # can be sent");
    }
    let status = modem.status()?;
    let active = status
        .live()
        .find(|c| c.state == CallState::Active && (id.is_empty() || c.id == id))
        .or_else(|| status.live().find(|c| c.state == CallState::Active));
    let Some(call) = active else {
        return said("Tones work once the call is answered");
    };
    bell::play_dtmf(&places.runtime, keys);
    modem.tones(&call.id, keys)?;
    Ok(json!({}))
}

// ---- Texts

/// Whether the process that was sending a text still runs.
pub fn alive(pid: u32) -> bool {
    fs::read_to_string(format!("/proc/{pid}/comm")).is_ok_and(|n| n.starts_with("osmund-telephon"))
}

fn token() -> Result<String> {
    let mut raw = [0; 16];
    fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut raw))
        .map_err(|_| Problem::Said("The message could not be prepared".into()))?;
    Ok(raw.iter().map(|b| format!("{b:02x}")).collect())
}

/// Finds out what became of a text whose answer never came.
pub fn ask_outcome(store: &Store, modem: &impl Modem, t: &Outgoing) -> Result<Sent> {
    let (state, error) = modem.outcome(&t.token)?;
    if state != Sent::Sending {
        store.put_outcome(t.id, state, &error)?;
    }
    Ok(state)
}

/// Gives a stored text to the modem and writes down what became of it.
pub fn deliver(store: &Store, modem: &impl Modem, id: i64) -> Result<()> {
    let Some(t) = store.outgoing(id)? else {
        return Ok(());
    };
    store.set_sender(id, std::process::id())?;
    match modem.send(&t.token, &t.number, &t.text) {
        Ok((state, error)) => store.put_outcome(id, state, &error),
        Err(Problem::Unsure(why)) => match ask_outcome(store, modem, &t) {
            Ok(Sent::Sending) | Err(_) => store.put_outcome(id, Sent::Unknown, &why),
            Ok(_) => Ok(()),
        },
        Err(e) => store.put_outcome(id, Sent::Failed, &e.to_string()),
    }
}

/// Delivers here when asked to wait. Otherwise a process of its own does, so the screen has its answer
/// at once: a text can take minutes.
fn start(store: &Store, modem: &impl Modem, id: i64, wait: bool) -> Result<Value> {
    store.nudge("changed");
    if wait {
        deliver(store, modem, id)?;
    } else {
        let started = std::env::current_exe().and_then(|me| {
            Command::new(me)
                .args(["deliver", &id.to_string()])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .process_group(0)
                .spawn()
        });
        match started {
            Ok(child) => store.set_sender(id, child.id())?,
            Err(_) => store.put_outcome(id, Sent::Failed, "The phone is too busy to send it")?,
        }
    }
    let t = store.outgoing(id)?;
    let (state, error) = t.map_or((String::new(), String::new()), |t| (t.state, t.error));
    Ok(json!({"id": id, "state": state, "error": error}))
}

fn send(store: &Store, modem: &impl Modem, q: &Ask<'_>) -> Result<Value> {
    let number = dialable(q.text("number"), &store.country)?;
    let text = q.text("text");
    if !textable(&number) {
        return said("Texts can't be sent to that number");
    }
    if text.is_empty() {
        return said("Write a message first");
    }
    if text.chars().count() > 1600 {
        return said("That message is too long. The most is 1600 characters");
    }
    let id = store.add_outgoing(&number, text, &token()?)?;
    let sent = start(store, modem, id, q.on("wait"))?;
    let mut message = store.who(&number)?;
    message["id"] = json!(id);
    message["state"] = sent["state"].clone();
    message["error"] = sent["error"].clone();
    Ok(json!({ "message": message }))
}

fn retry(store: &Store, modem: &impl Modem, q: &Ask<'_>) -> Result<Value> {
    let Some(t) = store.outgoing(q.number("id").unwrap_or(0))? else {
        return said("That message is gone");
    };
    let state = match t.state.as_str() {
        "sent" => Sent::Sent,
        "failed" => Sent::Failed,
        "sending" if alive(t.sender) => Sent::Sending,
        _ => ask_outcome(store, modem, &t)?,
    };
    if matches!(state, Sent::Sent | Sent::Sending) {
        return Ok(json!({ "state": state.word() })); // it went, or still may: never send it twice
    }
    // A token is good for one try, so another try needs another
    let Some(t) = store.outgoing(t.id)? else {
        return said("That message is gone");
    };
    if !store.renew(&t, &token()?)? {
        return Ok(json!({"state": "sending"})); // another tap got here first
    }
    start(store, modem, t.id, q.on("wait"))
}

/// How long a one-time code is offered, in seconds
const FRESH: i64 = 300;

/// The code in the newest text. Nothing on a locked phone, nothing old, and nothing that may be another number.
fn code(store: &Store, unlocked: bool) -> Result<Value> {
    if !unlocked {
        return Ok(json!({}));
    }
    let Some((text, at)) = store.newest_words()? else {
        return Ok(json!({}));
    };
    let age = now() - at;
    // The network's clock may be a little ahead of ours
    if !(-30..FRESH).contains(&age) {
        return Ok(json!({}));
    }
    Ok(find(&text).map_or_else(|| json!({}), |c| json!({ "code": c, "age_s": age.max(0) })))
}

fn receive(store: &Store, number: &str, text: &str) -> Result<Value> {
    if store.key(number).is_empty() || text.is_empty() {
        return said("A text needs a sender and some words");
    }
    store.keep_text(&IncomingText {
        id: String::new(),
        number: number.into(),
        text: text.into(),
        at: now(),
        data: String::new(),
    })?;
    Ok(json!({ "message": store.who(number)? }))
}

// ---- Contacts

fn save(store: &Store, q: &Ask<'_>) -> Result<Value> {
    let mut card = Card {
        name: q
            .text("name")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" "),
        email: q.text("email").into(),
        notes: q.text("notes").into(),
        favourite: q.on("favourite"),
        numbers: Vec::new(),
    };
    for n in q.0["numbers"].as_array().into_iter().flatten().map(Ask) {
        let number = n.text("number");
        if number.is_empty() {
            continue;
        }
        dialable(number, &store.country)?;
        let label = LABELS
            .iter()
            .find(|l| **l == n.text("label"))
            .unwrap_or(&"Other");
        card.numbers.push(Number {
            label: (*label).into(),
            number: number.into(),
        });
    }
    if card.name.is_empty() {
        let Some(n) = card.numbers.first() else {
            return said("Add a name or a number");
        };
        card.name = shown(&n.number, &store.country);
    }
    let id = store.whole(|| {
        let id = store.put_contact(&card, q.number("id").filter(|id| *id > 0))?;
        store.changed("contacts")?;
        Ok(id)
    })?;
    Ok(json!({ "id": id }))
}

fn in_home(places: &Places, path: &str) -> PathBuf {
    match path.strip_prefix("~/") {
        Some(rest) => places.home.join(rest),
        None => path.into(),
    }
}

fn import(store: &Store, path: &str) -> Result<Value> {
    let path = in_home(&store.places, path);
    if fs::metadata(&path).is_ok_and(|m| m.len() > 64 << 20) {
        return said("That file is too big to be a contacts file");
    }
    let Ok(raw) = fs::read(&path) else {
        return said("That file can't be read");
    };
    let text = match String::from_utf8(raw) {
        Ok(text) => text,
        // Older phones write one byte per letter, and those are the first 256 of Unicode
        Err(e) => e.as_bytes().iter().map(|b| char::from(*b)).collect(),
    };
    let cards = vcard::read(text.trim_start_matches('\u{feff}'));
    if cards.is_empty() {
        return said("There are no contacts in that file");
    }
    let (added, already) = store.import(&cards)?;
    Ok(json!({"added": added, "already": already}))
}

fn export(store: &Store, q: &Ask<'_>) -> Result<Value> {
    let version = match q.text("version") {
        "" | "3.0" => Version::V3,
        "4.0" => Version::V4,
        _ => return said("Contacts are saved as vCard 3.0 or 4.0"),
    };
    let people = store.people()?;
    if people.is_empty() {
        return said("There are no contacts to save");
    }
    let path = if q.text("path").is_empty() {
        let folder = store.places.home.join("Documents");
        let _ = fs::create_dir_all(&folder);
        let mut names = (1..1000).map(|i| match i {
            1 => folder.join("contacts.vcf"),
            i => folder.join(format!("contacts-{i}.vcf")),
        });
        match names.find(|p| !p.exists()) {
            Some(path) => path,
            None => return said("The file can't be saved there"),
        }
    } else {
        in_home(&store.places, q.text("path"))
    };
    write_new(
        &path,
        &vcard::write(people.iter().map(|p| &p.card), version),
    )?;
    Ok(json!({"path": path, "count": people.len()}))
}

/// Contact files in the places people put them, newest first.
fn card_files(places: &Places) -> Value {
    let mut found = Vec::new();
    for folder in ["Downloads", "Documents", "Desktop", ""] {
        for file in fs::read_dir(places.home.join(folder))
            .into_iter()
            .flatten()
            .flatten()
        {
            let path = file.path();
            let kind = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            if !kind.eq_ignore_ascii_case("vcf") && !kind.eq_ignore_ascii_case("vcard") {
                continue;
            }
            let Ok(about) = fs::metadata(&path) else {
                continue;
            };
            if !about.is_file() {
                continue;
            }
            let at = about
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok());
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            found.push((at, json!({"path": path, "name": name, "folder": if folder.is_empty() { "Home" } else { folder }})));
        }
    }
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    let files: Vec<Value> = found.into_iter().take(50).map(|f| f.1).collect();
    json!({ "files": files })
}

fn country(store: &mut Store, id: &str) -> Result<Value> {
    let id = id.to_uppercase();
    if !id.is_empty() {
        if !known_country(&id) {
            return said(format!("Pick one of {}", countries().join(", ")));
        }
        store.set_country(&id)?;
    }
    Ok(json!({"country": store.country, "countries": countries()}))
}
