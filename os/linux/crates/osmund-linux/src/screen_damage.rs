//! `osmund-linux screen-damage`, installed as `osmund-screen-damage`: live in the good part of a screen that is
//! broken in part. Which part that is comes from osmund-core; this keeps the marks, applies them, and goes back
//! by itself when something is only being tried. See core/docs/SCREEN-DAMAGE.md for the file.
//!
//! Setting the screen up (Hyprland's monitor rules, telling osmund-wm) stays with `osmund-display-safe-area`.

use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use osmund_core::json::Json;
use osmund_core::safe_area::is_valid_display_name;
use osmund_core::screen_damage::{GoodPart, PartLimits, ScreenDamageFile};
use osmund_core::ScreenRect;

pub const USAGE: &str = "osmund-screen-damage: live in the good part of a screen that is broken in part.

  osmund-screen-damage try OUTPUT WIDTH HEIGHT JSON [--seconds 15]
                                     use these marks now, and go back by itself unless they are kept
  osmund-screen-damage keep OUTPUT   keep what is being tried
  osmund-screen-damage back OUTPUT   stop trying: back to what was kept before
  osmund-screen-damage toggle [OUTPUT]  use the marks, or the whole screen (the marks stay)
  osmund-screen-damage reset OUTPUT  forget the marks
  osmund-screen-damage show [OUTPUT] [--json]

JSON is one entry of `displays` in ~/.config/osmund/display-safe-areas.json (core/docs/SCREEN-DAMAGE.md).
What is tried is kept apart, as `trying` in that entry, with the time it ends in `until`.
Ends with 0 only when the screen really changed. 3: too little would be left, so nothing was done.";

const EDGES: [&str; 4] = ["top", "bottom", "left", "right"];
/// Only ours: what a caller sends may not set them
const OURS: [&str; 4] = ["trying", "until", "token", "only_trying"];

#[derive(Debug)]
struct Refused(String, u8);

type Result<T> = std::result::Result<T, Refused>;

fn refuse<T>(words: impl Into<String>) -> Result<T> {
    Err(Refused(words.into(), 1))
}
fn wrong<T>(words: impl Into<String>) -> Result<T> {
    Err(Refused(words.into(), 2))
}
fn too_little<T>() -> Result<T> {
    Err(Refused("clamped: too little of the screen would be left, so nothing was changed.".into(), 3))
}

// ---- small things -----------------------------------------------------------------------------

fn config_home() -> PathBuf {
    env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(env::var_os("HOME").unwrap_or_default()).join(".config")
    })
}

fn store_path() -> PathBuf {
    config_home().join("osmund/display-safe-areas.json")
}

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

fn text(j: &Json) -> String {
    let mut out = String::new();
    j.write(&mut out);
    out
}

fn empty() -> Json {
    Json::Obj(Vec::new())
}

fn without(j: &Json, names: &[&str]) -> Json {
    Json::Obj(j.fields().iter().filter(|(k, _)| !names.contains(&k.as_str())).cloned().collect())
}

/// Half a file is never there to be read.
fn write_whole(path: &Path, body: &str) -> Result<()> {
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&tmp, body)
        .and_then(|()| fs::rename(&tmp, path))
        .or_else(|e| refuse(format!("{}: {e}", path.display())))
}

// ---- the file ---------------------------------------------------------------------------------

struct Store {
    root: Json,
    displays: Vec<Json>,
    monitors: Json,
}

fn is_for(entry: &Json, output: &str) -> bool {
    entry.get("output").and_then(Json::as_str) == Some(output)
}

impl Store {
    fn read() -> Result<Json> {
        for p in [store_path(), config_home().join("obuntu/display-safe-areas.json")] {
            match fs::read_to_string(&p) {
                Ok(raw) => {
                    return match Json::parse(raw.trim_start_matches('\u{feff}')) {
                        Ok(j @ Json::Obj(_)) => Ok(j),
                        Ok(_) => refuse(format!("{} is not what it should be", p.display())),
                        Err(e) => refuse(format!("{} is damaged: {e}", p.display())),
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return refuse(format!("{}: {e}", p.display())),
            }
        }
        Ok(empty())
    }

    /// A try whose time is over has ended, whether or not its timer ran.
    fn load() -> Result<Self> {
        let root = Self::read()?;
        let mut displays: Vec<Json> =
            root.get("displays").map_or(&[][..], Json::items).iter().filter(|d| matches!(d, Json::Obj(_))).cloned().collect();
        for d in &mut displays {
            let over = d.get("trying").is_some_and(|t| t.get("until").and_then(Json::as_f64).unwrap_or(0.0) <= now());
            if over {
                *d = without(d, &["trying"]);
            }
        }
        let monitors = root.get("monitors").filter(|m| matches!(m, Json::Obj(_))).cloned().unwrap_or_else(empty);
        Ok(Self { root, displays, monitors })
    }

    fn entry(&self, output: &str) -> Option<&Json> {
        self.displays.iter().find(|d| is_for(d, output))
    }

    /// What was kept for this screen: drawn marks, else an older program's margins, else nothing.
    fn kept(&self, output: &str) -> Json {
        if let Some(d) = self.entry(output).filter(|d| d.get("only_trying").is_none()) {
            return without(d, &["trying"]);
        }
        let mut insets = empty();
        for e in EDGES {
            let px = self.monitors.get(output).and_then(|m| m.get(e)).and_then(Json::as_f64).unwrap_or(0.0);
            insets.set(e, Json::num(px.clamp(0.0, 32_767.0) as u32));
        }
        let mut d = empty();
        d.set("output", Json::Str(output.into()));
        d.set("enabled", Json::Bool(true));
        d.set("insets", insets);
        d.set("dead_zones", Json::Arr(Vec::new()));
        d
    }

    fn put(&mut self, output: &str, entry: Option<Json>) {
        self.displays.retain(|d| !is_for(d, output));
        self.displays.extend(entry);
    }

    fn save(&mut self) -> Result<()> {
        self.displays.retain(|d| d.get("only_trying").is_none() || d.get("trying").is_some());
        self.root.set("version", Json::num(2));
        self.root.set("displays", Json::Arr(self.displays.clone()));
        self.root.set("monitors", self.monitors.clone());
        write_whole(&store_path(), &(text(&self.root) + "\n"))
    }
}

/// The good part with these marks, and no other entry of the file in the way.
fn part_of(entry: &Json, output: &str, (w, h): (u32, u32)) -> Result<GoodPart> {
    let mut e = entry.clone();
    e.set("output", Json::Str(output.into()));
    let mut file = empty();
    file.set("displays", Json::Arr(vec![e]));
    let file = ScreenDamageFile::from_json(&text(&file)).or_else(wrong)?;
    Ok(file.good_part(output, w, h, PartLimits::DESKTOP))
}

fn insets(p: &GoodPart) -> [u32; 4] {
    [p.insets.top, p.insets.bottom, p.insets.left, p.insets.right].map(u32::from)
}

fn part_json(p: &GoodPart) -> Json {
    let rect = |r: ScreenRect| {
        let mut j = empty();
        for (k, v) in [("x", r.x.max(0) as u32), ("y", r.y.max(0) as u32), ("width", r.w), ("height", r.h)] {
            j.set(k, Json::num(v));
        }
        j
    };
    let kept = p.kept.iter().map(|k| {
        let mut j = rect(k.rect);
        j.set("kind", Json::Str(k.kind.as_str().into()));
        // The rectangles of one piece have the same number, and the box round all of it
        j.set("piece", Json::num(k.piece.into()));
        j.set("round", rect(k.round));
        j
    });
    let mut margins = empty();
    for (e, px) in EDGES.iter().zip(insets(p)) {
        margins.set(e, Json::num(px));
    }
    let mut out = empty();
    out.set("rect", rect(p.rect));
    out.set("insets", margins);
    out.set("kept", Json::Arr(kept.collect()));
    out.set("clamped", Json::Bool(p.clamped));
    out
}

// ---- the screen -------------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct Screen {
    name: String,
    focused: bool,
    /// The whole screen, broken parts included
    size: (u32, u32),
    /// Where the compositor lets things be. osmund-wm makes the monitor as large as its good part
    used: ScreenRect,
    scale: f64,
    /// Left, top, right, bottom, as Hyprland gives it
    reserved: Vec<f64>,
}

fn screens() -> Vec<Screen> {
    let out = Command::new("hyprctl").args(["-j", "monitors"]).stderr(Stdio::null()).output();
    let Some(all) = out.ok().and_then(|o| String::from_utf8(o.stdout).ok()).and_then(|s| Json::parse(&s).ok()) else {
        return Vec::new();
    };
    let screen = |m: &Json| {
        let n = |k: &str| m.get(k).and_then(Json::as_f64).unwrap_or(0.0);
        let scale = if n("scale") > 0.0 { n("scale") } else { 1.0 };
        let (w, h) = ((n("width") / scale).round() as u32, (n("height") / scale).round() as u32);
        let size = if n("transform") as u32 % 2 == 1 { (h, w) } else { (w, h) };
        let of = |j: &Json, k: &str| j.get(k).and_then(Json::as_f64).unwrap_or(0.0);
        // Only osmund-wm has these, and only on a damaged screen. They are in logical pixels already
        let size = m.get("panel").map_or(size, |p| (of(p, "width") as u32, of(p, "height") as u32));
        let used = m.get("goodPart").map_or(ScreenRect::new(0, 0, size.0, size.1), |g| {
            ScreenRect::new(of(g, "x") as i32, of(g, "y") as i32, of(g, "width") as u32, of(g, "height") as u32)
        });
        Some(Screen {
            name: m.get("name")?.as_str()?.to_string(),
            focused: m.get("focused").and_then(Json::as_bool).unwrap_or(false),
            size,
            used,
            scale,
            reserved: m.get("reserved").map_or(&[][..], Json::items).iter().filter_map(Json::as_f64).collect(),
        })
    };
    all.items().iter().filter_map(screen).filter(|s| s.size.0 > 0 && s.size.1 > 0).collect()
}

fn screen(output: &str) -> Result<Screen> {
    screens().into_iter().find(|s| s.name == output).ok_or_else(|| Refused(format!("There is no screen called {output} on now."), 1))
}

fn on_osmund_wm() -> bool {
    env::var("HYPRLAND_INSTANCE_SIGNATURE").is_ok_and(|s| s.starts_with("osmund_wm_"))
}

/// One request to osmund-wm, and its answer.
fn ask_osmund_wm(request: &str) -> Result<String> {
    let signature = env::var("HYPRLAND_INSTANCE_SIGNATURE").unwrap_or_default();
    let door = PathBuf::from(env::var_os("XDG_RUNTIME_DIR").unwrap_or_default()).join("hypr").join(signature).join(".socket.sock");
    let ask = || {
        let mut s = UnixStream::connect(&door)?;
        s.set_read_timeout(Some(Duration::from_secs(5)))?;
        s.write_all(request.as_bytes())?;
        let mut answer = String::new();
        s.read_to_string(&mut answer)?;
        Ok::<_, io::Error>(answer)
    };
    ask().or_else(|e| refuse(format!("osmund-wm didn't answer: {e}")))
}

/// Anything but "ok" is a refusal.
fn tell_osmund_wm(request: &str) -> Result<()> {
    match ask_osmund_wm(request)?.trim() {
        "ok" => Ok(()),
        "err: not while locked" => refuse("Not while the screen is locked."),
        other => refuse(format!("osmund-wm did not take it: {}", other.trim_start_matches("err: "))),
    }
}

/// What osmund-wm says about a damaged screen now: `on`, `trying`.
fn osmund_wm_says(output: &str, what: &str) -> Option<bool> {
    let state = ask_osmund_wm("j/safeareas").ok().and_then(|s| Json::parse(&s).ok());
    let all = state.as_ref().and_then(|s| s.get("monitors")).map_or(&[][..], Json::items);
    all.iter().find(|m| m.get("monitor").and_then(Json::as_str) == Some(output))?.get(what)?.as_bool()
}

/// The tool that knows the compositors: next to us, or on the path.
fn safe_area_tool(args: &[String]) -> Result<bool> {
    let tool = env::var("OSMUND_SAFE_AREA_BIN").unwrap_or_else(|_| "osmund-display-safe-area".into());
    Command::new(&tool)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .status()
        .map(|s| s.success())
        .or_else(|e| refuse(format!("{tool}: {e}")))
}

/// Reserves the room, and looks whether it is there: Hyprland says "ok" to things it does not do.
fn apply(output: &str, want: [u32; 4]) -> Result<()> {
    if on_osmund_wm() {
        // It takes the marks from the file. A try goes on through that, so it has to be ended too
        tell_osmund_wm(&format!("dispatch safearea back {output}"))?;
        return tell_osmund_wm("reload_safe_areas");
    }
    let mut args = vec!["apply".to_string(), output.to_string()];
    args.extend(want.iter().map(u32::to_string));
    safe_area_tool(&args)?;
    let [top, bottom, left, right] = want.map(f64::from);
    for _ in 0..10 {
        // Bars reserve room of their own on top of this
        let there = screen(output).is_ok_and(|s| {
            matches!(s.reserved[..], [l, t, r, b] if l >= left && t >= top && r >= right && b >= bottom)
        });
        if there {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(50));
    }
    refuse("The compositor did not take it.")
}

/// Puts the middle of the lock screen in the largest part with no mark in it at all: a password box may not lose a
/// corner, also where windows are allowed round a mark. hyprlock has one place for every screen, so the first
/// damaged one that is on decides. It measures in real pixels, upwards, from the middle of what the compositor uses.
fn place_lock_screen(store: &Store) -> Result<()> {
    let (mut x, mut y) = (0, 0);
    for s in screens() {
        let mut entry = store.kept(&s.name);
        entry.set("choice", Json::Str("beside".into()));
        let r = part_of(&entry, &s.name, s.size)?.rect;
        let middle = |from: i32, len: u32| f64::from(from) + f64::from(len) / 2.0;
        x = ((middle(r.x, r.w) - middle(s.used.x, s.used.w)) * s.scale).round() as i32;
        y = ((middle(s.used.y, s.used.h) - middle(r.y, r.h)) * s.scale).round() as i32;
        if (x, y) != (0, 0) {
            break;
        }
    }
    let own = fs::read_to_string(config_home().join("hypr/hyprlock.conf")).unwrap_or_else(|_| "lock_x".into());
    if (x, y) != (0, 0) && !own.contains("lock_x") && !own.contains("/hypr/hyprlock.conf") {
        eprintln!("osmund-screen-damage: you have your own lock screen settings (~/.config/hypr/hyprlock.conf), so it was not moved.");
        (x, y) = (0, 0);
    }
    write_whole(
        &config_home().join("osmund/lock-place.conf"),
        &format!("# Written by osmund-screen-damage: how far the lock screen is moved from the middle, in pixels.\n$lock_x = {x}\n$lock_y = {y}\n"),
    )
}

/// Keeps an entry (or nothing) for a screen, with the margins that follow from it, and applies it.
fn commit(mut store: Store, output: &str, entry: Option<Json>) -> Result<()> {
    let margins = match &entry {
        None => [0; 4],
        Some(e) => {
            let part = part_of(e, output, screen(output)?.size)?;
            if part.clamped {
                return too_little();
            }
            insets(&part)
        }
    };
    if margins == [0; 4] {
        store.monitors.remove(output);
    } else {
        let mut m = empty();
        for (e, px) in EDGES.iter().zip(margins) {
            m.set(e, Json::num(px));
        }
        let black = entry.as_ref().and_then(|e| e.get("mask_oled_black")).and_then(Json::as_bool).unwrap_or(true);
        m.set("blackout_mask", Json::Bool(black));
        store.monitors.set(output, m);
    }
    store.put(output, entry);
    store.save()?;
    if !safe_area_tool(&["sync".into()])? {
        return refuse("The screen's settings could not be written.");
    }
    // The lock screen after it: osmund-wm's monitor has its new size then
    let applied = apply(output, margins);
    place_lock_screen(&store)?;
    applied
}

// ---- the commands -----------------------------------------------------------------------------

fn token() -> Result<String> {
    let mut b = [0u8; 8];
    File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut b))
        .or_else(|e| refuse(format!("/dev/urandom: {e}")))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// A timer outside the shell's own unit, so it still runs when the shell is the thing that broke.
fn go_back_later(output: &str, token: &str, seconds: u32) -> Result<()> {
    let me = env::current_exe().or_else(|e| refuse(e.to_string()))?;
    let me = me.display().to_string();
    let back = [me.as_str(), "screen-damage", "back", output, "--if", token];
    let mut timer = Command::new("systemd-run");
    timer.args(["--user", "--quiet", "--collect", &format!("--on-active={seconds}s"), "--timer-property=AccuracySec=200ms"]);
    for k in ["HYPRLAND_INSTANCE_SIGNATURE", "XDG_RUNTIME_DIR", "XDG_CONFIG_HOME", "HOME", "PATH", "WAYLAND_DISPLAY", "OSMUND_SAFE_AREA_BIN"] {
        if let Ok(v) = env::var(k) {
            timer.arg(format!("--setenv={k}={v}"));
        }
    }
    let quiet = |c: &mut Command| {
        c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    };
    quiet(timer.args(back));
    if timer.status().is_ok_and(|s| s.success()) {
        return Ok(());
    }
    let mut waits = Command::new("setsid");
    quiet(waits.args(["/bin/sh", "-c", "sleep \"$1\"; shift; exec \"$@\"", "sh", &seconds.to_string()]).args(back));
    waits.spawn().map(|_| ()).or_else(|e| refuse(format!("No timer to go back with, so nothing was tried: {e}")))
}

fn try_marks(output: &str, width: &str, height: &str, raw: &str, seconds: u32) -> Result<()> {
    let (Ok(w), Ok(h)) = (width.parse::<u32>(), height.parse::<u32>()) else {
        return wrong("The size can't be read.");
    };
    let marks = match Json::parse(raw) {
        Ok(j @ Json::Obj(_)) if w > 0 && h > 0 && (3..=120).contains(&seconds) => j,
        _ => return wrong("Expected one entry of `displays`, a size, and 3 to 120 seconds."),
    };
    let mut marks = without(&marks, &OURS);
    marks.set("output", Json::Str(output.into()));
    if marks.get("marked_on").is_none() {
        let mut on = empty();
        on.set("width", Json::num(w));
        on.set("height", Json::num(h));
        marks.set("marked_on", on);
    }
    screen(output)?;
    let part = part_of(&marks, output, (w, h))?;
    if part.clamped {
        return too_little();
    }
    let mut store = Store::load()?;
    let mut entry = store.entry(output).cloned().unwrap_or_else(|| {
        let mut e = store.kept(output);
        e.set("only_trying", Json::Bool(true));
        e
    });
    let token = token()?;
    marks.set("until", Json::Num(format!("{:.3}", now() + f64::from(seconds))));
    marks.set("token", Json::Str(token.clone()));
    entry.set("trying", marks);
    store.put(output, Some(entry));
    if on_osmund_wm() {
        // It reads the file, and goes back by itself: no timer of ours needed
        store.save()?;
        // Older versions take the same words for something else, so what counts is that it says it is trying
        let tried = tell_osmund_wm(&format!("dispatch safearea try {output} {seconds}")).and_then(|()| {
            if osmund_wm_says(output, "trying") == Some(true) { Ok(()) } else { refuse("Trying marks needs a newer osmund-wm.") }
        });
        return tried.inspect_err(|_| {
            let _ = back(output, Some(&token));
        });
    }
    // Before the change: if that goes wrong, this still puts it right
    go_back_later(output, &token, seconds)?;
    store.save()?;
    apply(output, insets(&part)).inspect_err(|_| {
        let _ = back(output, Some(&token));
    })
}

fn keep(output: &str) -> Result<()> {
    let store = Store::load()?;
    let Some(trying) = store.entry(output).and_then(|e| e.get("trying")) else {
        return refuse("Nothing is being tried on this screen. Its time may be over.");
    };
    let mut entry = store.kept(output);
    for (k, v) in without(trying, &OURS).fields() {
        entry.set(k, v.clone());
    }
    if on_osmund_wm() {
        // First, because it refuses when the time is over or the screen is locked
        tell_osmund_wm(&format!("dispatch safearea keep {output}"))?;
    }
    commit(store, output, Some(entry))
}

fn back(output: &str, only_if: Option<&str>) -> Result<()> {
    if let Some(token) = only_if {
        let raw = Store::read()?;
        let going_on = raw.get("displays").map_or(&[][..], Json::items).iter().find(|d| is_for(d, output));
        if going_on.and_then(|d| d.get("trying")).and_then(|t| t.get("token")).and_then(Json::as_str) != Some(token) {
            return Ok(()); // an older timer: that try was kept, ended or replaced
        }
    }
    let mut store = Store::load()?;
    let kept = store.kept(output);
    let rest = store.entry(output).map(|e| without(e, &["trying"]));
    store.put(output, rest);
    store.save()?;
    apply(output, insets(&part_of(&kept, output, screen(output)?.size)?))
}

fn toggle(output: &str) -> Result<()> {
    let store = Store::load()?;
    let mut entry = store.kept(output);
    let margins = entry.get("insets").map_or(&[][..], Json::fields).iter().any(|(_, v)| v.as_f64().unwrap_or(0.0) > 0.0);
    if !margins && entry.get("dead_zones").map_or(&[][..], Json::items).is_empty() {
        return refuse(format!("Nothing is marked on {output}."));
    }
    // osmund-wm has a switch of its own, which the file doesn't know about
    let switched = if on_osmund_wm() { osmund_wm_says(output, "on") } else { None };
    let on = switched.or_else(|| entry.get("enabled").and_then(Json::as_bool)).unwrap_or(true);
    entry.set("enabled", Json::Bool(!on));
    commit(store, output, Some(entry))
}

fn show(output: Option<&str>, as_json: bool) -> Result<()> {
    let store = Store::load()?;
    let on_now = screens();
    let mut names: Vec<String> = match output {
        Some(o) => vec![o.into()],
        None => {
            let drawn = store.displays.iter().filter_map(|d| d.get("output").and_then(Json::as_str));
            drawn.chain(store.monitors.fields().iter().map(|(k, _)| k.as_str())).map(str::to_string).collect::<Vec<String>>()
        }
    };
    names.sort();
    names.dedup();
    let mut rows = Vec::new();
    for name in names {
        let kept = store.kept(&name);
        let trying = store.entry(&name).and_then(|e| e.get("trying")).cloned();
        let mut row = kept.clone();
        row.set("trying", trying.clone().unwrap_or(Json::Null));
        if let Some(s) = on_now.iter().find(|s| s.name == name) {
            let mut j = part_json(&part_of(trying.as_ref().unwrap_or(&kept), &name, s.size)?);
            j.set("width", Json::num(s.size.0));
            j.set("height", Json::num(s.size.1));
            row.set("now", j);
        }
        rows.push(row);
    }
    if as_json {
        println!("{}", text(&if output.is_some() { rows.remove(0) } else { Json::Arr(rows) }));
        return Ok(());
    }
    for r in &rows {
        let n = |j: &Json, k: &str| j.get(k).and_then(Json::as_f64).unwrap_or(0.0);
        let state = if r.get("enabled").and_then(Json::as_bool) == Some(false) { "off" } else { "on" };
        let marks = r.get("dead_zones").map_or(0, |z| z.items().len());
        let trying = if matches!(r.get("trying"), Some(Json::Obj(_))) { ", trying" } else { "" };
        let place = match r.get("now").and_then(|j| Some((j, j.get("rect")?))) {
            Some((j, p)) => format!("using {}x{} of {}x{}", n(p, "width"), n(p, "height"), n(j, "width"), n(j, "height")),
            None => "not connected".into(),
        };
        println!("{}: {state}, {marks} marks{trying}, {place}", r.get("output").and_then(Json::as_str).unwrap_or(""));
    }
    Ok(())
}

/// `part OUTPUT WIDTH HEIGHT < display-safe-areas.json`: only the calculation.
fn part(output: &str, w: &str, h: &str) -> Result<()> {
    let (Ok(w), Ok(h)) = (w.parse(), h.parse()) else { return wrong("The size can't be read.") };
    let raw = io::read_to_string(io::stdin()).or_else(|e| wrong(e.to_string()))?;
    let file = ScreenDamageFile::from_json(&raw).or_else(wrong)?;
    println!("{}", text(&part_json(&file.good_part(output, w, h, PartLimits::DESKTOP))));
    Ok(())
}

fn carry_out(args: &[String]) -> Result<()> {
    let as_json = args.iter().any(|a| a == "--json");
    let mut words: Vec<&str> = args.iter().map(String::as_str).filter(|a| *a != "--json").collect();
    let mut option = |name: &str| {
        let i = words.iter().position(|w| *w == name).filter(|i| i + 1 < words.len())?;
        let v = words.remove(i + 1);
        words.remove(i);
        Some(v)
    };
    let seconds = option("--seconds").unwrap_or("15").parse().or_else(|_| wrong("--seconds needs a number."))?;
    let only_if = option("--if");
    if let Some(o) = words.get(1).filter(|o| !is_valid_display_name(o)) {
        return wrong(format!("invalid display name: {o}"));
    }
    if let ["part", o, w, h] = words[..] {
        return part(o, w, h);
    }
    // One at a time: a timer and a person may come at the same moment
    let dir = config_home().join("osmund");
    let lock = fs::create_dir_all(&dir)
        .and_then(|()| OpenOptions::new().create(true).truncate(false).write(true).open(dir.join(".display-safe-areas.lock")))
        .or_else(|e| refuse(format!("{}: {e}", dir.display())))?;
    lock.lock().or_else(|e| refuse(e.to_string()))?;
    match words[..] {
        ["try", o, w, h, marks] => try_marks(o, w, h, marks, seconds),
        ["keep", o] => keep(o),
        ["back", o] => back(o, only_if),
        ["toggle", o] => toggle(o),
        ["toggle"] => {
            let all = screens();
            let Some(s) = all.iter().find(|s| s.focused).or(all.first()) else { return refuse("No screen was found.") };
            toggle(&s.name)
        }
        ["reset", o] => commit(Store::load()?, o, None),
        ["show"] => show(None, as_json),
        ["show", o] => show(Some(o), as_json),
        _ => wrong("osmund-screen-damage --help says how to use this."),
    }
}

pub fn run(args: &[String]) -> ExitCode {
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    match carry_out(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(Refused(words, code)) => {
            eprintln!("osmund-screen-damage: {words}");
            ExitCode::from(code)
        }
    }
}
