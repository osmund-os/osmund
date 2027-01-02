//! Contacts, calls and texts as lines of JSON, for a backup. The store knows its own form, so nobody else has to.
//!
//! Everything comes from one moment: a read transaction sees the store as it was when it began, whatever is written
//! to it meanwhile. Putting back only adds. What is there already stays as it is, and no text is ever sent again.

use std::collections::HashSet;
use std::io::{BufRead, Write};

use rusqlite::params;
use serde_json::{json, Value};

use crate::store::{Store, LABELS};
use crate::vcard::{Card, Number};
use crate::{said, Problem, Result};

pub const KINDS: [&str; 3] = ["contacts", "calls", "texts"];
/// The longest line that is read: a text with its data
const LONGEST: u64 = 1 << 20;

fn full<T>(_: std::io::Error) -> Result<T> {
    said("The copy could not be written")
}

/// Each kind that is asked for, a line for each: {"kind": "texts", ...}.
pub fn give(store: &Store, kinds: &[String], out: &mut impl Write) -> Result<()> {
    store.db.execute_batch("BEGIN")?;
    let done = give_now(store, kinds, out);
    store.db.execute_batch("COMMIT")?;
    done
}

fn give_now(store: &Store, kinds: &[String], out: &mut impl Write) -> Result<()> {
    let wanted = |k: &str| kinds.iter().any(|x| x == k);
    let mut line = |v: Value| writeln!(out, "{v}").or_else(full);
    if wanted("contacts") {
        for p in store.people()? {
            let numbers: Vec<Value> = p
                .card
                .numbers
                .iter()
                .map(|n| json!({"label": n.label, "number": n.number}))
                .collect();
            line(
                json!({"kind": "contacts", "name": p.card.name, "email": p.card.email, "notes": p.card.notes, "favourite": p.card.favourite, "numbers": numbers}),
            )?;
        }
    }
    if wanted("calls") {
        let mut q = store.db.prepare(
            "SELECT number, incoming, started, answered, ended, failed, declined, seen FROM calls WHERE ended IS NOT NULL ORDER BY id",
        )?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            line(
                json!({"kind": "calls", "number": r.get::<_, String>(0)?, "incoming": r.get::<_, bool>(1)?, "started": r.get::<_, i64>(2)?,
                "answered": r.get::<_, Option<i64>>(3)?, "ended": r.get::<_, Option<i64>>(4)?, "failed": r.get::<_, bool>(5)?, "declined": r.get::<_, bool>(6)?, "seen": r.get::<_, bool>(7)?}),
            )?;
        }
    }
    if wanted("texts") {
        let mut q = store.db.prepare(
            "SELECT number, incoming, text, data, at, state, error, read FROM texts ORDER BY id",
        )?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            line(
                json!({"kind": "texts", "number": r.get::<_, String>(0)?, "incoming": r.get::<_, bool>(1)?, "text": r.get::<_, String>(2)?, "data": r.get::<_, String>(3)?,
                "at": r.get::<_, i64>(4)?, "state": r.get::<_, String>(5)?, "error": r.get::<_, String>(6)?, "read": r.get::<_, bool>(7)?}),
            )?;
        }
    }
    Ok(())
}

fn words(v: &Value, name: &str, most: usize) -> String {
    v[name].as_str().unwrap_or("").chars().take(most).collect()
}

/// A moment that can be one: from 1970 to 2200.
fn moment(v: &Value) -> Option<i64> {
    v.as_i64().filter(|t| (0..7_258_118_400_000).contains(t))
}

/// The lists go by row number, newest last. Old ones that come in later must still stand where they belong, so all of
/// them get a new number, higher than any there was: nobody can take one for another.
fn in_order(store: &Store, table: &str, when: &str) -> Result<()> {
    store.db.execute_batch(&format!(
        "CREATE TEMP TABLE ranks AS SELECT id, (SELECT MAX(id) FROM {table}) + ROW_NUMBER() OVER (ORDER BY {when}, id) AS n FROM {table};
         CREATE UNIQUE INDEX temp.ranks_id ON ranks(id);
         UPDATE {table} SET id = -id;
         UPDATE {table} SET id = (SELECT n FROM temp.ranks WHERE ranks.id = -{table}.id);
         DROP TABLE temp.ranks;"
    ))?;
    Ok(())
}

/// Adds what isn't here yet, all of it or nothing. Says how many of each were added.
pub fn take(store: &Store, kinds: &[String], from: &mut impl BufRead) -> Result<Value> {
    let (mut cards, mut calls, mut texts) = (Vec::new(), Vec::new(), Vec::new());
    loop {
        let mut line = Vec::new();
        let n = std::io::Read::take(&mut *from, LONGEST)
            .read_until(b'\n', &mut line)
            .map_err(|_| Problem::Said("The copy could not be read".into()))?;
        if n == 0 {
            break;
        }
        let Ok(v) = serde_json::from_slice::<Value>(&line) else {
            return said("The copy is damaged. Nothing was put back");
        };
        let kind = v["kind"].as_str().unwrap_or("");
        if !kinds.iter().any(|k| k == kind) {
            continue;
        }
        match kind {
            "contacts" => cards.push(Card {
                name: words(&v, "name", 200),
                email: words(&v, "email", 200),
                notes: words(&v, "notes", 10_000),
                favourite: v["favourite"] == true,
                numbers: v["numbers"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take(50)
                    .map(|n| {
                        let label = words(n, "label", 20);
                        Number {
                            label: if LABELS.contains(&label.as_str()) {
                                label
                            } else {
                                "Other".into()
                            },
                            number: words(n, "number", 60),
                        }
                    })
                    .collect(),
            }),
            "calls" => calls.push(v),
            "texts" => texts.push(v),
            _ => {}
        }
    }
    let (mut rung, mut written) = (0, 0);
    store.whole(|| {
        // Both are known by their number while they are under way
        let busy: bool = store.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM calls WHERE ended IS NULL) OR EXISTS(SELECT 1 FROM texts WHERE state='sending')",
            [],
            |r| r.get(0),
        )?;
        if busy && !(calls.is_empty() && texts.is_empty()) {
            return said("A call or a text is under way. Try again after it");
        }
        let mut here: HashSet<(String, i64, bool)> = store
            .db
            .prepare("SELECT key, started, incoming FROM calls")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for v in &calls {
            let (number, incoming) = (words(v, "number", 60), v["incoming"] == true);
            let Some(started) = moment(&v["started"]) else {
                continue;
            };
            if here.insert((store.key(&number), started, incoming)) {
                store.db.execute(
                    "INSERT INTO calls(modem_id,number,key,incoming,state,started,answered,ended,failed,declined,seen) VALUES ('',?,?,?,'ended',?,?,?,?,?,1)",
                    params![number, store.key(&number), incoming, started, moment(&v["answered"]), moment(&v["ended"]).unwrap_or(started), v["failed"] == true, v["declined"] == true],
                )?;
                rung += 1;
            }
        }
        let mut here: HashSet<(String, i64, bool, String)> = store
            .db
            .prepare("SELECT key, at, incoming, text FROM texts")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for v in &texts {
            let (number, incoming, text) = (
                words(v, "number", 60),
                v["incoming"] == true,
                words(v, "text", 100_000),
            );
            let Some(at) = moment(&v["at"]) else { continue };
            if !here.insert((store.key(&number), at, incoming, text.clone())) {
                continue;
            }
            // One that was on its way when the copy was made is not sent now: nobody is waiting for it any more
            let state = words(v, "state", 20);
            let (state, error) = match state.as_str() {
                "sent" | "failed" | "unknown" | "received" => (state, words(v, "error", 300)),
                _ if incoming => ("received".into(), String::new()),
                _ => ("failed".into(), "It was not sent before the backup was made".into()),
            };
            store.db.execute(
                "INSERT INTO texts(number,key,incoming,text,data,at,state,error,read) VALUES (?,?,?,?,?,?,?,?,1)",
                params![number, store.key(&number), incoming, text, words(v, "data", 500_000), at, state, error],
            )?;
            written += 1;
        }
        if rung > 0 {
            in_order(store, "calls", "started")?;
        }
        if written > 0 {
            in_order(store, "texts", "at")?;
        }
        for what in KINDS {
            store.changed(what)?;
        }
        Ok(())
    })?;
    let people = if cards.is_empty() {
        0
    } else {
        store.import(&cards)?.0
    };
    store.nudge("changed");
    Ok(json!({"contacts": people, "calls": rung, "texts": written}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(dir: &std::path::Path) -> Store {
        let s = Store::open(&crate::store::Places::in_folder(dir)).unwrap();
        s.db.execute_batch(
            "INSERT INTO calls(modem_id,number,key,incoming,state,started,ended) VALUES ('a','07700900123','7700900123',1,'ended',5000,6000);
             INSERT INTO texts(modem_id,number,key,incoming,text,at,state,read) VALUES ('m1','07700900123','7700900123',1,'old one',1000,'received',0);
             INSERT INTO texts(number,key,incoming,text,at,state,token,sender,read) VALUES ('07700900123','7700900123',0,'half sent',2000,'sending','t',9,1);",
        )
        .unwrap();
        s
    }
    fn all() -> Vec<String> {
        KINDS.map(str::to_string).to_vec()
    }

    #[test]
    fn out_and_back_in() {
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let from = store(a.path());
        from.put_contact(
            &Card {
                name: "Ann".into(),
                numbers: vec![Number {
                    label: "Mobile".into(),
                    number: "07700900123".into(),
                }],
                ..Card::default()
            },
            None,
        )
        .unwrap();
        let mut text = Vec::new();
        give(&from, &all(), &mut text).unwrap();

        // Onto a phone that has newer things: they stay, and the old ones go before them
        let to = Store::open(&crate::store::Places::in_folder(b.path())).unwrap();
        to.db.execute_batch("INSERT INTO texts(number,key,incoming,text,at,state,read) VALUES ('07700900123','7700900123',1,'newest',9000,'received',0)").unwrap();
        let n = take(&to, &all(), &mut text.as_slice()).unwrap();
        assert_eq!(n, json!({"contacts": 1, "calls": 1, "texts": 2}));
        let said: Vec<(String, String)> = to
            .db
            .prepare("SELECT text, state FROM texts ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(std::result::Result::unwrap)
            .collect();
        let want = [
            ("old one", "received"),
            ("half sent", "failed"),
            ("newest", "received"),
        ];
        assert!(
            said.iter().map(|(a, b)| (a.as_str(), b.as_str())).eq(want),
            "{said:?}"
        );
        // Again: nothing twice
        assert_eq!(
            take(&to, &all(), &mut text.as_slice()).unwrap(),
            json!({"contacts": 0, "calls": 0, "texts": 0})
        );
        // One kind only
        let mut some = Vec::new();
        give(&from, &["contacts".into()], &mut some).unwrap();
        assert!(!String::from_utf8(some).unwrap().contains("old one"));
        // Damage changes nothing
        let mut bad = text.clone();
        bad.extend(b"{broken\n");
        from.db
            .execute_batch("DELETE FROM texts; DELETE FROM calls")
            .unwrap();
        assert!(take(&from, &all(), &mut bad.as_slice()).is_err());
        assert_eq!(
            from.db
                .query_row("SELECT COUNT(*) FROM texts", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
    }

    #[test]
    fn one_moment_while_others_write() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path());
        struct Slow<'a>(&'a std::path::Path, Vec<u8>);
        impl Write for Slow<'_> {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                // Another program, in the middle of the copy
                let other = Store::open(&crate::store::Places::in_folder(self.0)).unwrap();
                other.db.execute_batch("INSERT INTO texts(number,key,incoming,text,at,state,read) VALUES ('1','1',1,'came later',3000,'received',0)").unwrap();
                self.1.extend(b);
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut out = Slow(dir.path(), Vec::new());
        give(&s, &all(), &mut out).unwrap();
        let text = String::from_utf8(out.1).unwrap();
        assert!(
            text.contains("old one") && !text.contains("came later"),
            "{text}"
        );
    }
}
