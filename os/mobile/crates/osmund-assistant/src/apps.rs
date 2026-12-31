//! Apps and people by name.

use serde_json::Value;

use crate::{said, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    pub name: String,
    /// Label, number, and the number as people read it
    pub numbers: Vec<(String, String, String)>,
}

pub fn people(reply: &Value) -> Vec<Person> {
    let s = |v: &Value| v.as_str().unwrap_or("").to_string();
    reply["contacts"].as_array().map_or_else(Vec::new, |all| {
        all.iter()
            .map(|c| Person {
                name: s(&c["name"]),
                numbers: c["numbers"].as_array().map_or_else(Vec::new, |n| {
                    n.iter()
                        .map(|n| (s(&n["label"]), s(&n["number"]), s(&n["show"])))
                        .collect()
                }),
            })
            .collect()
    })
}

fn plain(s: &str) -> String {
    s.to_lowercase()
        .replace('\u{2019}', "'")
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Who is meant, and the number to use: a mobile first for a text, otherwise the first there is.
pub fn find_person(
    all: &[Person],
    said_name: &str,
    text: bool,
) -> Result<(String, String, String)> {
    let digits = said_name.chars().filter(char::is_ascii_digit).count();
    if digits >= 3
        && said_name
            .chars()
            .all(|c| c.is_ascii_digit() || " +-().".contains(c))
    {
        let n = said_name.trim().to_string();
        return Ok((n.clone(), n.clone(), n));
    }
    let want = plain(said_name);
    if want.is_empty() {
        return said("Who is that for?");
    }
    let tests: [&dyn Fn(&str) -> bool; 2] =
        [&|n| n == want, &|n| n.split(' ').next() == Some(&want)];
    for test in tests {
        let hits: Vec<&Person> = all.iter().filter(|p| test(&plain(&p.name))).collect();
        match hits.as_slice() {
            [] => {}
            [p] => {
                let mobile = p
                    .numbers
                    .iter()
                    .find(|n| text && n.0.to_lowercase().contains("mobile"));
                return match mobile.or_else(|| p.numbers.first()) {
                    Some(n) => Ok((p.name.clone(), n.1.clone(), n.2.clone())),
                    None => said(format!("{} has no number in Contacts", p.name)),
                };
            }
            many => {
                let names: Vec<&str> = many.iter().take(4).map(|p| p.name.as_str()).collect();
                return said(format!(
                    "Which one: {}? Say the whole name",
                    names.join(", ")
                ));
            }
        }
    }
    said(format!("There is nobody called {said_name} in Contacts"))
}

pub fn apps(list: &Value) -> Vec<App> {
    list.as_array().map_or_else(Vec::new, |a| {
        a.iter()
            .filter_map(|a| {
                Some(App {
                    id: a["id"].as_str()?.into(),
                    name: a["name"].as_str()?.into(),
                })
            })
            .collect()
    })
}

pub fn find_app(all: &[App], name: &str) -> Option<App> {
    let want = plain(name);
    // What people call things, and what they are called here
    let also: &[&str] = match want.as_str() {
        "browser" | "web browser" | "internet" | "web" => {
            &["firefox", "zen browser", "web browser"]
        }
        "texts" | "text messages" | "sms" => &["messages"],
        "dialler" | "dialer" | "phone app" => &["phone"],
        "people" | "address book" => &["contacts"],
        "alarm" | "alarms" | "timers" | "stopwatch" => &["clock"],
        "file manager" => &["files"],
        _ => &[],
    };
    let exact = |w: &str| {
        all.iter()
            .find(|a| plain(&a.name) == w || a.id.to_lowercase() == w)
    };
    if want.is_empty() {
        return None;
    }
    exact(&want)
        .or_else(|| also.iter().find_map(|w| exact(w)))
        .or_else(|| {
            let mut hits = all
                .iter()
                .filter(|a| plain(&a.name).split(' ').any(|w| w == want));
            hits.next().filter(|_| hits.next().is_none())
        })
        .cloned()
}
