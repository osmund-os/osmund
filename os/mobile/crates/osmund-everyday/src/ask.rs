//! One request in, one answer out.

use std::env;
use std::path::PathBuf;

use osmund_clock::commands::local_zone;
use osmund_clock::store::now;
use osmund_files::trash::{bins, Bin};
use serde_json::{json, Value};

use crate::calc::{is_sum, work, Last};
use crate::calendar;
use crate::files;
use crate::notes;
use crate::weather;
use crate::{said, Result};

/// Where things are kept.
#[derive(Clone)]
pub struct Places {
    /// The person's own folder, where notes are
    pub home: PathBuf,
    /// What the apps keep for themselves
    pub data: PathBuf,
    /// What can be fetched again
    pub cache: PathBuf,
}

impl Places {
    pub fn from_env() -> Self {
        let var = |name| {
            env::var_os(name)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let home = var("HOME").unwrap_or_else(|| "/".into());
        Self {
            data: var("XDG_DATA_HOME")
                .unwrap_or_else(|| home.join(".local/share"))
                .join("osmund"),
            cache: var("XDG_CACHE_HOME")
                .unwrap_or_else(|| home.join(".cache"))
                .join("osmund/everyday"),
            home,
        }
    }
    /// The Trash
    pub fn bins(&self) -> Vec<Bin> {
        let mut all = bins(&self.home, []);
        if let Some(share) = self.data.parent() {
            all[0].at = share.join("Trash");
        }
        all
    }
    /// Now on the phone's clock, as the Trash writes it: 2027-01-31T14:05:00
    pub fn now_words(&self) -> String {
        let (day, s) = local_zone().local(now().wall.div_euclid(1000));
        let (y, m, d) = crate::days::date(day);
        format!(
            "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}",
            s / 3600,
            s / 60 % 60,
            s % 60
        )
    }
}

pub fn answer(q: &Value, places: &Places) -> Value {
    let done = match q["app"].as_str() {
        Some("calc") => calc(q, places),
        Some("calendar") => calendar::answer(q, places),
        Some("weather") => weather::answer(q, places),
        Some("notes") => notes::answer(q, places),
        _ => said("That is not something the phone does"),
    };
    match done {
        Ok(mut reply) => {
            reply["ok"] = json!(true);
            reply
        }
        Err(e) => json!({"ok": false, "error": e.0}),
    }
}

pub fn words<'a>(q: &'a Value, name: &str) -> &'a str {
    q[name].as_str().unwrap_or("")
}

/// Sums that are kept, newest first.
const KEPT: usize = 200;

fn calc(q: &Value, places: &Places) -> Result<Value> {
    let file = places.data.join("calculator.json");
    let read = || -> Value {
        let was =
            files::read(&file, 4_000_000).and_then(|t| serde_json::from_slice::<Value>(&t).ok());
        was.filter(|v| v["sums"].is_array())
            .unwrap_or_else(|| json!({"sums": [], "radians": false}))
    };
    let change = |with: &dyn Fn(&mut Value)| -> Result<Value> {
        let _lock = files::hold(&places.data, "calculator.lock")?;
        let mut all = read();
        with(&mut all);
        files::write(&file, all.to_string().as_bytes())?;
        Ok(all)
    };
    match words(q, "cmd") {
        "work" => {
            let text = words(q, "text");
            let last = Last {
                shown: words(q, "last"),
                held: words(q, "held"),
            };
            let a = work(text, Some(&last), q["radians"] == true)?;
            Ok(json!({"shown": a.shown, "held": a.held, "sum": is_sum(text)}))
        }
        "history" => Ok(read()),
        "keep" => change(&|all| {
            let one = json!({"sum": words(q, "text"), "shown": words(q, "shown"), "held": words(q, "held")});
            if let Some(s) = all["sums"].as_array_mut() {
                s.insert(0, one);
                s.truncate(KEPT);
            }
        }),
        "clear" => change(&|all| all["sums"] = json!([])),
        "angle" => change(&|all| all["radians"] = json!(q["radians"] == true)),
        _ => said("That is not something the calculator does"),
    }
}
