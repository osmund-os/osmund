//! What an app may use. Android asks us, and we hold the answer: Android's own is set to follow it.

use crate::{problem, Result};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

pub struct Kind {
    pub id: &'static str,
    pub choices: &'static [&'static str],
    pub first: &'static str,
    /// What Android calls it. An app that asks for one of these asks for this.
    pub android: &'static [&'static str],
}

const USE: &[&str] = &["no", "ask", "while-using", "always"];

pub const KINDS: &[Kind] = &[
    Kind {
        id: "network",
        choices: &["off", "on"],
        first: "on",
        android: &["android.permission.INTERNET"],
    },
    Kind {
        id: "camera",
        choices: USE,
        first: "ask",
        android: &["android.permission.CAMERA"],
    },
    Kind {
        id: "microphone",
        choices: USE,
        first: "ask",
        android: &["android.permission.RECORD_AUDIO"],
    },
    Kind {
        id: "location",
        choices: USE,
        first: "ask",
        android: &[
            "android.permission.ACCESS_FINE_LOCATION",
            "android.permission.ACCESS_COARSE_LOCATION",
        ],
    },
    Kind {
        id: "contacts",
        choices: &["none", "chosen"],
        first: "none",
        android: &[
            "android.permission.READ_CONTACTS",
            "android.permission.WRITE_CONTACTS",
            "android.permission.GET_ACCOUNTS",
        ],
    },
    Kind {
        id: "notifications",
        choices: &["ask", "no", "on"],
        first: "ask",
        android: &["android.permission.POST_NOTIFICATIONS"],
    },
    Kind {
        id: "sensors",
        choices: &["off", "on"],
        first: "off",
        android: &[
            "android.permission.BODY_SENSORS",
            "android.permission.ACTIVITY_RECOGNITION",
            "android.permission.HIGH_SAMPLING_RATE_SENSORS",
        ],
    },
    Kind {
        id: "clipboard",
        choices: &["off", "on"],
        first: "off",
        android: &[],
    },
];

/// Android's permissions for files. They have a page of their own.
pub const FILES: &[&str] = &[
    "android.permission.READ_EXTERNAL_STORAGE",
    "android.permission.WRITE_EXTERNAL_STORAGE",
    "android.permission.MANAGE_EXTERNAL_STORAGE",
    "android.permission.READ_MEDIA_IMAGES",
    "android.permission.READ_MEDIA_VIDEO",
    "android.permission.READ_MEDIA_AUDIO",
    "android.permission.READ_MEDIA_VISUAL_USER_SELECTED",
];

const BACKGROUND: &str = "android.permission.ACCESS_BACKGROUND_LOCATION";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Permissions {
    /// Only those that were changed.
    set: BTreeMap<String, String>,
    pub contacts: BTreeSet<String>,
    /// What was used, newest first.
    pub log: Vec<(String, u64)>,
}

pub fn kind(id: &str) -> Option<&'static Kind> {
    KINDS.iter().find(|k| k.id == id)
}

fn asked_for(k: &Kind, asks: &BTreeSet<String>) -> bool {
    k.android.iter().any(|a| asks.contains(*a))
}

impl Permissions {
    pub fn state(&self, id: &str) -> &str {
        self.set
            .get(id)
            .map(String::as_str)
            .or(kind(id).map(|k| k.first))
            .unwrap_or("no")
    }

    pub fn set(&mut self, id: &str, state: &str, asks: &BTreeSet<String>) -> Result<()> {
        let Some(k) = kind(id) else {
            return problem("bad-request", "There is no such permission.");
        };
        if !self.choices(k, asks).contains(&state) {
            return problem("bad-request", "That is not a choice for this permission.");
        }
        self.set.insert(id.into(), state.into());
        Ok(())
    }

    fn choices(&self, k: &Kind, asks: &BTreeSet<String>) -> Vec<&'static str> {
        // "Always" is only for an app that said it wants to work in the background
        let always = k.id == "location" && asks.contains(BACKGROUND);
        k.choices
            .iter()
            .copied()
            .filter(|c| *c != "always" || always)
            .collect()
    }

    pub fn used(&mut self, id: &str, now: u64) {
        self.log.insert(0, (id.into(), now));
        self.log.truncate(50);
    }

    /// `works` is whether the phone can give this to an app at all yet. Until the camera and the others are
    /// connected to Android, an app gets nothing from them, whatever is chosen.
    pub fn list(&self, asks: &BTreeSet<String>) -> Value {
        let one = |k: &Kind| {
            let last = self.log.iter().find(|l| l.0 == k.id).map_or(0, |l| l.1);
            json!({"id": k.id, "state": self.state(k.id), "choices": self.choices(k, asks),
                "asked_for": asked_for(k, asks) || k.id == "clipboard", "last_used": last, "works": k.id == "network"})
        };
        KINDS.iter().map(one).collect()
    }

    pub fn log(&self) -> Value {
        self.log
            .iter()
            .map(|(id, at)| json!({"id": id, "at": at}))
            .collect()
    }

    pub fn to_json(&self) -> Value {
        json!({"set": self.set, "contacts": self.contacts, "log": self.log})
    }

    pub fn from_json(v: &Value) -> Self {
        let texts = |v: &Value| {
            v.as_array()
                .into_iter()
                .flatten()
                .filter_map(|t| Some(t.as_str()?.to_string()))
                .collect()
        };
        let none = Map::new();
        let set = v["set"].as_object().unwrap_or(&none).iter();
        let good = |(id, s): (&String, &Value)| {
            let s = s.as_str()?;
            kind(id)?
                .choices
                .contains(&s)
                .then(|| (id.clone(), s.to_string()))
        };
        let log = v["log"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|l| Some((l[0].as_str()?.to_string(), l[1].as_u64()?)));
        Self {
            set: set.filter_map(good).collect(),
            contacts: texts(&v["contacts"]),
            log: log.collect(),
        }
    }
}

/// For the install page: what it asks for that we have a switch for, and the rest.
pub fn wanted(asks: &BTreeSet<String>) -> (Value, Value) {
    let mut list: Vec<Value> = vec![];
    for k in KINDS.iter().filter(|k| asked_for(k, asks)) {
        let android: Vec<_> = k.android.iter().filter(|a| asks.contains(**a)).collect();
        list.push(json!({"id": k.id, "state": k.first, "android": android}));
    }
    let files: Vec<_> = FILES.iter().filter(|a| asks.contains(**a)).collect();
    if !files.is_empty() {
        list.push(json!({"id": "files", "state": "own", "android": files}));
    }
    let known = |a: &String| {
        FILES.contains(&a.as_str()) || KINDS.iter().any(|k| k.android.contains(&a.as_str()))
    };
    (
        list.into(),
        asks.iter().filter(|a| !known(a)).cloned().collect(),
    )
}

/// What Android is told for each of its own permissions: given or not. "Ask" is "not yet": Android's own
/// question is replaced by ours.
pub fn for_android(p: &Permissions, asks: &BTreeSet<String>) -> Vec<(&'static str, bool)> {
    let mut out = vec![];
    for k in KINDS {
        let yes = matches!(p.state(k.id), "on" | "while-using" | "always" | "chosen");
        // The internet has no switch in Android. The phone's firewall is the switch
        let real = k
            .android
            .iter()
            .filter(|a| k.id != "network" && asks.contains(**a));
        out.extend(real.map(|a| (*a, yes)));
    }
    // An app may always look: what it finds is decided by our file server
    out.extend(
        FILES
            .iter()
            .filter(|a| asks.contains(**a))
            .map(|a| (*a, true)),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asks(l: &[&str]) -> BTreeSet<String> {
        l.iter()
            .map(|s| format!("android.permission.{s}"))
            .collect()
    }

    #[test]
    fn only_the_internet_is_on_at_first() {
        let p = Permissions::default();
        let on: Vec<_> = KINDS
            .iter()
            .filter(|k| !matches!(p.state(k.id), "ask" | "off" | "none" | "no"))
            .map(|k| k.id)
            .collect();
        assert_eq!(on, ["network"]);
        let a = asks(&["INTERNET", "CAMERA", "READ_CONTACTS", "READ_MEDIA_IMAGES"]);
        assert_eq!(
            for_android(&p, &a),
            [
                ("android.permission.CAMERA", false),
                ("android.permission.READ_CONTACTS", false),
                ("android.permission.READ_MEDIA_IMAGES", true)
            ]
        );
    }

    #[test]
    fn choices_are_checked_and_kept() {
        let mut p = Permissions::default();
        let a = asks(&["CAMERA", "ACCESS_FINE_LOCATION"]);
        p.set("camera", "while-using", &a).unwrap();
        for (id, s) in [
            ("camera", "always"),
            ("camera", "on"),
            ("location", "always"),
            ("nothing", "on"),
        ] {
            assert_eq!(
                p.set(id, s, &a).unwrap_err().error,
                "bad-request",
                "{id} {s}"
            );
        }
        p.set(
            "location",
            "always",
            &asks(&["ACCESS_FINE_LOCATION", "ACCESS_BACKGROUND_LOCATION"]),
        )
        .unwrap();
        (0..60).for_each(|n| p.used("camera", n));
        assert_eq!((p.log.len(), p.log[0].1), (50, 59));
        assert_eq!(Permissions::from_json(&p.to_json()), p);
    }

    #[test]
    fn the_install_page_gets_switches_and_the_rest() {
        let (list, rest) = wanted(&asks(&["INTERNET", "READ_MEDIA_IMAGES", "VIBRATE"]));
        assert_eq!(list[0]["id"], "network");
        assert_eq!(
            (&list[0]["state"], &list[1]["id"], &list[1]["state"]),
            (&json!("on"), &json!("files"), &json!("own"))
        );
        assert_eq!(rest, json!(["android.permission.VIBRATE"]));
    }
}
