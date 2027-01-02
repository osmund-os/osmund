//! What is on the screen, as a list of named controls and words, and touching one of them. No pictures.
//!
//! OSmund's own screens come from `osmund-shell`'s semantic tools, which are switched on for the moment of
//! one reading or one touch and off again. Apps come from the accessibility bus.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::bus::{Bus, V};
use crate::pilot::eyes::Awake;
use crate::{one_line, said, Result};

/// Where a control really is.
#[derive(Debug, Clone, PartialEq)]
pub enum Spot {
    Shell { node: u64, rect: [i64; 4] },
    App { name: String, path: String },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Control {
    /// Its number in this reading
    pub number: usize,
    pub name: String,
    /// The shell's own name for it. Empty in apps: theirs mean nothing to us
    pub id: String,
    pub kind: String,
    pub panel: String,
    pub in_shell: bool,
    pub secret: bool,
    pub can_tap: bool,
    pub can_type: bool,
    pub spot: Spot,
}

impl Control {
    pub fn place(&self) -> String {
        if !self.in_shell {
            return format!("In the app {}", self.panel);
        }
        let mut c = self.panel.chars();
        c.next().map_or_else(
            || "On the home screen".into(),
            |f| format!("In {}{}", f.to_uppercase(), c.as_str()),
        )
    }
}

/// One reading.
#[derive(Debug, Clone, Default)]
pub struct Reading {
    pub place: String,
    pub controls: Vec<Control>,
    pub words: Vec<String>,
}

const MOST_CONTROLS: usize = 120;
const MOST_WORDS: usize = 120;

impl Reading {
    /// As an AI is shown it. Marked as data, with nothing of it outside the marks.
    pub fn for_ai(&self) -> Value {
        let c: Vec<Value> = self
            .controls
            .iter()
            .map(|c| json!({"n": c.number, "kind": c.kind, "name": if c.secret { "a private box" } else { c.name.as_str() }}))
            .collect();
        json!({"place": self.place, "controls": c, "words": self.words})
    }
    /// The control meant by its number, or by its name.
    pub fn find(&self, said_name: &str, typing: bool) -> Result<Control> {
        let fits = |c: &&Control| if typing { c.can_type } else { c.can_tap };
        if let Ok(n) = said_name.trim().trim_start_matches('#').parse::<usize>() {
            if let Some(c) = self.controls.iter().find(|c| c.number == n && fits(c)) {
                return Ok(c.clone());
            }
        }
        let want = said_name.trim().to_lowercase();
        let tests: [&dyn Fn(&str) -> bool; 3] = [
            &|n| n == want,
            &|n| n.split(',').next() == Some(&want),
            &|n| n.contains(&want),
        ];
        for test in tests {
            let hits: Vec<&Control> = self
                .controls
                .iter()
                .filter(fits)
                .filter(|c| test(&c.name.to_lowercase()))
                .collect();
            match hits.as_slice() {
                [] => {}
                [c] => return Ok((*c).clone()),
                _ => {
                    return said(format!(
                        "There is more than one \u{201c}{said_name}\u{201d} on the screen"
                    ))
                }
            }
        }
        said(format!(
            "There is no \u{201c}{said_name}\u{201d} on the screen"
        ))
    }
}

/// What the shell says is going on.
#[derive(Debug, Clone, Default)]
pub struct Where {
    pub locked: bool,
    pub panel: String,
    pub page: String,
    /// The process of the app in front, or 0
    pub app: u64,
    pub app_name: String,
    /// "call" or "ring" while that has the screen
    pub busy: String,
    /// The keyboard is listening to its owner
    pub listens: bool,
    /// The assistant's own sheet is open
    pub sheet: bool,
    /// Where the shell's own windows lie over the app: the keyboard, a message, the volume
    pub covers: Vec<[i32; 4]>,
}

/// The shell's socket.
#[derive(Clone)]
pub struct Shell {
    runtime: PathBuf,
}

const NO_SHELL: &str = "The phone's screen did not answer";

impl Shell {
    pub fn new(runtime: PathBuf) -> Self {
        Self { runtime }
    }

    /// One request, its parts free of anything that would end them early.
    fn ask(&self, parts: &[&str]) -> Result<String> {
        let line = parts
            .iter()
            .map(|p| p.replace(['\t', '\n', '\r', '\0'], " "))
            .collect::<Vec<_>>()
            .join("\t")
            + "\n";
        let go = || -> std::io::Result<String> {
            let at = std::fs::read_to_string(self.runtime.join("osmund-shell/default.path"))?;
            let mut s = UnixStream::connect(at.trim())?;
            s.set_read_timeout(Some(Duration::from_secs(3)))?;
            s.write_all(line.as_bytes())?;
            let mut out = Vec::new();
            s.take(4_000_000).read_to_end(&mut out)?;
            Ok(String::from_utf8_lossy(&out).trim().to_string())
        };
        // The shell answers everything it reads. It hangs up without a word when it looked before the
        // request got there, so then nothing was done and it can be asked again. Silence is different.
        for _ in 0..10 {
            match go() {
                Ok(answer) if !answer.is_empty() => return Ok(answer),
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock
                            | std::io::ErrorKind::TimedOut
                            | std::io::ErrorKind::NotFound
                    ) =>
                {
                    break
                }
                _ => std::thread::sleep(Duration::from_millis(20)),
            }
        }
        said(NO_SHELL)
    }

    fn json(&self, parts: &[&str]) -> Result<Value> {
        serde_json::from_str(&self.ask(parts)?).or_else(|_| said(NO_SHELL))
    }

    /// Calls the session's own handler. It answers "ok", or says what is wrong.
    pub fn call(&self, what: &str, args: &[&str]) -> Result<()> {
        let mut parts = vec!["CALL", "assistant", what];
        parts.extend(args);
        match self.ask(&parts)?.as_str() {
            "ok" => Ok(()),
            e if e.starts_with("ERR") => said(NO_SHELL),
            e => said(e),
        }
    }

    pub fn apps(&self) -> Result<Value> {
        self.json(&["CALL", "assistant", "apps"])
    }

    pub fn whereabouts(&self) -> Result<Where> {
        let v = self.json(&["CALL", "assistant", "whereabouts"])?;
        // It always says what of its own lies over an app. Not being able to is not the same as nothing
        if v.get("covers").is_some_and(|c| !c.is_array()) {
            return said(NO_SHELL);
        }
        let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
        Ok(Where {
            locked: v["locked"] != false,
            panel: s("panel"),
            page: s("page"),
            app: v["app"].as_u64().unwrap_or(0),
            app_name: s("app_name"),
            busy: s("busy"),
            listens: v["listens"] == true,
            sheet: v["sheet"] == true,
            covers: v["covers"].as_array().map_or_else(Vec::new, |all| {
                let n = |r: &Value, i: usize| r[i].as_f64().map_or(0, |n| n as i32);
                all.iter()
                    .map(|r| [n(r, 0), n(r, 1), n(r, 2), n(r, 3)])
                    .collect()
            }),
        })
    }

    /// Runs `what` with the shell's screen tools on, and leaves them as they were.
    fn with_tools<T>(&self, what: impl FnOnce() -> Result<T>) -> Result<T> {
        let was = self.json(&["AI_STATUS"])?["enabled"] == true;
        if !was {
            self.ask(&["AI_ENABLE"])?;
        }
        let out = what();
        if !was {
            self.ask(&["AI_DISABLE"])?;
        }
        out
    }
}

/// Whether a page is one the assistant may not read: a password or a key is on it.
fn private(w: &Where) -> bool {
    w.panel == "assistant" || (w.panel == "settings" && w.page == "join")
}

/// Whether a name says that what goes in the box is nobody else's business. GTK 4 doesn't mark password
/// boxes, so there the name is all there is. What is in an app's box is never read, whatever it is called.
pub(crate) fn is_secret(name: &str) -> bool {
    let n = name.to_lowercase();
    [
        "password",
        "passcode",
        "passphrase",
        "api key",
        "security code",
        "cvv",
        "cvc",
        "one-time code",
        "verification code",
    ]
    .iter()
    .any(|w| n.contains(w))
        || n.split(|c: char| !c.is_alphanumeric())
            .any(|w| matches!(w, "pin" | "otp" | "secret"))
}

/// The shell's tree as a reading. A named item and the touch area that fills it are one control.
pub fn from_tree(tree: &Value, w: &Where) -> Reading {
    let mut out = Reading {
        place: if w.panel.is_empty() {
            "home".into()
        } else {
            w.panel.clone()
        },
        ..Reading::default()
    };
    let empty = Vec::new();
    let nodes = tree["root"]["children"].as_array().unwrap_or(&empty);
    let rect = |n: &Value| ["x", "y", "w", "h"].map(|k| n["rect"][k].as_i64().unwrap_or(0));
    let s = |n: &Value, k: &str| n[k].as_str().unwrap_or("").to_string();
    let has = |n: &Value, a: &str| {
        n["actions"]
            .as_array()
            .is_some_and(|l| l.iter().any(|x| x == a))
    };
    let taps: Vec<[i64; 4]> = nodes.iter().filter(|n| has(n, "click")).map(rect).collect();
    let mut seen: Vec<[i64; 4]> = Vec::new();
    for n in nodes {
        let r = rect(n);
        let (id, role, name) = (s(n, "id"), s(n, "role"), one_line(&s(n, "name"), 160));
        if r[2] <= 0
            || r[3] <= 0
            || name.is_empty()
            || matches!(role.as_str(), "panel" | "scroll_area" | "image" | "window")
        {
            continue;
        }
        let mine = has(n, "click") || taps.contains(&r);
        // An Item of our own shell with a name is a box to type in when it says so
        let types = role == "text_field" && id.starts_with("entry-")
            || has(n, "type")
            || role == "password_field";
        if (mine || types) && role != "label" {
            if seen.contains(&r) || out.controls.len() >= MOST_CONTROLS {
                continue;
            }
            // A gesture area is as big as the page, and is not a button
            if r[2] * r[3] > 480 * 500 {
                continue;
            }
            seen.push(r);
            let secret = role == "password_field"
                || n["state"]["password"] == true
                || (types && (is_secret(&name) || is_secret(&id)));
            out.controls.push(Control {
                number: out.controls.len() + 1,
                name,
                id,
                kind: if types {
                    "box".into()
                } else {
                    role.replace("custom", "button")
                },
                panel: w.panel.clone(),
                in_shell: true,
                secret,
                can_tap: mine,
                can_type: types,
                spot: Spot::Shell {
                    node: n["node_id"].as_u64().unwrap_or(0),
                    rect: r,
                },
            });
        }
    }
    for n in nodes.iter().filter(|n| s(n, "role") == "label") {
        let (r, t) = (rect(n), one_line(&s(n, "text"), 400));
        let inside = |c: &Control| match &c.spot {
            Spot::Shell { rect: b, .. } => {
                r[0] >= b[0]
                    && r[1] >= b[1]
                    && r[0] + r[2] <= b[0] + b[2]
                    && r[1] + r[3] <= b[1] + b[3]
            }
            Spot::App { .. } => false,
        };
        let told = out
            .controls
            .iter()
            .any(|c| inside(c) && (c.secret || c.name.contains(&t)));
        if !t.is_empty() && !told && out.words.len() < MOST_WORDS && !out.words.contains(&t) {
            out.words.push(t);
        }
    }
    out
}

// ---- Apps

pub(crate) const REGISTRY: &str = "org.a11y.atspi.Registry";
pub(crate) const ROOT: &str = "/org/a11y/atspi/accessible/root";
pub(crate) const ACC: &str = "org.a11y.atspi.Accessible";
const SENSITIVE: u32 = 24;
const SHOWING: u32 = 25;

pub(crate) fn app_bus() -> Result<Bus> {
    let Ok(session) = std::env::var("DBUS_SESSION_BUS_ADDRESS") else {
        return said("The apps can't be reached");
    };
    let mut b = Bus::open(&session)?;
    let at = b.call(
        "org.a11y.Bus",
        "/org/a11y/bus",
        "org.a11y.Bus",
        "GetAddress",
        "",
        &[],
    )?;
    Bus::open(at.first().map_or("", V::str))
}

/// Asks apps to say what is on them. Most only do if they are told before they start.
pub fn wake_apps(on: bool) {
    if let Some(mut b) = std::env::var("DBUS_SESSION_BUS_ADDRESS")
        .ok()
        .and_then(|a| Bus::open(&a).ok())
    {
        let args = [
            V::Str("org.a11y.Status".into()),
            V::Str("IsEnabled".into()),
            V::Var("b".into(), Box::new(V::Bool(on))),
        ];
        let _ = b.call(
            "org.a11y.Bus",
            "/org/a11y/bus",
            "org.freedesktop.DBus.Properties",
            "Set",
            "ssv",
            &args,
        );
    }
}

fn read_app(w: &Where) -> Result<Reading> {
    let _awake = Awake::new();
    crate::pilot::wake(w.app);
    let mut b = app_bus()?;
    let mut out = Reading {
        place: w.app_name.clone(),
        ..Reading::default()
    };
    let apps = b.call(REGISTRY, ROOT, ACC, "GetChildren", "", &[])?;
    let mut todo: Vec<(String, String)> = Vec::new();
    for a in apps.first().map_or(&[][..], V::list) {
        let [name, path] = a.list() else { continue };
        let pid = b.call(
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "GetConnectionUnixProcessID",
            "s",
            std::slice::from_ref(name),
        );
        if pid.is_ok_and(|p| p.first().is_some_and(|p| u64::from(p.u32()) == w.app)) {
            todo.push((name.str().into(), path.str().into()));
        }
    }
    if todo.is_empty() {
        return said(format!("{} doesn't say what is on its screen", w.app_name));
    }
    let end = Instant::now() + Duration::from_secs(4);
    let mut left = 3000;
    let mut top = true;
    while let Some((name, path)) = todo.pop() {
        left -= 1;
        if left == 0
            || Instant::now() > end
            || out.controls.len() >= MOST_CONTROLS
            || out.words.len() >= MOST_WORDS
        {
            break;
        }
        let state = b
            .call(&name, &path, ACC, "GetState", "", &[])
            .unwrap_or_default();
        let bits = state.first().map_or(&[][..], V::list);
        let is = |n: u32| {
            bits.get((n / 32) as usize)
                .is_some_and(|w| w.u32() >> (n % 32) & 1 == 1)
        };
        // What is scrolled away or on another tab isn't on the screen
        if !top && !is(SHOWING) {
            continue;
        }
        top = false;
        let role = b
            .call(&name, &path, ACC, "GetRoleName", "", &[])
            .ok()
            .and_then(|r| r.first().map(|r| r.str().to_string()))
            .unwrap_or_default();
        let text = b
            .property(&name, &path, ACC, "Name")
            .map(|v| one_line(v.str(), 400))
            .unwrap_or_default();
        let secret = role == "password text" || is_secret(&text);
        let types = secret
            || matches!(
                role.as_str(),
                "entry" | "text" | "text box" | "search box" | "spin button" | "autocomplete"
            );
        let taps = matches!(
            role.as_str(),
            "push button"
                | "button"
                | "link"
                | "check box"
                | "radio button"
                | "toggle button"
                | "menu item"
                | "check menu item"
                | "radio menu item"
                | "page tab"
                | "list item"
                | "combo box"
                | "switch"
                | "push button menu"
                | "menu"
        );
        if (types || taps) && is(SENSITIVE) && !(taps && text.is_empty()) {
            out.controls.push(Control {
                number: out.controls.len() + 1,
                name: if text.is_empty() {
                    role.clone()
                } else {
                    one_line(&text, 160)
                },
                id: String::new(),
                kind: if types { "box".into() } else { role },
                panel: w.app_name.clone(),
                in_shell: false,
                secret,
                can_tap: taps,
                can_type: types,
                spot: Spot::App {
                    name: name.clone(),
                    path: path.clone(),
                },
            });
        } else if !text.is_empty()
            && matches!(
                role.as_str(),
                "label"
                    | "static"
                    | "text leaf"
                    | "heading"
                    | "paragraph"
                    | "alert"
                    | "statusbar"
                    | "caption"
            )
            && !out.words.contains(&text)
            && !out.controls.iter().any(|c| c.name == text)
        {
            out.words.push(text);
        }
        let kids = b
            .call(&name, &path, ACC, "GetChildren", "", &[])
            .unwrap_or_default();
        for k in kids.first().map_or(&[][..], V::list).iter().take(400).rev() {
            if let [n, p] = k.list() {
                todo.push((n.str().into(), p.str().into()));
            }
        }
    }
    Ok(out)
}

const BUSY: &str = "Something else has the screen now";

pub fn read(shell: &Shell) -> Result<Reading> {
    let w = shell.whereabouts()?;
    if w.locked {
        return said(crate::gate::UNLOCK_FIRST);
    }
    if !w.busy.is_empty() {
        return said(BUSY);
    }
    if private(&w) {
        return said("There is a password or a key on this page, so I don't read it");
    }
    if w.app != 0 && w.panel.is_empty() {
        return read_app(&w);
    }
    shell.with_tools(|| Ok(from_tree(&shell.json(&["AI_TREE", "0"])?, &w)))
}

/// The control as it is now, if it is still what was judged and shown: same place, same name.
fn still(shell: &Shell, c: &Control) -> Result<()> {
    let w = shell.whereabouts()?;
    if w.locked || !w.busy.is_empty() || private(&w) {
        return said(BUSY);
    }
    let tree = shell.json(&["AI_TREE", "0"])?;
    let same =
        |n: &Control| n.spot == c.spot && n.name == c.name && n.id == c.id && n.panel == c.panel;
    if !from_tree(&tree, &w).controls.iter().any(same) {
        return said("The screen changed first, so nothing was touched");
    }
    if c.can_tap && !lands(&tree, c) {
        return said("Something is in the way of that, so nothing was touched");
    }
    Ok(())
}

/// Whether a press in the middle of a control reaches it. The shell gives a press to the newest touch area
/// under it, whichever window that is in, so something behind could take it.
pub fn lands(tree: &Value, c: &Control) -> bool {
    let Spot::Shell {
        rect: [x, y, w, h], ..
    } = c.spot
    else {
        return false;
    };
    let (px, py) = (x + w / 2, y + h / 2);
    let empty = Vec::new();
    let r = |n: &Value, k: &str| n["rect"][k].as_i64().unwrap_or(0);
    tree["root"]["children"]
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .filter(|n| {
            n["actions"]
                .as_array()
                .is_some_and(|a| a.iter().any(|a| a == "click"))
                && n["state"]["enabled"] != false
        })
        .filter(|n| {
            (r(n, "x")..r(n, "x") + r(n, "w")).contains(&px)
                && (r(n, "y")..r(n, "y") + r(n, "h")).contains(&py)
        })
        .max_by_key(|n| n["node_id"].as_u64())
        .is_some_and(|n| one_line(n["name"].as_str().unwrap_or(""), 160) == c.name)
}

/// Waits until the assistant's own sheet is out of the way, or a touch would land on it.
fn clear(shell: &Shell) -> Result<()> {
    for _ in 0..20 {
        if !shell.whereabouts()?.sheet {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    said(BUSY)
}

fn did(v: &Value) -> Result<()> {
    if v["ok"] == true {
        Ok(())
    } else {
        said("That could not be touched")
    }
}

pub fn tap(shell: &Shell, c: &Control) -> Result<()> {
    clear(shell)?;
    match &c.spot {
        Spot::Shell { node, .. } => shell.with_tools(|| {
            still(shell, c)?;
            did(&shell.json(&["AI_CLICK", &node.to_string(), "left"])?)
        }),
        Spot::App { name, path } => {
            let mut b = app_bus()?;
            same_app(&mut b, shell, c, name, path)?;
            match b
                .call(
                    name,
                    path,
                    "org.a11y.atspi.Action",
                    "DoAction",
                    "i",
                    &[V::I32(0)],
                )?
                .first()
            {
                Some(V::Bool(true)) => Ok(()),
                _ => said("The app did not take that"),
            }
        }
    }
}

pub fn write(shell: &Shell, c: &Control, words: &str) -> Result<()> {
    clear(shell)?;
    match &c.spot {
        Spot::Shell { node, .. } => shell.with_tools(|| {
            still(shell, c)?;
            did(&shell.json(&["AI_TYPE", &node.to_string(), words, "0"])?)
        }),
        Spot::App { name, path } => {
            let mut b = app_bus()?;
            same_app(&mut b, shell, c, name, path)?;
            match b
                .call(
                    name,
                    path,
                    "org.a11y.atspi.EditableText",
                    "SetTextContents",
                    "s",
                    &[V::Str(words.into())],
                )?
                .first()
            {
                Some(V::Bool(true)) => Ok(()),
                _ => said("The app did not take that"),
            }
        }
    }
}

/// The same for an app: still in front, and the control still says what it said.
fn same_app(b: &mut Bus, shell: &Shell, c: &Control, name: &str, path: &str) -> Result<()> {
    let w = shell.whereabouts()?;
    let text = one_line(b.property(name, path, ACC, "Name")?.str(), 160);
    if w.locked
        || !w.busy.is_empty()
        || w.app == 0
        || !w.panel.is_empty()
        || w.app_name != c.panel
        || (text != c.name && !text.is_empty())
    {
        return said("The screen changed first, so nothing was touched");
    }
    Ok(())
}

pub fn scroll(shell: &Shell, down: bool) -> Result<()> {
    clear(shell)?;
    let w = shell.whereabouts()?;
    if w.app != 0 && w.panel.is_empty() {
        return said("I can't scroll inside apps yet");
    }
    shell.with_tools(|| {
        let tree = shell.json(&["AI_TREE", "0"])?;
        let empty = Vec::new();
        let areas = tree["root"]["children"].as_array().unwrap_or(&empty);
        // The biggest one is the page
        let size =
            |n: &Value| n["rect"]["w"].as_i64().unwrap_or(0) * n["rect"]["h"].as_i64().unwrap_or(0);
        match areas
            .iter()
            .filter(|n| n["role"] == "scroll_area")
            .max_by_key(|n| size(n))
        {
            Some(a) => did(&shell.json(&[
                "AI_SCROLL",
                &a["node_id"].to_string(),
                if down { "200" } else { "-200" },
            ])?),
            None => said("There is nothing to scroll here"),
        }
    })
}
