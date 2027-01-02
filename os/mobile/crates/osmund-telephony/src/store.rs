//! Calls, texts and contacts in one SQLite file that only its owner can read.

use std::collections::HashMap;
use std::env;
use std::fs::{self, DirBuilder, OpenOptions, Permissions};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{params, Connection, OptionalExtension, Row};
use serde_json::{json, Value};

use crate::modem::{Call, CallState, IncomingText, Sent, Status};
use crate::numbers::{home_form, key, shown, textable};
use crate::vcard::{Card, Number};
use crate::{now, said, Result};

const PAGE: usize = 60;
pub const LABELS: [&str; 4] = ["Mobile", "Home", "Work", "Other"];
/// A call that came in, was not answered, and was not turned away.
const MISSED: &str = "incoming=1 AND answered IS NULL AND declined=0 AND ended IS NOT NULL";

const SCHEMA: &str = "
  BEGIN IMMEDIATE;
  CREATE TABLE IF NOT EXISTS meta (name TEXT PRIMARY KEY, value TEXT NOT NULL);
  CREATE TABLE IF NOT EXISTS contacts (id INTEGER PRIMARY KEY, name TEXT NOT NULL, email TEXT NOT NULL,
    favourite INTEGER NOT NULL, notes TEXT NOT NULL);
  CREATE TABLE IF NOT EXISTS numbers (id INTEGER PRIMARY KEY, contact INTEGER NOT NULL REFERENCES contacts(id) ON DELETE CASCADE,
    label TEXT NOT NULL, number TEXT NOT NULL, key TEXT NOT NULL);
  CREATE INDEX IF NOT EXISTS numbers_key ON numbers(key);
  CREATE INDEX IF NOT EXISTS numbers_contact ON numbers(contact);
  CREATE TABLE IF NOT EXISTS calls (id INTEGER PRIMARY KEY, modem_id TEXT NOT NULL, number TEXT NOT NULL, key TEXT NOT NULL,
    incoming INTEGER NOT NULL, state TEXT NOT NULL, started INTEGER NOT NULL, answered INTEGER, ended INTEGER,
    failed INTEGER NOT NULL DEFAULT 0, declined INTEGER NOT NULL DEFAULT 0, seen INTEGER NOT NULL DEFAULT 0);
  CREATE INDEX IF NOT EXISTS calls_modem ON calls(modem_id);
  CREATE INDEX IF NOT EXISTS calls_started ON calls(started);
  CREATE TABLE IF NOT EXISTS texts (id INTEGER PRIMARY KEY, modem_id TEXT UNIQUE, number TEXT NOT NULL, key TEXT NOT NULL,
    incoming INTEGER NOT NULL, text TEXT NOT NULL, data TEXT NOT NULL DEFAULT '', at INTEGER NOT NULL, state TEXT NOT NULL,
    error TEXT NOT NULL DEFAULT '', token TEXT NOT NULL DEFAULT '', sender INTEGER NOT NULL DEFAULT 0, read INTEGER NOT NULL);
  CREATE INDEX IF NOT EXISTS texts_key ON texts(key, id);
  CREATE INDEX IF NOT EXISTS texts_unread ON texts(read) WHERE read=0;
  PRAGMA user_version=1;
  COMMIT;";

/// Where things are kept.
#[derive(Clone)]
pub struct Places {
    pub home: PathBuf,
    data: PathBuf,
    /// For what is gone after a restart: the state file, the watcher's lock and its bell
    pub runtime: PathBuf,
}

impl Places {
    pub fn from_env() -> Self {
        let var = |name| {
            env::var_os(name)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let home = var("HOME").unwrap_or_else(|| "/".into());
        let data = var("OSMUND_TELEPHONY_STATE_DIR").unwrap_or_else(|| {
            var("XDG_DATA_HOME")
                .unwrap_or_else(|| home.join(".local/share"))
                .join("osmund")
        });
        let runtime = var("XDG_RUNTIME_DIR").unwrap_or_else(|| data.clone());
        Self {
            home,
            data,
            runtime,
        }
    }
    #[cfg(test)]
    pub fn in_folder(dir: &Path) -> Self {
        Self {
            home: dir.into(),
            data: dir.into(),
            runtime: dir.into(),
        }
    }
    pub fn state(&self) -> PathBuf {
        self.runtime.join("telephony.json")
    }
    pub fn wake(&self) -> PathBuf {
        self.runtime.join("telephony.wake")
    }
}

/// An outgoing text, as sending it needs it.
pub struct Outgoing {
    pub id: i64,
    pub number: String,
    pub text: String,
    pub state: String,
    pub error: String,
    pub token: String,
    pub sender: u32,
}

/// A contact with the keys its numbers are matched by.
pub struct Person {
    pub id: i64,
    pub card: Card,
    pub keys: Vec<String>,
}

pub struct Store {
    pub db: Connection,
    pub places: Places,
    pub country: String,
}

type Names = HashMap<String, (i64, String)>;

impl Store {
    pub fn open(places: &Places) -> Result<Self> {
        let path = places.data.join("comms.db");
        let made = DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&places.data)
            // SQLite gives its own files beside this one the same permissions
            .and_then(|()| {
                OpenOptions::new()
                    .append(true)
                    .create(true)
                    .mode(0o600)
                    .open(&path)
            })
            .and_then(|_| fs::set_permissions(&path, Permissions::from_mode(0o600)));
        if made.is_err() {
            return said("The phone's storage can't be used. It may be full");
        }
        let db = Connection::open(&path)?;
        db.busy_timeout(Duration::from_secs(15))?;
        // FULL: a text is on the disk before the modem is told to forget it
        db.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON;",
        )?;
        if db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? < 1 {
            db.execute_batch(SCHEMA)?;
        }
        let mut store = Self {
            db,
            places: places.clone(),
            country: String::new(),
        };
        store.country = store.meta("country")?.unwrap_or_else(|| "GB".into());
        Ok(store)
    }

    fn meta(&self, name: &str) -> Result<Option<String>> {
        Ok(self
            .db
            .query_row("SELECT value FROM meta WHERE name=?", [name], |r| r.get(0))
            .optional()?)
    }

    /// Counts a change to calls, texts or contacts, so the screens reload only what changed.
    pub fn changed(&self, what: &str) -> Result<()> {
        self.db.execute(
            "INSERT INTO meta VALUES (?, '1') ON CONFLICT(name) DO UPDATE SET value = value + 1",
            [format!("rev.{what}")],
        )?;
        Ok(())
    }

    /// Tells a running watcher to look at the store again. Nobody watching is fine.
    pub fn nudge(&self, word: &str) {
        if let Ok(s) = UnixDatagram::unbound() {
            let _ = s.set_nonblocking(true);
            let _ = s.send_to(word.as_bytes(), self.places.wake());
        }
    }

    /// Runs `work` whole or not at all.
    pub fn whole<T>(&self, work: impl FnOnce() -> Result<T>) -> Result<T> {
        self.db.execute_batch("BEGIN IMMEDIATE")?;
        let done = work();
        let end = if done.is_ok() { "COMMIT" } else { "ROLLBACK" };
        self.db.execute_batch(end)?;
        done
    }

    pub fn key(&self, number: &str) -> String {
        key(number, &self.country)
    }

    pub fn set_country(&mut self, id: &str) -> Result<()> {
        self.whole(|| {
            self.db.execute(
                "INSERT INTO meta VALUES ('country', ?) ON CONFLICT(name) DO UPDATE SET value=excluded.value",
                [id],
            )?;
            // The same number can now match other people
            for (table, what) in [("numbers", "contacts"), ("calls", "calls"), ("texts", "texts")] {
                let rows: Vec<(i64, String)> = self
                    .db
                    .prepare(&format!("SELECT id, number FROM {table}"))?
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<rusqlite::Result<_>>()?;
                let mut put = self.db.prepare(&format!("UPDATE {table} SET key=? WHERE id=?"))?;
                for (row, number) in rows {
                    put.execute(params![key(&number, id), row])?;
                }
                self.changed(what)?;
            }
            Ok(())
        })?;
        self.country = id.into();
        Ok(())
    }

    // ---- Who a number is

    fn names(&self) -> Result<Names> {
        let mut q = self.db.prepare(
            "SELECT n.key, c.id, c.name FROM numbers n JOIN contacts c ON c.id=n.contact ORDER BY c.id DESC",
        )?;
        let rows = q.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn named(&self, number: &str, found: Option<&(i64, String)>) -> Value {
        let key = self.key(number);
        if key.is_empty() {
            return json!({"key": "", "number": "", "name": "No caller ID", "contact": 0, "reply": false});
        }
        let number = shown(number, &self.country);
        let (id, name) = found.map_or((0, number.as_str()), |(id, name)| (*id, name.as_str()));
        json!({"key": key, "number": number, "name": name, "contact": id, "reply": textable(&key)})
    }

    fn who_in(&self, number: &str, names: &Names) -> Value {
        self.named(number, names.get(&self.key(number)))
    }

    pub fn who(&self, number: &str) -> Result<Value> {
        let found = self
            .db
            .query_row(
                "SELECT c.id, c.name FROM numbers n JOIN contacts c ON c.id=n.contact WHERE n.key=? ORDER BY c.id LIMIT 1",
                [self.key(number)],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(self.named(number, found.as_ref()))
    }

    // ---- Calls

    /// Writes down what the modem says about calls. Returns the calls that are over.
    pub fn note_calls(&self, status: &Status) -> Result<Vec<String>> {
        self.whole(|| {
            let (mut over, mut changed) = (Vec::new(), 0);
            for c in &status.calls {
                changed += self.note_call(c)?;
                if c.state == CallState::Ended {
                    over.push(c.id.clone());
                }
            }
            changed += self.lost_calls(status)?;
            if changed > 0 {
                self.changed("calls")?;
            }
            Ok(over)
        })
    }

    fn note_call(&self, c: &Call) -> Result<usize> {
        let open: Option<i64> = self
            .db
            .query_row(
                "SELECT id FROM calls WHERE modem_id=? ORDER BY id DESC LIMIT 1",
                [&c.id],
                |r| r.get(0),
            )
            .optional()?;
        let mut changed = 0;
        let id = if let Some(id) = open {
            id
        } else {
            changed += self.db.execute(
                "INSERT INTO calls(modem_id,number,key,incoming,state,started) VALUES (?,?,?,?,?,?)",
                params![c.id, c.number, self.key(&c.number), c.incoming, c.state.word(), c.since],
            )?;
            self.db.last_insert_rowid()
        };
        if matches!(c.state, CallState::Active | CallState::Held) {
            changed += self.db.execute(
                "UPDATE calls SET answered=? WHERE id=? AND answered IS NULL",
                params![c.since, id],
            )?;
        }
        if c.state == CallState::Ended {
            changed += self.db.execute(
                "UPDATE calls SET state='ended', ended=?, failed=? WHERE id=? AND ended IS NULL",
                params![c.since, c.failed, id],
            )?;
        } else {
            changed += self.db.execute(
                "UPDATE calls SET state=?1 WHERE id=?2 AND state<>?1 AND ended IS NULL",
                params![c.state.word(), id],
            )?;
        }
        Ok(changed)
    }

    /// The modem service restarted, or the phone did: a call it no longer lists is over.
    fn lost_calls(&self, status: &Status) -> Result<usize> {
        let open: Vec<(i64, String)> = self
            .db
            .prepare("SELECT id, modem_id FROM calls WHERE ended IS NULL")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut changed = 0;
        for (id, modem_id) in open {
            if !status.calls.iter().any(|c| c.id == modem_id) {
                changed += self.db.execute(
                    "UPDATE calls SET state='ended', ended=? WHERE id=?",
                    params![now(), id],
                )?;
            }
        }
        Ok(changed)
    }

    pub fn answered(&self, modem_id: &str) -> Result<Option<i64>> {
        Ok(self
            .db
            .query_row(
                "SELECT answered FROM calls WHERE modem_id=? ORDER BY id DESC LIMIT 1",
                [modem_id],
                |r| r.get(0),
            )
            .optional()?
            .flatten())
    }

    pub fn declined(&self, modem_id: &str) -> Result<()> {
        self.db.execute(
            "UPDATE calls SET declined=1, seen=1 WHERE modem_id=? AND ended IS NULL",
            [modem_id],
        )?;
        Ok(())
    }

    pub fn last_ended(&self) -> Result<Value> {
        let row: Option<(String, String, bool, bool, bool, i64)> = self
            .db
            .query_row(
                "SELECT modem_id, number, answered IS NOT NULL, incoming, failed, ended FROM calls
                 WHERE ended IS NOT NULL ORDER BY id DESC LIMIT 1",
                [],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                    ))
                },
            )
            .optional()?;
        let Some((id, number, answered, incoming, failed, at)) = row else {
            return Ok(Value::Null);
        };
        Ok(
            json!({"id": id, "name": self.who(&number)?["name"], "answered": answered, "incoming": incoming, "failed": failed, "at": at}),
        )
    }

    /// Recent calls, newest first, with calls in a row to or from one person as one.
    pub fn calls(&self) -> Result<Value> {
        let names = self.names()?;
        let mut q = self.db.prepare(
            "SELECT id, number, incoming, state, started, answered, ended, declined FROM calls ORDER BY id DESC LIMIT 400",
        )?;
        let rows = q
            .query_map([], |r| self.call_row(r, &names))?
            .collect::<rusqlite::Result<Vec<Value>>>()?;
        let mut groups: Vec<Value> = Vec::new();
        for r in rows.iter().filter(|r| !r["ended"].is_null()) {
            let missed = |v: &Value| v["kind"] == "missed";
            match groups.last_mut() {
                Some(g) if g["key"] == r["key"] && r["key"] != "" && missed(g) == missed(r) => {
                    g["count"] = json!(g["count"].as_i64().unwrap_or(1) + 1);
                }
                _ => {
                    let mut g = r.clone();
                    g["count"] = json!(1);
                    groups.push(g);
                }
            }
        }
        groups.truncate(200);
        let active = rows.iter().find(|r| r["ended"].is_null()).cloned();
        Ok(json!({"active": active, "groups": groups, "history": &rows[..rows.len().min(200)]}))
    }

    fn call_row(&self, r: &Row<'_>, names: &Names) -> rusqlite::Result<Value> {
        let (incoming, declined): (bool, bool) = (r.get(2)?, r.get(7)?);
        let (answered, ended): (Option<i64>, Option<i64>) = (r.get(5)?, r.get(6)?);
        let kind = match (incoming, answered.is_some(), declined, ended.is_some()) {
            (false, ..) => "outgoing",
            (true, true, ..) | (true, _, _, false) => "incoming",
            (true, false, true, _) => "declined",
            (true, false, false, true) => "missed",
        };
        let mut v = self.who_in(&r.get::<_, String>(1)?, names);
        v["id"] = json!(r.get::<_, i64>(0)?);
        v["kind"] = json!(kind);
        v["state"] = json!(r.get::<_, String>(3)?);
        v["started"] = json!(r.get::<_, i64>(4)?);
        v["ended"] = json!(ended);
        v["answered"] = json!(answered.is_some());
        v["seconds"] = json!(answered.zip(ended).map_or(0, |(a, e)| (e - a).max(0)));
        Ok(v)
    }

    pub fn calls_seen(&self) -> Result<usize> {
        let sql = format!("UPDATE calls SET seen=1 WHERE seen=0 AND {MISSED}");
        Ok(self.db.execute(&sql, [])?)
    }

    pub fn delete_calls(&self, number: &str) -> Result<usize> {
        let n = self.db.execute(
            "DELETE FROM calls WHERE key=? AND ended IS NOT NULL",
            [self.key(number)],
        )?;
        self.changed("calls")?;
        Ok(n)
    }

    /// What the state file says about the store.
    pub fn counts(&self) -> Result<(i64, i64, Value)> {
        let count = |sql: &str| self.db.query_row(sql, [], |r| r.get::<_, i64>(0));
        let mut rev = json!({});
        for what in ["calls", "texts", "contacts"] {
            let n = self.meta(&format!("rev.{what}"))?;
            rev[what] = json!(n.and_then(|n| n.parse::<i64>().ok()).unwrap_or(0));
        }
        Ok((
            count("SELECT COUNT(*) FROM texts WHERE read=0")?,
            count(&format!(
                "SELECT COUNT(*) FROM calls WHERE seen=0 AND {MISSED}"
            ))?,
            rev,
        ))
    }

    // ---- Texts

    /// Stores a text that came in, once. True when it is new.
    pub fn keep_text(&self, t: &IncomingText) -> Result<bool> {
        self.whole(|| {
            let id = Some(&t.id).filter(|id| !id.is_empty());
            let new = self.db.execute(
                "INSERT OR IGNORE INTO texts(modem_id,number,key,incoming,text,data,at,state,read) VALUES (?,?,?,1,?,?,?,'received',0)",
                params![id, t.number, self.key(&t.number), t.text, t.data, t.at],
            )? == 1;
            if new {
                self.changed("texts")?;
            }
            Ok(new)
        })
    }

    /// What the newest text that came in says, and when it came.
    pub fn newest_words(&self) -> Result<Option<(String, i64)>> {
        Ok(self
            .db
            .query_row(
                "SELECT text, at FROM texts WHERE incoming=1 ORDER BY id DESC LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    /// The newest text that came in: its row and who sent it.
    pub fn newest_text(&self) -> Result<Option<(i64, String)>> {
        let row: Option<(i64, String)> = self
            .db
            .query_row(
                "SELECT id, number FROM texts WHERE incoming=1 ORDER BY id DESC LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        row.map(|(id, number)| {
            let name = self.who(&number)?["name"]
                .as_str()
                .unwrap_or("")
                .to_string();
            Ok((id, name))
        })
        .transpose()
    }

    pub fn threads(&self) -> Result<Value> {
        let names = self.names()?;
        // A thread is as new as its newest text here: the phone's clock and the network's can differ
        let mut q = self.db.prepare(
            "SELECT t.id, t.incoming, t.text, t.at, t.state, t.error, t.data<>'', t.number, g.n, g.unread
             FROM texts t JOIN (SELECT MAX(id) AS last, COUNT(*) AS n, SUM(read=0) AS unread FROM texts GROUP BY key) g
             ON g.last=t.id ORDER BY t.id DESC LIMIT 500",
        )?;
        let mut threads = q
            .query_map([], |r| {
                let mut v = self.who_in(&r.get::<_, String>(7)?, &names);
                v["last"] = text_row(r)?;
                v["count"] = json!(r.get::<_, i64>(8)?);
                v["unread"] = json!(r.get::<_, i64>(9)?);
                Ok(v)
            })?
            .collect::<rusqlite::Result<Vec<Value>>>()?;
        for t in threads.iter_mut().take(12) {
            // The newest threads come with their messages, so they open at once
            let (messages, more) = self.page(t["key"].as_str().unwrap_or(""), None, 25)?;
            t["messages"] = messages;
            t["more"] = json!(more);
        }
        Ok(json!({ "threads": threads }))
    }

    fn page(&self, key: &str, before: Option<i64>, size: usize) -> Result<(Value, bool)> {
        let mut q = self.db.prepare(
            "SELECT id, incoming, text, at, state, error, data<>'' FROM texts WHERE key=? AND id<? ORDER BY id DESC LIMIT ?",
        )?;
        let before = before.unwrap_or(i64::MAX);
        let mut rows = q
            .query_map(params![key, before, size as i64 + 1], text_row)?
            .collect::<rusqlite::Result<Vec<Value>>>()?;
        let more = rows.len() > size;
        rows.truncate(size);
        rows.reverse();
        Ok((json!(rows), more))
    }

    pub fn thread(&self, number: &str, before: Option<i64>) -> Result<Value> {
        let key = self.key(number);
        // A sender with a name keeps its capitals
        let as_sent: Option<String> = self
            .db
            .query_row(
                "SELECT number FROM texts WHERE key=? ORDER BY id DESC LIMIT 1",
                [&key],
                |r| r.get(0),
            )
            .optional()?;
        let mut v = self.who(as_sent.as_deref().unwrap_or(number))?;
        let (messages, more) = self.page(&key, before, PAGE)?;
        v["messages"] = messages;
        v["more"] = json!(more);
        Ok(v)
    }

    pub fn add_outgoing(&self, number: &str, text: &str, token: &str) -> Result<i64> {
        self.whole(|| {
            self.db.execute(
                "INSERT INTO texts(number,key,incoming,text,at,state,token,sender,read) VALUES (?,?,0,?,?,'sending',?,?,1)",
                params![number, self.key(number), text, now(), token, std::process::id()],
            )?;
            let id = self.db.last_insert_rowid();
            self.changed("texts")?;
            Ok(id)
        })
    }

    pub fn outgoing(&self, id: i64) -> Result<Option<Outgoing>> {
        let sql = "SELECT id, number, text, state, error, token, sender FROM texts WHERE id=? AND incoming=0";
        Ok(self.db.query_row(sql, [id], outgoing_row).optional()?)
    }

    pub fn still_sending(&self) -> Result<Vec<Outgoing>> {
        let sql =
            "SELECT id, number, text, state, error, token, sender FROM texts WHERE state='sending'";
        let mut q = self.db.prepare(sql)?;
        let rows = q.query_map([], outgoing_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn set_sender(&self, id: i64, pid: u32) -> Result<()> {
        self.db
            .execute("UPDATE texts SET sender=? WHERE id=?", params![pid, id])?;
        Ok(())
    }

    /// Ready to send again under a new token. False when something else got there first.
    pub fn renew(&self, t: &Outgoing, token: &str) -> Result<bool> {
        let took = self.db.execute(
            "UPDATE texts SET state='sending', error='', token=?, sender=? WHERE id=? AND token=? AND state=?",
            params![token, std::process::id(), t.id, t.token, t.state],
        )?;
        self.changed("texts")?;
        Ok(took == 1)
    }

    pub fn put_outcome(&self, id: i64, state: Sent, error: &str) -> Result<()> {
        self.db.execute(
            "UPDATE texts SET state=?, error=? WHERE id=?",
            params![state.word(), error, id],
        )?;
        self.changed("texts")?;
        self.nudge("changed");
        Ok(())
    }

    pub fn delete_text(&self, id: i64) -> Result<usize> {
        let n = self.db.execute("DELETE FROM texts WHERE id=?", [id])?;
        self.changed("texts")?;
        Ok(n)
    }

    pub fn delete_thread(&self, number: &str) -> Result<usize> {
        let n = self
            .db
            .execute("DELETE FROM texts WHERE key=?", [self.key(number)])?;
        self.changed("texts")?;
        Ok(n)
    }

    pub fn mark_read(&self, number: &str) -> Result<bool> {
        let n = self.db.execute(
            "UPDATE texts SET read=1 WHERE key=? AND read=0",
            [self.key(number)],
        )?;
        if n > 0 {
            self.changed("texts")?;
        }
        Ok(n > 0)
    }

    // ---- Contacts

    /// Everyone, from A to Z, then those whose name starts with something else.
    pub fn people(&self) -> Result<Vec<Person>> {
        let mut numbers: HashMap<i64, Vec<(Number, String)>> = HashMap::new();
        let mut q = self
            .db
            .prepare("SELECT contact, label, number, key FROM numbers ORDER BY id")?;
        let rows = q.query_map([], |r| {
            let number = Number {
                label: r.get(1)?,
                number: r.get(2)?,
            };
            Ok((r.get(0)?, (number, r.get(3)?)))
        })?;
        for row in rows {
            let (contact, number) = row?;
            numbers.entry(contact).or_default().push(number);
        }
        let mut q = self
            .db
            .prepare("SELECT id, name, email, favourite, notes FROM contacts")?;
        let mut people = q
            .query_map([], |r| {
                let id = r.get(0)?;
                let (numbers, keys) = numbers.remove(&id).unwrap_or_default().into_iter().unzip();
                let card = Card {
                    name: r.get(1)?,
                    email: r.get(2)?,
                    favourite: r.get(3)?,
                    notes: r.get(4)?,
                    numbers,
                };
                Ok(Person { id, card, keys })
            })?
            .collect::<rusqlite::Result<Vec<Person>>>()?;
        people.sort_by_cached_key(|p| {
            let name = simple(&p.card.name);
            (letter(&name) == '#', name)
        });
        Ok(people)
    }

    pub fn contacts(&self) -> Result<Value> {
        let row = |p: &Person| {
            let name = simple(&p.card.name);
            // What a search looks in: the name, the email, and each number both ways round
            let mut find = format!(" {name} {}", p.card.email.to_lowercase());
            let mut numbers = Vec::new();
            for (n, key) in p.card.numbers.iter().zip(&p.keys) {
                find = format!("{find} {} {key}", home_form(&n.number, &self.country));
                numbers.push(json!({"label": n.label, "number": n.number, "show": shown(&n.number, &self.country), "key": key}));
            }
            json!({"id": p.id, "name": p.card.name, "email": p.card.email, "favourite": p.card.favourite, "notes": p.card.notes,
                   "numbers": numbers, "letter": letter(&name).to_string(), "find": find, "pad": on_keypad(&name)})
        };
        let people: Vec<Value> = self.people()?.iter().map(row).collect();
        Ok(json!({"contacts": people, "country": self.country}))
    }

    /// Adds a contact, or replaces the one called `id`. The caller wraps this in [`Self::whole`].
    pub fn put_contact(&self, card: &Card, id: Option<i64>) -> Result<i64> {
        let fields = params![card.name, card.email, card.favourite, card.notes, id];
        let id = if let Some(id) = id {
            let sql = "UPDATE contacts SET name=?, email=?, favourite=?, notes=? WHERE id=?";
            if self.db.execute(sql, fields)? == 0 {
                return said("That contact is gone");
            }
            self.db
                .execute("DELETE FROM numbers WHERE contact=?", [id])?;
            id
        } else {
            let sql = "INSERT INTO contacts(name,email,favourite,notes,id) VALUES (?,?,?,?,?)";
            self.db.execute(sql, fields)?;
            self.db.last_insert_rowid()
        };
        for n in &card.numbers {
            self.db.execute(
                "INSERT INTO numbers(contact,label,number,key) VALUES (?,?,?,?)",
                params![id, n.label, n.number, self.key(&n.number)],
            )?;
        }
        Ok(id)
    }

    /// Adds people from a file. Someone already here gains what they lacked and loses nothing.
    /// Returns how many were added and how many were here.
    pub fn import(&self, cards: &[Card]) -> Result<(usize, usize)> {
        self.whole(|| {
            let mut here: HashMap<String, Vec<Person>> = HashMap::new();
            for p in self.people()? {
                here.entry(simple(&p.card.name)).or_default().push(p);
            }
            let (mut added, mut known) = (0, 0);
            for card in cards {
                let keys: Vec<String> = card.numbers.iter().map(|n| self.key(&n.number)).collect();
                let namesakes = here.entry(simple(&card.name)).or_default();
                let same = namesakes.iter_mut().find(|p| {
                    p.keys.iter().any(|k| keys.contains(k))
                        || ((p.keys.is_empty() || keys.is_empty())
                            && p.card.email.eq_ignore_ascii_case(&card.email))
                });
                let Some(p) = same else {
                    let id = self.put_contact(card, None)?;
                    namesakes.push(Person {
                        id,
                        card: card.clone(),
                        keys,
                    });
                    added += 1;
                    continue;
                };
                for (n, key) in card.numbers.iter().zip(keys) {
                    if !p.keys.contains(&key) {
                        p.card.numbers.push(n.clone());
                        p.keys.push(key);
                    }
                }
                for (mine, theirs) in [
                    (&mut p.card.email, &card.email),
                    (&mut p.card.notes, &card.notes),
                ] {
                    if mine.is_empty() {
                        mine.clone_from(theirs);
                    }
                }
                p.card.favourite |= card.favourite;
                self.put_contact(&p.card, Some(p.id))?;
                known += 1;
            }
            self.changed("contacts")?;
            Ok((added, known))
        })
    }

    pub fn star(&self, id: i64, on: bool) -> Result<()> {
        self.db.execute(
            "UPDATE contacts SET favourite=? WHERE id=?",
            params![on, id],
        )?;
        self.changed("contacts")
    }

    pub fn delete_contact(&self, id: i64) -> Result<usize> {
        let n = self.db.execute("DELETE FROM contacts WHERE id=?", [id])?;
        self.changed("contacts")?;
        Ok(n)
    }
}

fn text_row(r: &Row<'_>) -> rusqlite::Result<Value> {
    Ok(
        json!({"id": r.get::<_, i64>(0)?, "out": !r.get::<_, bool>(1)?, "text": r.get::<_, String>(2)?, "at": r.get::<_, i64>(3)?,
              "state": r.get::<_, String>(4)?, "error": r.get::<_, String>(5)?, "picture": r.get::<_, bool>(6)?}),
    )
}

fn outgoing_row(r: &Row<'_>) -> rusqlite::Result<Outgoing> {
    Ok(Outgoing {
        id: r.get(0)?,
        number: r.get(1)?,
        text: r.get(2)?,
        state: r.get(3)?,
        error: r.get(4)?,
        token: r.get(5)?,
        sender: r.get(6)?,
    })
}

/// Lower case without accents, to search and sort by: Zoë is found by "zoe".
fn simple(name: &str) -> String {
    const ACCENTS: [(&str, &str); 24] = [
        ("àáâãäåāăą", "a"),
        ("çćĉċč", "c"),
        ("ďđð", "d"),
        ("èéêëēĕėęě", "e"),
        ("ĝğġģ", "g"),
        ("ĥħ", "h"),
        ("ìíîïĩīĭįı", "i"),
        ("ĵ", "j"),
        ("ķ", "k"),
        ("ĺļľŀł", "l"),
        ("ñńņňŋ", "n"),
        ("òóôõöøōŏőơ", "o"),
        ("ŕŗř", "r"),
        ("śŝşšș", "s"),
        ("ţťŧț", "t"),
        ("ùúûüũūŭůűųư", "u"),
        ("ŵ", "w"),
        ("ýÿŷ", "y"),
        ("źżž", "z"),
        ("æ", "ae"),
        ("œ", "oe"),
        ("ß", "ss"),
        ("þ", "th"),
        ("\u{300}\u{301}\u{302}\u{303}\u{304}\u{306}\u{307}\u{308}\u{30a}\u{30b}\u{30c}\u{327}\u{328}", ""),
    ];
    let mut out = String::with_capacity(name.len());
    for c in name.chars().flat_map(char::to_lowercase) {
        match ACCENTS
            .iter()
            .find(|(from, _)| !c.is_ascii() && from.contains(c))
        {
            Some((_, to)) => out.push_str(to),
            None => out.push(c),
        }
    }
    out
}

fn letter(simple_name: &str) -> char {
    match simple_name.chars().next() {
        Some(c) if c.is_ascii_lowercase() => c.to_ascii_uppercase(),
        _ => '#',
    }
}

/// The keys that spell a name, a space before each word: " 66 32724" is Mo Farah.
fn on_keypad(simple_name: &str) -> String {
    let mut out = String::new();
    for word in simple_name.split_whitespace() {
        out.push(' ');
        out.extend(word.chars().filter_map(|c| match c {
            'a'..='c' => Some('2'),
            'd'..='f' => Some('3'),
            'g'..='i' => Some('4'),
            'j'..='l' => Some('5'),
            'm'..='o' => Some('6'),
            'p'..='s' => Some('7'),
            't'..='v' => Some('8'),
            'w'..='z' => Some('9'),
            '0'..='9' => Some(c),
            _ => None,
        }));
    }
    out
}

/// Writes a new file that only its owner can read. It never replaces one.
pub fn write_new(path: &Path, text: &str) -> Result<()> {
    use std::io::Write;
    let made = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .and_then(|mut f| f.write_all(text.as_bytes()));
    match made {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            said("There is already a file with that name")
        }
        Err(_) => said("The file can't be saved there"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_found_without_accents_and_by_their_keys() {
        assert_eq!(simple("Zoë Łukasz Ångström"), "zoe lukasz angstrom");
        assert_eq!(simple("Straße"), "strasse");
        assert_eq!(letter(&simple("Édith")), 'E');
        assert_eq!(letter("3 mobile"), '#');
        assert_eq!(on_keypad("mo farah"), " 66 32724");
    }
}
