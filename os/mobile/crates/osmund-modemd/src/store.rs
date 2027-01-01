//! Texts, on disk and private. An arrived text is here before the network is told that we have it.

use std::io;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};

use crate::text::{incoming, Incoming};

pub struct Store {
    db: Connection,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Received {
    pub id: i64,
    pub number: String,
    pub text: String,
    pub at: i64,
    pub minutes_east: i32,
    /// A picture message's notice, in hex
    pub data: String,
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs().cast_signed())
}

pub fn hex(raw: &[u8]) -> String {
    raw.iter().map(|b| format!("{b:02x}")).collect()
}

/// The same each time the network hands over one text, so a repeat shows once.
fn mark(m: &Incoming) -> String {
    let part = m
        .part
        .map_or((0, 0, 0), |p| (p.reference, p.total, p.number));
    let all = format!("{:?}", (&m.from, m.at, part, &m.text, &m.data));
    hex(&Sha256::digest(all))
}

const TABLES: &str = "
    CREATE TABLE IF NOT EXISTS raw (id INTEGER PRIMARY KEY, pdu BLOB NOT NULL, came INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS part (mark TEXT PRIMARY KEY, number TEXT NOT NULL, reference INTEGER NOT NULL,
        total INTEGER NOT NULL, place INTEGER NOT NULL, text TEXT NOT NULL, data TEXT NOT NULL,
        at INTEGER NOT NULL, east INTEGER NOT NULL, came INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS received (id INTEGER PRIMARY KEY AUTOINCREMENT, number TEXT NOT NULL,
        text TEXT NOT NULL, data TEXT NOT NULL, at INTEGER NOT NULL, east INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS seen (id INTEGER PRIMARY KEY AUTOINCREMENT, mark TEXT UNIQUE NOT NULL);
    CREATE TABLE IF NOT EXISTS sent (token TEXT PRIMARY KEY, mark TEXT NOT NULL, state TEXT NOT NULL,
        why TEXT NOT NULL, came INTEGER NOT NULL);
";
const DAY: i64 = 86_400;

fn sql(e: rusqlite::Error) -> io::Error {
    io::Error::other(e.to_string())
}

impl Store {
    pub fn open(folder: &Path) -> io::Result<Self> {
        let db = Connection::open(folder.join("texts.db")).map_err(sql)?;
        db.pragma_update(None, "journal_mode", "WAL").map_err(sql)?;
        db.pragma_update(None, "synchronous", "FULL").map_err(sql)?;
        db.execute_batch(TABLES).map_err(sql)?;
        // Whether these went is not known, and they are never sent again by themselves
        db.execute(
            "UPDATE sent SET state = 'unknown', why = ?1 WHERE state = 'sending'",
            [UNSURE],
        )
        .map_err(sql)?;
        db.execute("DELETE FROM sent WHERE came < ?1", [now() - 90 * DAY])
            .map_err(sql)?;
        Ok(Self { db })
    }

    /// Puts an arrived text on disk exactly as it came. When this returns, it is safe.
    pub fn keep(&self, pdu: &[u8]) -> io::Result<i64> {
        self.db
            .execute(
                "INSERT INTO raw (pdu, came) VALUES (?1, ?2)",
                params![pdu, now()],
            )
            .map_err(sql)?;
        Ok(self.db.last_insert_rowid())
    }

    /// Turns what was kept into texts to show. One that can't be read stays kept. Returns how many are new.
    pub fn sort(&mut self) -> io::Result<usize> {
        let waiting: Vec<(i64, Vec<u8>, i64)> = {
            let mut q = self
                .db
                .prepare("SELECT id, pdu, came FROM raw ORDER BY id")
                .map_err(sql)?;
            let rows = q
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .map_err(sql)?;
            rows.collect::<Result<_, _>>().map_err(sql)?
        };
        let mut new = 0;
        for (id, pdu, came) in waiting {
            if let Some(m) = incoming(&pdu) {
                new += self.show(id, &m, came).map_err(sql)?;
            }
        }
        Ok(new)
    }

    fn show(&mut self, id: i64, m: &Incoming, came: i64) -> rusqlite::Result<usize> {
        let t = self.db.transaction()?;
        let mark = mark(m);
        let at = m.at.unwrap_or(came);
        let data = hex(&m.data);
        t.execute("DELETE FROM raw WHERE id = ?1", [id])?;
        let repeat = m.at.is_some()
            && t.query_row("SELECT 1 FROM seen WHERE mark = ?1", [&mark], |_| Ok(()))
                .optional()?
                .is_some();
        let mut new = 0;
        if repeat {
            // Shown before
        } else if let Some(p) = m.part {
            t.execute("DELETE FROM part WHERE came < ?1", [came - 7 * DAY])?;
            t.execute(
                "INSERT OR IGNORE INTO part VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    mark,
                    m.from,
                    p.reference,
                    p.total,
                    p.number,
                    m.text,
                    data,
                    at,
                    m.minutes_east,
                    came
                ],
            )?;
            let mine = "number = ?1 AND reference = ?2 AND total = ?3";
            let key = params![m.from, p.reference, p.total];
            let have: u8 = t.query_row(
                &format!("SELECT COUNT(DISTINCT place) FROM part WHERE {mine}"),
                key,
                |r| r.get(0),
            )?;
            if have == p.total {
                t.execute(
                    &format!(
                        "INSERT INTO received (number, text, data, at, east)
                         SELECT number, group_concat(text, ''), group_concat(data, ''), min(at), east FROM
                         (SELECT * FROM part WHERE {mine} GROUP BY place ORDER BY place)"
                    ),
                    key,
                )?;
                // Only now: until then a repeated part must still count
                t.execute(
                    &format!(
                        "INSERT OR IGNORE INTO seen (mark) SELECT mark FROM part WHERE {mine}"
                    ),
                    key,
                )?;
                t.execute(&format!("DELETE FROM part WHERE {mine}"), key)?;
                new = 1;
            }
        } else {
            t.execute(
                "INSERT INTO received (number, text, data, at, east) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![m.from, m.text, data, at, m.minutes_east],
            )?;
            t.execute("INSERT OR IGNORE INTO seen (mark) VALUES (?1)", [&mark])?;
            new = 1;
        }
        t.execute(
            "DELETE FROM seen WHERE id <= (SELECT max(id) FROM seen) - 1000",
            [],
        )?;
        t.commit()?;
        Ok(new)
    }

    pub fn received(&self) -> io::Result<Vec<Received>> {
        let mut q = self
            .db
            .prepare("SELECT id, number, text, data, at, east FROM received ORDER BY id")
            .map_err(sql)?;
        let each = |r: &rusqlite::Row| {
            Ok(Received {
                id: r.get(0)?,
                number: r.get(1)?,
                text: r.get(2)?,
                data: r.get(3)?,
                at: r.get(4)?,
                minutes_east: r.get(5)?,
            })
        };
        let rows = q.query_map([], each).map_err(sql)?;
        rows.collect::<Result<_, _>>().map_err(sql)
    }

    /// The app has it, so it goes.
    pub fn forget(&self, id: i64) -> io::Result<()> {
        self.db
            .execute("DELETE FROM received WHERE id = ?1", [id])
            .map(|_| ())
            .map_err(sql)
    }

    /// Notes a text before it is sent. Gives what became of it when this token was used before, and an
    /// error when that was for another text.
    pub fn begin(
        &self,
        token: &str,
        number: &str,
        text: &str,
    ) -> io::Result<Option<(String, String)>> {
        let mark = hex(&Sha256::digest(format!("{:?}", (number, text))));
        let before: Option<(String, String, String)> = self
            .db
            .query_row(
                "SELECT mark, state, why FROM sent WHERE token = ?1",
                [token],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(sql)?;
        match before {
            Some((m, ..)) if m != mark => {
                Err(io::Error::other("This token was used for another text"))
            }
            Some((_, state, why)) => Ok(Some((state, why))),
            None => {
                self.db
                    .execute(
                        "INSERT INTO sent VALUES (?1, ?2, 'sending', '', ?3)",
                        params![token, mark, now()],
                    )
                    .map_err(sql)?;
                Ok(None)
            }
        }
    }

    pub fn finish(&self, token: &str, state: &str, why: &str) -> io::Result<()> {
        self.db
            .execute(
                "UPDATE sent SET state = ?2, why = ?3 WHERE token = ?1",
                params![token, state, why],
            )
            .map(|_| ())
            .map_err(sql)
    }

    pub fn outcome(&self, token: &str) -> io::Result<(String, String)> {
        self.db
            .query_row(
                "SELECT state, why FROM sent WHERE token = ?1",
                [token],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(sql)
            .map(|o| {
                o.unwrap_or_else(|| ("unknown".into(), "Nothing is known about this text".into()))
            })
    }
}

pub const UNSURE: &str = "It may have been sent. Check before sending it again";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::{outgoing, tests::deliver};

    fn keep(s: &mut Store, text: &str, only: &[usize]) -> usize {
        let parts = outgoing("07700900123", text, 9).unwrap();
        for i in only {
            s.keep(&deliver(&parts[*i], "+447700900999")).unwrap();
        }
        s.sort().unwrap()
    }

    #[test]
    fn a_text_survives_a_restart_and_shows_once() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(dir.path()).unwrap();
        let parts = outgoing("07700900123", "Hello", 9).unwrap();
        s.keep(&deliver(&parts[0], "+447700900999")).unwrap();
        drop(s); // before it was sorted
        s = Store::open(dir.path()).unwrap();
        assert_eq!(s.sort().unwrap(), 1);
        assert_eq!(keep(&mut s, "Hello", &[0]), 0);
        let got = s.received().unwrap();
        assert_eq!((got.len(), got[0].text.as_str()), (1, "Hello"));
        s.forget(got[0].id).unwrap();
        assert_eq!(keep(&mut s, "Hello", &[0]), 0);
        assert_eq!(s.received().unwrap(), []);
    }

    #[test]
    fn the_parts_of_a_long_text_join_in_any_order() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(dir.path()).unwrap();
        let text = "one two three ".repeat(30);
        assert_eq!(keep(&mut s, &text, &[2, 0, 0]), 0);
        assert_eq!(keep(&mut s, &text, &[1]), 1);
        assert_eq!(s.received().unwrap()[0].text, text);
        assert_eq!(keep(&mut s, &text, &[0, 1, 2]), 0);
    }

    #[test]
    fn an_unreadable_text_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(dir.path()).unwrap();
        s.keep(&[1, 2, 3]).unwrap();
        assert_eq!(s.sort().unwrap(), 0);
        let left: i64 =
            s.db.query_row("SELECT count(*) FROM raw", [], |r| r.get(0))
                .unwrap();
        assert_eq!(left, 1);
    }

    #[test]
    fn a_token_sends_once_and_a_restart_leaves_doubt() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(dir.path()).unwrap();
        assert_eq!(s.begin("t", "1234", "x").unwrap(), None);
        assert_eq!(s.begin("t", "1234", "x").unwrap().unwrap().0, "sending");
        assert!(s.begin("t", "1234", "y").is_err());
        drop(s);
        let s = Store::open(dir.path()).unwrap();
        assert_eq!(s.outcome("t").unwrap().0, "unknown");
        s.finish("t", "sent", "").unwrap();
        assert_eq!(s.outcome("t").unwrap(), ("sent".into(), String::new()));
    }
}
