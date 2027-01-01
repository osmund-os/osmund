//! `osmund-screen-damage` as people run it: the real program and the real `osmund-display-safe-area`, with a stand-in
//! for Hyprland that remembers what was reserved.

use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use osmund_core::json::Json;

const HYPRCTL: &str = r#"#!/bin/sh
# reserved: left top right bottom; the bar takes 24 at the top
r=$(cat "$FAKE_STATE" 2>/dev/null || echo "0 24 0 0")
case "$1" in
  keyword)
    case "$3" in *addreserved*)
      if [ ! -e "$FAKE_STATE.deaf" ]; then
        echo "$3" | { IFS=, read -r _ _ t b l r; echo "$l $((t + 24)) $r $b" > "$FAKE_STATE"; }
      fi ;;
    esac
    echo ok ;;
  *)
    set -- $r
    echo "[{\"name\":\"eDP-1\",\"description\":\"BOE\",\"focused\":true,\"width\":1920,\"height\":1200,\"scale\":1.25,\"transform\":0,\"x\":0,\"y\":0,\"refreshRate\":60,\"reserved\":[$1,$2,$3,$4]}]" ;;
esac
"#;

struct Home(PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Home {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("osmund-damage-{name}-{}", std::process::id()));
        fs::create_dir_all(dir.join("bin")).unwrap();
        // No user session in a test: the timer has to fall back to waiting by itself
        for (file, body) in [("hyprctl", HYPRCTL), ("systemd-run", "#!/bin/sh\nexit 1\n")] {
            let p = dir.join("bin").join(file);
            fs::write(&p, body).unwrap();
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        }
        Self(dir)
    }

    fn run(&self, args: &[&str]) -> Output {
        self.run_on("x", args)
    }

    fn run_on(&self, compositor: &str, args: &[&str]) -> Output {
        let tool = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../overlay/usr/local/bin/osmund-display-safe-area");
        Command::new(env!("CARGO_BIN_EXE_osmund-linux"))
            .arg("screen-damage")
            .args(args)
            .env_clear()
            .env("PATH", format!("{}:/usr/bin:/bin", self.0.join("bin").display()))
            .env("HOME", &self.0)
            .env("XDG_CONFIG_HOME", &self.0)
            .env("XDG_RUNTIME_DIR", &self.0)
            .env("HYPRLAND_INSTANCE_SIGNATURE", compositor)
            .env("FAKE_STATE", self.0.join("state"))
            .env("OSMUND_SAFE_AREA_BIN", tool)
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .output()
            .unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        let o = self.run(args);
        assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    }

    fn refused(&self, args: &[&str], code: i32) -> String {
        let o = self.run(args);
        let words = String::from_utf8(o.stderr).unwrap();
        assert_eq!(o.status.code(), Some(code), "{args:?}: {words}");
        words
    }

    fn left(&self) -> u32 {
        let s = fs::read_to_string(self.0.join("state")).unwrap_or_default();
        s.split(' ').next().and_then(|v| v.parse().ok()).unwrap_or(0)
    }

    fn store(&self) -> Json {
        Json::parse(&self.read("osmund/display-safe-areas.json")).unwrap()
    }

    fn read(&self, file: &str) -> String {
        fs::read_to_string(self.0.join(file)).unwrap()
    }
}

fn strip(width: u32) -> String {
    format!(r#"{{"dead_zones":[{{"x":0,"y":0,"width":{width},"height":960}}]}}"#)
}

fn at<'a>(j: &'a Json, path: &[&str]) -> Option<&'a Json> {
    path.iter().try_fold(j, |j, k| match k.parse::<usize>() {
        Ok(i) => j.items().get(i),
        Err(_) => j.get(k),
    })
}

fn number(j: &Json, path: &[&str]) -> Option<f64> {
    at(j, path).and_then(Json::as_f64)
}

#[test]
fn what_is_tried_ends_by_itself_and_never_counts_as_kept() {
    let h = Home::new("try");
    h.ok(&["try", "eDP-1", "1536", "960", &strip(150), "--seconds", "3"]);
    assert_eq!(h.left(), 150);
    let s = h.store();
    assert!(s.get("monitors").unwrap().fields().is_empty());
    assert!(number(&s, &["displays", "0", "trying", "until"]).is_some());
    let begun = Instant::now();
    while h.left() != 0 && begun.elapsed() < Duration::from_secs(40) {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(h.left(), 0);
    assert!(begun.elapsed() > Duration::from_secs(1), "not at once");
    h.refused(&["keep", "eDP-1"], 1);
}

#[test]
fn keep_toggle_reset_and_what_other_programs_wrote() {
    let h = Home::new("keep");
    fs::create_dir(h.0.join("osmund")).unwrap();
    let theirs = r#"{"version":1,"theirs":7,"monitors":{"DP-3":{"left":9}},"displays":[{"output":"eDP-1","note":"keep me","insets":{}}]}"#;
    fs::write(h.0.join("osmund/display-safe-areas.json"), theirs).unwrap();

    h.ok(&["try", "eDP-1", "1536", "960", &strip(150), "--seconds", "60"]);
    h.ok(&["keep", "eDP-1"]);
    let s = h.store();
    assert_eq!(number(&s, &["theirs"]), Some(7.0));
    assert_eq!(number(&s, &["monitors", "DP-3", "left"]), Some(9.0));
    assert_eq!(number(&s, &["monitors", "eDP-1", "left"]), Some(150.0));
    assert_eq!(at(&s, &["displays", "0", "note"]).and_then(Json::as_str), Some("keep me"));
    assert!(at(&s, &["displays", "0", "trying"]).is_none() && at(&s, &["displays", "0", "token"]).is_none());
    assert!(h.read("hypr/monitors.conf").contains("addreserved, 0, 0, 150, 0"));
    // 75 logical pixels to the right of the middle, in real pixels at 1.25x
    assert!(h.read("osmund/lock-place.conf").contains("$lock_x = 94\n$lock_y = 0\n"));

    h.ok(&["toggle"]);
    assert_eq!(h.left(), 0);
    assert_eq!(at(&h.store(), &["displays", "0", "enabled"]).and_then(Json::as_bool), Some(false));
    assert!(h.read("osmund/lock-place.conf").contains("$lock_x = 0\n"));
    h.ok(&["toggle", "eDP-1"]);
    assert_eq!(h.left(), 150);

    // Trying something else, and back: to what was kept
    h.ok(&["try", "eDP-1", "1536", "960", &strip(300), "--seconds", "60"]);
    assert_eq!(h.left(), 300);
    h.ok(&["back", "eDP-1", "--if", "an older timer"]);
    assert_eq!(h.left(), 300);
    h.ok(&["back", "eDP-1"]);
    assert_eq!(h.left(), 150);

    h.ok(&["reset", "eDP-1"]);
    let s = h.store();
    assert_eq!((h.left(), s.get("displays").unwrap().items().len()), (0, 0));
    assert!(number(&s, &["monitors", "eDP-1", "left"]).is_none() && number(&s, &["monitors", "DP-3", "left"]).is_some());
}

#[test]
fn it_says_so_when_nothing_happened() {
    let h = Home::new("no");
    assert!(h.refused(&["try", "eDP-1", "1536", "960", &strip(1400)], 3).contains("clamped"));
    h.refused(&["try", "HDMI-9", "1536", "960", &strip(150)], 1);
    h.refused(&["toggle", "eDP-1"], 1);
    for bad in [["try", "eDP-1", "x", "960", "{}"], ["try", "eDP-1", "1536", "960", "[]"], ["try", "../x", "1536", "960", "{}"]] {
        h.refused(&bad, 2);
    }
    h.refused(&["nonsense"], 2);
    fs::write(h.0.join("state.deaf"), "").unwrap(); // Hyprland says ok and does nothing
    h.refused(&["try", "eDP-1", "1536", "960", &strip(150)], 1);
    assert!(h.store().get("displays").unwrap().items().is_empty());
    // A damaged file is never written over
    fs::write(h.0.join("osmund/display-safe-areas.json"), "{ half").unwrap();
    h.refused(&["keep", "eDP-1"], 1);
    assert_eq!(h.read("osmund/display-safe-areas.json"), "{ half");
}

#[test]
fn a_mark_in_the_middle_costs_nothing_and_says_which_rectangles_belong_together() {
    let h = Home::new("middle");
    let marks = r#"{"dead_zones":[{"x":700,"y":400,"width":100,"height":100},{"x":800,"y":400,"width":60,"height":60}]}"#;
    h.ok(&["try", "eDP-1", "1536", "960", marks, "--seconds", "60"]);
    h.ok(&["keep", "eDP-1"]);
    assert_eq!(h.left(), 0);
    let s = Json::parse(&h.ok(&["show", "eDP-1", "--json"])).unwrap();
    assert_eq!(number(&s, &["now", "rect", "width"]), Some(1536.0));
    assert_eq!(number(&s, &["now", "kept", "0", "piece"]), number(&s, &["now", "kept", "1", "piece"]));
    assert_eq!(number(&s, &["now", "kept", "0", "round", "width"]), Some(160.0));
    // The password box does move clear of it
    assert!(!h.read("osmund/lock-place.conf").contains("$lock_x = 0\n$lock_y = 0\n"));
    assert!(h.ok(&["show"]).starts_with("eDP-1: on, 2 marks, using 1536x960"));
}

/// Stands in for osmund-wm: writes down what it is told, and answers as `answer` says.
fn osmund_wm(h: &Home, answer: fn(&str) -> &'static str) -> Arc<Mutex<Vec<String>>> {
    let dir = h.0.join("hypr/osmund_wm_1");
    fs::create_dir_all(&dir).unwrap();
    let door = UnixListener::bind(dir.join(".socket.sock")).unwrap();
    let told = Arc::new(Mutex::new(Vec::new()));
    let list = Arc::clone(&told);
    std::thread::spawn(move || {
        for mut c in door.incoming().flatten() {
            let mut b = [0; 256];
            let n = c.read(&mut b).unwrap_or(0);
            let what = String::from_utf8_lossy(&b[..n]).into_owned();
            let _ = c.write_all(answer(&what).as_bytes());
            if what != "j/safeareas" {
                list.lock().unwrap().push(what);
            }
        }
    });
    // A strip of 150 is cut off already: the monitor is smaller than the screen
    let screens = r#"[{"name":"eDP-1","focused":true,"width":1732,"height":1200,"scale":1.25,"transform":0,"reserved":[0,0,0,0],"panel":{"width":1536,"height":960},"goodPart":{"x":150,"y":0,"width":1386,"height":960}}]"#;
    fs::write(h.0.join("bin/hyprctl"), format!("#!/bin/sh\n[ \"$*\" = \"-j monitors\" ] && echo '{screens}'\n")).unwrap();
    told
}

const TRYING: &str = r#"{"monitors":[{"monitor":"eDP-1","on":true,"trying":true}]}"#;

#[test]
fn osmund_wm_tries_and_goes_back_itself() {
    let h = Home::new("wm");
    let told = osmund_wm(&h, |what| if what == "j/safeareas" { TRYING } else { "ok" });
    let run = |args: &[&str]| {
        let o = h.run_on("osmund_wm_1", args);
        assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
        std::mem::take(&mut *told.lock().unwrap())
    };
    assert_eq!(run(&["try", "eDP-1", "1536", "960", &strip(150), "--seconds", "20"]), ["dispatch safearea try eDP-1 20"]);
    let end = ["dispatch safearea back eDP-1", "reload_safe_areas"];
    assert_eq!(run(&["keep", "eDP-1"]), ["dispatch safearea keep eDP-1", end[0], end[1]]);
    // Of the whole screen, not of what is left of it
    assert_eq!(number(&h.store(), &["monitors", "eDP-1", "left"]), Some(150.0));
    // And the lock screen is in the middle of that monitor already
    assert!(h.read("osmund/lock-place.conf").contains("$lock_x = 0\n$lock_y = 0\n"));
    assert_eq!(run(&["toggle"]), end);
    assert_eq!(run(&["reset", "eDP-1"]), end);
}

#[test]
fn osmund_wm_says_no() {
    let locked = Home::new("locked");
    osmund_wm(&locked, |what| if what.contains("try") { "err: not while locked" } else { "ok" });
    let older = Home::new("older");
    osmund_wm(&older, |what| if what == "j/safeareas" { r#"{"monitors":[]}"# } else { "ok" });
    for (h, words) in [(&locked, "locked"), (&older, "newer osmund-wm")] {
        let o = h.run_on("osmund_wm_1", &["try", "eDP-1", "1536", "960", &strip(150)]);
        let said = String::from_utf8(o.stderr).unwrap();
        assert!(o.status.code() == Some(1) && said.contains(words), "{said}");
        assert!(h.store().get("displays").unwrap().items().is_empty(), "nothing is left behind");
    }
}
