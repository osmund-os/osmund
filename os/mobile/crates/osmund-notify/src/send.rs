//! Sends a notification from a script or a terminal, with the words of the usual `notify-send`, which the phone
//! doesn't have.

use std::env;
use std::time::{Duration, Instant};

use crate::bus::{self, Kind, V};
use crate::watch::{NAME, PATH};
use crate::{said, Problem, Result};

#[derive(Default, Debug, PartialEq)]
struct Send {
    app: String,
    icon: String,
    urgency: Option<u32>,
    timeout: i32,
    replaces: u32,
    hints: Vec<V>,
    actions: Vec<V>,
    print: bool,
    wait: bool,
    words: Vec<String>,
}

fn hint(name: &str, kind: &str, v: V) -> V {
    V::List(vec![V::Str(name.into()), V::Var(kind.into(), Box::new(v))])
}

fn read(args: impl IntoIterator<Item = String>) -> Result<Send> {
    let mut s = Send {
        timeout: -1,
        ..Send::default()
    };
    let mut args = args.into_iter();
    while let Some(a) = args.next() {
        if a == "--" {
            s.words.extend(args.by_ref());
            break;
        }
        if !a.starts_with('-') || a == "-" {
            s.words.push(a);
            continue;
        }
        let (name, given) = match a.split_once('=') {
            Some((n, v)) if a.starts_with("--") => (n.to_string(), Some(v.to_string())),
            _ => (a.clone(), None),
        };
        match name.as_str() {
            "-p" | "--print-id" => s.print = true,
            "-w" | "--wait" => s.wait = true,
            "-e" | "--transient" => s.hints.push(hint("transient", "b", V::Bool(true))),
            _ => {
                let Some(v) = given.or_else(|| args.next()) else {
                    return said(format!("{name} needs a value"));
                };
                match name.as_str() {
                    "-a" | "--app-name" => s.app = v,
                    "-i" | "--icon" | "-n" | "--app-icon" => s.icon = v,
                    "-c" | "--category" => s.hints.push(hint("category", "s", V::Str(v))),
                    "-t" | "--expire-time" => s.timeout = v.parse().unwrap_or(-1),
                    "-r" | "--replace-id" => s.replaces = v.parse().unwrap_or(0),
                    "-u" | "--urgency" => {
                        s.urgency = Some(match v.as_str() {
                            "low" => 0,
                            "critical" => 2,
                            _ => 1,
                        });
                    }
                    "-A" | "--action" => {
                        let (id, label) = match v.split_once('=') {
                            Some((i, l)) => (i.to_string(), l.to_string()),
                            None => ((s.actions.len() / 2).to_string(), v),
                        };
                        s.actions.extend([V::Str(id), V::Str(label)]);
                        s.wait = true;
                    }
                    "-h" | "--hint" => {
                        let mut p = v.splitn(3, ':');
                        let (kind, name, v) = (p.next(), p.next(), p.next());
                        let (Some(kind), Some(name), Some(v)) = (kind, name, v) else {
                            return said("A hint is TYPE:NAME:VALUE");
                        };
                        if v.is_empty() {
                            continue;
                        }
                        s.hints.push(match kind.to_lowercase().as_str() {
                            "string" => hint(name, "s", V::Str(v.into())),
                            "int" => hint(name, "i", V::I32(v.parse().unwrap_or(0))),
                            "byte" => hint(name, "y", V::U32(v.parse().unwrap_or(0))),
                            "boolean" => hint(name, "b", V::Bool(v.eq_ignore_ascii_case("true"))),
                            _ => continue,
                        });
                    }
                    _ => return said(format!("{name} is not known here")),
                }
            }
        }
    }
    if s.words.is_empty() || s.words.len() > 2 {
        return said("Give a title, and a text if you like");
    }
    Ok(s)
}

pub fn run(args: impl IntoIterator<Item = String>) -> Result<()> {
    let mut s = read(args)?;
    if let Some(u) = s.urgency {
        s.hints.push(hint("urgency", "y", V::U32(u)));
    }
    let address = env::var("DBUS_SESSION_BUS_ADDRESS").unwrap_or_default();
    let (mut ears, mut mouth) = bus::open(&address)?;
    let mut words = s.words.into_iter();
    let app = if s.app.is_empty() {
        "notify-send".into()
    } else {
        s.app
    };
    let args = [
        V::Str(app),
        V::U32(s.replaces),
        V::Str(s.icon),
        V::Str(words.next().unwrap_or_default()),
        V::Str(words.next().unwrap_or_default()),
        V::List(s.actions),
        V::List(s.hints),
        V::I32(s.timeout),
    ];
    let n = mouth.ask(NAME, PATH, NAME, "Notify", "susssasa{sv}i", &args)?;
    let id = ears.answer(n)?.first().and_then(V::int).unwrap_or(0);
    if s.print {
        println!("{id}");
    }
    if !s.wait {
        return Ok(());
    }
    ears.patient();
    let began = Instant::now();
    // Nobody waits for more than a day
    while began.elapsed() < Duration::from_secs(86_400) {
        let m = ears
            .hear()
            .map_err(|_| Problem("The notifications have stopped".into()))?;
        let b = m.body.unwrap_or_default();
        if m.kind != Kind::Signal || b.first().and_then(V::int) != Some(id) {
            continue;
        }
        match m.what.as_str() {
            "ActionInvoked" => println!("{}", b.get(1).map_or("", V::str)),
            "NotificationClosed" => break,
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_foot_uses() {
        let line = "--wait --app-name foot --icon foot --category  --urgency normal --expire-time -1 --hint STRING:image-path: --hint BOOLEAN:suppress-sound:false --hint STRING:sound-name: --replace-id  --action default=Open --print-id -- -title body";
        let s = read(line.split(' ').map(String::from)).unwrap();
        assert!(s.wait && s.print && s.app == "foot" && s.timeout == -1);
        assert_eq!(s.words, ["-title", "body"]);
        assert_eq!(s.actions, [V::Str("default".into()), V::Str("Open".into())]);
        for bad in ["", "-a", "--nonsense x y", "a b c", "-h x y"] {
            assert!(
                read(bad.split(' ').filter(|w| !w.is_empty()).map(String::from)).is_err(),
                "{bad}"
            );
        }
    }
}
