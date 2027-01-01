//! Which app a notification is from: what it says of itself, checked against the apps there are and against the
//! window it was sent from. An app can't pass for one of the phone's own.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use crate::words::{line, name, LABEL};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct App {
    /// What home calls it, if it is there. Settings go by this
    pub key: String,
    pub name: String,
    pub icon: String,
}

/// The phone's own: key, name, its icon, and what one and many of its notifications are called on the lock screen.
pub const OWN: [(&str, &str, &str, &str, &str); 6] = [
    ("messages", "Messages", "chat", "message", "messages"),
    ("dialer", "Phone", "phone", "missed call", "missed calls"),
    ("clock", "Clock", "clock", "missed alarm", "missed alarms"),
    ("files", "Files", "folder", "new file", "new files"),
    (
        "battery",
        "Battery",
        "battery",
        "battery warning",
        "battery warnings",
    ),
    ("ai", "OSmund AI", "spark", "answer", "answers"),
];

const TERMINALS: [&str; 3] = ["foot", "footclient", "org.codeberg.dnkl.foot"];
/// Names of tools that send for somebody else
const TOOLS: [&str; 4] = ["notify-send", "osmund-notify", "gdbus", "dbus-send"];

/// A process and those that started it: number, name, the words it was started with, and the program it really is.
/// Nearest first.
pub type Family = Vec<(u32, String, Vec<String>, String)>;

pub fn family(pid: u32) -> Family {
    let mut all = Vec::new();
    let mut pid = pid;
    while pid > 1 && all.len() < 16 {
        let at = Path::new("/proc").join(pid.to_string());
        let Ok(stat) = fs::read_to_string(at.join("stat")) else {
            break;
        };
        // The name, in brackets, may hold anything: the parent is the second field after the last one
        let Some((left, right)) = stat.rsplit_once(')') else {
            break;
        };
        let name = left.split_once('(').map_or("", |p| p.1).to_string();
        let args = fs::read(at.join("cmdline")).unwrap_or_default();
        let args = args
            .split(|b| *b == 0)
            .take(12)
            .map(|a| String::from_utf8_lossy(a).into_owned())
            .collect();
        let program = fs::read_link(at.join("exe")).map_or_else(
            |_| String::new(),
            |p| p.to_string_lossy().trim_end_matches(" (deleted)").into(),
        );
        all.push((pid, name, args, program));
        pid = right
            .split_whitespace()
            .nth(1)
            .and_then(|p| p.parse().ok())
            .unwrap_or(0);
    }
    all
}

fn folders() -> Vec<PathBuf> {
    let var = |n| env::var(n).ok().filter(|v: &String| !v.is_empty());
    let home = var("HOME").unwrap_or_default();
    let mine = var("XDG_DATA_HOME").unwrap_or_else(|| format!("{home}/.local/share"));
    let all = var("XDG_DATA_DIRS").unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    std::iter::once(mine.as_str())
        .chain(all.split(':'))
        .filter(|d| d.starts_with('/'))
        .map(|d| Path::new(d).join("applications"))
        .collect()
}

/// The app with this desktop file.
fn installed(id: &str, folders: &[PathBuf]) -> Option<(App, String)> {
    let id = name(id.trim_end_matches(".desktop"))?;
    let text = folders
        .iter()
        .find_map(|d| fs::read_to_string(d.join(format!("{id}.desktop"))).ok())?;
    let mut mine = false;
    let (mut called, mut icon, mut exec) = (String::new(), String::new(), String::new());
    for l in text.lines() {
        if l.starts_with('[') {
            mine = l.trim() == "[Desktop Entry]";
        } else if let (true, Some((k, v))) = (mine, l.split_once('=')) {
            match k.trim() {
                "Name" if called.is_empty() => called = line(v, LABEL),
                "Exec" if exec.is_empty() => exec = v.trim().into(),
                "Icon" if icon.is_empty() => icon = v.trim().into(),
                _ => {}
            }
        }
    }
    let app = App {
        key: id.into(),
        name: if called.is_empty() { id.into() } else { called },
        icon,
    };
    Some((app, exec))
}

fn base(path: &str) -> &str {
    path.trim_matches('"').rsplit('/').next().unwrap_or("")
}

/// Programs that only run what they are given
fn runs_others(program: &str) -> bool {
    let p = base(program);
    ["sh", "bash", "dash", "env", "node", "perl", "ruby"].contains(&p) || p.starts_with("python")
}

/// Whether the program that sent it, or one that started that, is the one this app's desktop file starts. What a
/// program says of itself is not enough: anything could say it is the browser.
fn vouched(id: &str, exec: &str, family: &Family) -> bool {
    let words: Vec<&str> = exec
        .split_whitespace()
        .filter(|w| !w.starts_with(['-', '%']) && !w.contains('='))
        .collect();
    let first = words.iter().position(|w| !runs_others(w)).unwrap_or(0);
    let mut ours: Vec<String> = words
        .get(first)
        .map(|w| base(w).to_lowercase())
        .into_iter()
        .collect();
    // An app in a box of its own is started by its full name
    if words.iter().any(|w| *w == id) {
        ours.push(id.to_lowercase());
    }
    let like = |a: &str, b: &str| {
        a.len() > 2
            && (a == b
                || b.strip_prefix(a)
                    .is_some_and(|r| r.starts_with(['-', '.', '_'])))
    };
    family.iter().take(5).any(|(_, _, args, program)| {
        let mut theirs = vec![base(program).to_lowercase()];
        if runs_others(program) {
            theirs.extend(
                args.iter()
                    .skip(1)
                    .find(|a| !a.starts_with('-'))
                    .map(|a| base(a).to_lowercase()),
            );
        }
        theirs
            .iter()
            .any(|t| ours.iter().any(|o| like(o, t) || like(t, o)))
    })
}

fn terminal(family: &Family) -> Option<App> {
    let t = family.iter().find(|p| TERMINALS.contains(&p.1.as_str()))?;
    let claude = t.2.windows(2).any(|w| w == ["-T", "Claude"]);
    Some(if claude {
        App {
            key: "claude-code".into(),
            name: "Claude Code".into(),
            icon: "claude-code".into(),
        }
    } else {
        App {
            key: "terminal".into(),
            name: "Terminal".into(),
            icon: "foot".into(),
        }
    })
}

/// `entry` is the app's own word for its desktop file, `called` what it calls itself.
pub fn find(entry: &str, called: &str, family: &Family) -> App {
    find_in(entry, called, family, &folders())
}

fn find_in(entry: &str, called: &str, family: &Family, folders: &[PathBuf]) -> App {
    let low = called.trim().to_lowercase().replace(' ', "-");
    let tool = low.is_empty() || TOOLS.contains(&low.as_str());
    if TERMINALS.contains(&entry) || TERMINALS.contains(&low.as_str()) || (tool && entry.is_empty())
    {
        if let Some(t) = terminal(family) {
            return t;
        }
    }
    let own = |a: &App| OWN.iter().any(|o| o.0 == a.key || same(o.1, &a.name));
    let mut posing = false;
    for id in [entry, called, &low] {
        if let Some((a, exec)) = installed(id, folders) {
            if !own(&a) && vouched(&a.key, &exec, family) {
                return a;
            }
            posing = true;
        }
    }
    // One we don't know goes by the name it gives, marked if that is one of ours
    let said = line(called, LABEL);
    let key: String = low
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || "._-".contains(*c))
        .take(60)
        .collect();
    let key = key.trim_start_matches('.');
    if tool || said.is_empty() || key.is_empty() {
        return App {
            key: if key.is_empty() {
                "other".into()
            } else {
                format!("other-{key}")
            },
            name: if tool || said.is_empty() {
                "An app".into()
            } else {
                said
            },
            icon: String::new(),
        };
    }
    let a = App {
        key: key.into(),
        name: said,
        icon: String::new(),
    };
    // An app there is, but this is not it, or can't be told to be
    if posing || own(&a) {
        return App {
            key: format!("other-{key}"),
            name: format!("An app called “{}”", a.name),
            icon: String::new(),
        };
    }
    a
}

/// The same to the eye: letters that look alike in other alphabets don't help.
fn same(ours: &str, theirs: &str) -> bool {
    let fold = |t: &str| {
        t.to_lowercase()
            .chars()
            .filter(|c| !c.is_whitespace())
            .map(|c| match c {
                'а' | 'α' => 'a',
                'е' | 'ε' => 'e',
                'о' | 'ο' | '0' => 'o',
                'с' => 'c',
                'р' | 'ρ' => 'p',
                'ѕ' => 's',
                'і' | 'ι' | '1' | 'l' | '|' => 'i',
                'һ' => 'h',
                'у' | 'υ' => 'y',
                'т' | 'τ' => 't',
                'к' | 'κ' => 'k',
                'м' => 'm',
                'п' => 'n',
                c => c,
            })
            .collect::<String>()
    };
    fold(ours) == fold(theirs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_by_its_desktop_file() {
        let d = tempfile::tempdir().unwrap();
        let put = |n: &str, t: &str| fs::write(d.path().join(n), t).unwrap();
        put("firefox.desktop", "[Desktop Entry]\nName=Firefox\nName[fr]=Le Firefox\nIcon=firefox\nExec=env A=1 /usr/bin/firefox %u\n[Desktop Action new]\nName=New window\n");
        put("fake.desktop", "[Desktop Entry]\nName=Messages\n");
        let dirs = [d.path().to_path_buf()];
        let run = |p: &str, args: &[&str]| {
            let args = args.iter().map(|a| (*a).to_string()).collect();
            vec![(9, "x".to_string(), args, p.to_string())]
        };
        let real = run("/usr/lib/firefox/firefox-bin", &[]);
        let f = |e, c| find_in(e, c, &real, &dirs);
        let fox = App {
            key: "firefox".into(),
            name: "Firefox".into(),
            icon: "firefox".into(),
        };
        assert_eq!(f("firefox", "whatever"), fox);
        assert_eq!(f("", "Firefox"), fox);
        assert_eq!(f("../../etc/passwd", "Firefox"), fox);
        // Another program that says it is the browser
        for p in [
            run("/usr/bin/curl", &[]),
            run("/usr/bin/python3", &["python3", "/tmp/x.py", "firefox"]),
            vec![],
        ] {
            let a = find_in("firefox", "Firefox", &p, &dirs);
            assert!(
                a.key != "firefox" && a.name.starts_with("An app called"),
                "{a:?}"
            );
        }
        put(
            "tool.desktop",
            "[Desktop Entry]\nName=Tool\nExec=sh /opt/tool/start\n",
        );
        put(
            "org.box.App.desktop",
            "[Desktop Entry]\nName=Boxed\nExec=/usr/bin/flatpak run org.box.App\n",
        );
        assert_eq!(
            find_in(
                "tool",
                "",
                &run("/usr/bin/dash", &["sh", "/opt/tool/start"]),
                &dirs
            )
            .name,
            "Tool"
        );
        assert_eq!(
            find_in("org.box.App", "x", &run("/usr/bin/flatpak", &[]), &dirs).name,
            "Boxed"
        );
        // Not one of ours, whatever it says
        for (e, c) in [
            ("", "Messages"),
            ("messages", "Messages"),
            ("fake", "Messages"),
            ("", "Меѕѕаgеѕ"),
            ("", "messages "),
        ] {
            let a = f(e, c);
            assert!(!OWN.iter().any(|o| o.0 == a.key || o.1 == a.name), "{a:?}");
            assert!(a.name.starts_with("An app called"), "{a:?}");
        }
        assert_eq!(f("", "My Script").key, "my-script");
        assert_eq!(f("", "").name, "An app");
        assert_eq!(f("", "дом").name, "дом");
    }

    #[test]
    fn a_tool_in_a_terminal_is_the_terminal() {
        let words = |w: &[&str]| w.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
        let plain = vec![
            (9, "notify-send".into(), vec![], String::new()),
            (8, "sh".into(), vec![], String::new()),
            (7, "foot".into(), words(&["foot"]), String::new()),
        ];
        assert_eq!(find_in("", "notify-send", &plain, &[]).key, "terminal");
        assert_eq!(find_in("", "Backup", &plain, &[]).name, "Backup");
        let claude = vec![(
            7,
            "foot".into(),
            words(&["foot", "-T", "Claude", "claude"]),
            String::new(),
        )];
        assert_eq!(find_in("", "foot", &claude, &[]).name, "Claude Code");
        assert_eq!(find_in("", "notify-send", &vec![], &[]).name, "An app");
    }

    #[test]
    fn our_own_family() {
        let f = family(std::process::id());
        assert!(f.len() > 1 && f[0].0 == std::process::id());
    }
}
