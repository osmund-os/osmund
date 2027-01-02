//! Which map and mail service the owner picked. OSmund has no apps of its own for these yet, so they are web
//! pages. This file is the only place that knows them.

use std::path::PathBuf;

use serde_json::{json, Value};

use crate::web::asked;

/// Kind, name in the file, name on the screen, and its address with the words at the end.
const SERVICES: &[(&str, &str, &str, &str)] = &[
    (
        "maps",
        "osm",
        "OpenStreetMap",
        "https://www.openstreetmap.org/search?query=",
    ),
    (
        "maps",
        "google",
        "Google Maps",
        "https://www.google.com/maps/search/?api=1&query=",
    ),
    ("maps", "apple", "Apple Maps", "https://maps.apple.com/?q="),
    ("maps", "bing", "Bing Maps", "https://www.bing.com/maps?q="),
    (
        "mail",
        "gmail",
        "Gmail",
        "https://mail.google.com/mail/?view=cm&to=",
    ),
    (
        "mail",
        "outlook",
        "Outlook",
        "https://outlook.live.com/mail/0/deeplink/compose?to=",
    ),
];

fn file() -> PathBuf {
    let home = || PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config");
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|d| !d.is_empty())
        .map_or_else(home, PathBuf::from)
        .join("osmund/text.json")
}

fn kept() -> Value {
    std::fs::read_to_string(file())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

/// The page for these words, or nothing when no service was picked yet.
pub fn page(kind: &str, words: &str) -> Option<String> {
    let set = kept();
    let id = set[kind].as_str()?;
    page_of(kind, id, words)
}

fn page_of(kind: &str, id: &str, words: &str) -> Option<String> {
    SERVICES
        .iter()
        .find(|s| s.0 == kind && s.1 == id)
        .map(|s| format!("{}{}", s.3, asked(words)))
}

/// What there is to pick from, and what is picked.
pub fn list() -> Value {
    let set = kept();
    let of = |kind: &str| {
        let all: Vec<Value> = SERVICES
            .iter()
            .filter(|s| s.0 == kind)
            .map(|s| json!({"id": s.1, "name": s.2}))
            .collect();
        let chosen = set[kind]
            .as_str()
            .filter(|c| SERVICES.iter().any(|s| s.0 == kind && s.1 == *c))
            .unwrap_or("");
        json!({"all": all, "chosen": chosen})
    };
    json!({"maps": of("maps"), "mail": of("mail")})
}

/// Keeps a choice. An empty one means: ask again.
pub fn choose(kind: &str, id: &str) -> Result<(), String> {
    if !SERVICES
        .iter()
        .any(|s| s.0 == kind && (id.is_empty() || s.1 == id))
    {
        return Err("There is no such choice".into());
    }
    let mut set = kept();
    set[kind] = json!(id);
    let at = file();
    let new = at.with_extension("new");
    at.parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&new, format!("{set}\n")))
        .and_then(|()| std::fs::rename(&new, &at))
        .map_err(|_| "The choice could not be saved".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages() {
        assert_eq!(
            page_of("maps", "osm", "10 Downing Street, London").as_deref(),
            Some("https://www.openstreetmap.org/search?query=10%20Downing%20Street%2C%20London")
        );
        assert_eq!(page_of("mail", "osm", "x"), None);
        for s in SERVICES {
            assert!(
                crate::web::read(s.3).is_some_and(|l| l.warnings.is_empty() && l.url == s.3),
                "{}",
                s.3
            );
        }
    }
}
