//! The real command and watcher, with a stand-in for what plays sound.

use std::fs;
use std::io::Write;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

struct Phone {
    root: PathBuf,
    watch: Option<Child>,
}

fn wall() -> i64 {
    let t = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    i64::try_from(t.as_millis()).unwrap()
}

impl Phone {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("osmund-clock-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for d in ["home", "run", "bin", "etc"] {
            fs::create_dir_all(root.join(d)).unwrap();
        }
        // Both write down what they were asked. wpctl has a speaker at 20%, muted
        let tool = |name: &str, text: &str| {
            let p = root.join("bin").join(name);
            fs::write(&p, format!("#!/bin/sh\n{text}\n")).unwrap();
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        };
        let log = root.join("sound.log");
        tool("player", &format!("echo \"play $*\" >> {}", log.display()));
        tool(
            "wpctl",
            &format!(
                "cd {}; [ \"$1\" = get-volume ] && {{ echo \"Volume: $(cat level) $(cat mute)\"; exit; }}\n\
                 echo \"$*\" >> {}\n[ \"$1\" = set-volume ] && echo \"$3\" > level\n\
                 case \"$1$3\" in set-mute1) echo '[MUTED]' > mute ;; set-mute0) : > mute ;; esac",
                root.display(),
                log.display()
            ),
        );
        fs::write(root.join("level"), "0.20").unwrap();
        fs::write(root.join("mute"), "[MUTED]").unwrap();
        let p = Self { root, watch: None };
        p.zone("Europe/London");
        p
    }
    fn zone(&self, name: &str) {
        let fresh = self.root.join("etc/new");
        symlink(format!("/usr/share/zoneinfo/{name}"), &fresh).unwrap();
        fs::rename(fresh, self.root.join("etc/localtime")).unwrap();
    }
    fn command(&self) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_osmund-clock"));
        c.env_clear()
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.root.join("bin").display()),
            )
            .env("HOME", self.root.join("home"))
            .env("XDG_RUNTIME_DIR", self.root.join("run"))
            .env("OSMUND_LOCALTIME", self.root.join("etc/localtime"))
            .env("OSMUND_CLOCK_PLAYER", self.root.join("bin/player"));
        c
    }
    fn start(&mut self) {
        self.watch = Some(self.command().arg("watch").spawn().unwrap());
        self.until("the watcher", |p| p.state().is_object());
    }
    fn kill(&mut self) {
        if let Some(mut w) = self.watch.take() {
            w.kill().unwrap();
            w.wait().unwrap();
        }
    }
    fn ask(&self, q: &Value) -> Value {
        let mut c = self
            .command()
            .arg("ask")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        writeln!(c.stdin.take().unwrap(), "{q}").unwrap();
        serde_json::from_slice(&c.wait_with_output().unwrap().stdout).unwrap()
    }
    fn state(&self) -> Value {
        fs::read(self.root.join("run/clock.json"))
            .ok()
            .and_then(|t| serde_json::from_slice(&t).ok())
            .unwrap_or(Value::Null)
    }
    fn sounds(&self) -> String {
        fs::read_to_string(self.root.join("sound.log")).unwrap_or_default()
    }
    fn until(&self, what: &str, ready: impl Fn(&Self) -> bool) {
        let from = Instant::now();
        while !ready(self) {
            assert!(
                from.elapsed() < Duration::from_secs(20),
                "waited for {what}: {}",
                self.state()
            );
            sleep(Duration::from_millis(10));
        }
    }
    fn stored(&self) -> PathBuf {
        self.root.join("home/.local/share/osmund/clock.json")
    }
    fn kept(&self) -> Value {
        serde_json::from_slice(&fs::read(self.stored()).unwrap()).unwrap()
    }
    fn change(&self, by: impl Fn(&mut Value)) {
        let mut v = self.kept();
        by(&mut v);
        fs::write(self.stored(), v.to_string()).unwrap();
    }
}

impl Drop for Phone {
    fn drop(&mut self) {
        self.kill();
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn mode(p: &Path) -> u32 {
    fs::metadata(p).unwrap().permissions().mode() & 0o777
}

#[test]
fn a_timer_rings_on_the_second_and_the_speaker_is_put_back() {
    let mut p = Phone::new("timer");
    p.start();
    let asked = wall();
    let r = p.ask(&json!({"cmd": "timer-add", "seconds": 2, "label": "Egg", "at": asked}));
    assert_eq!(r["ok"], true, "{r}");
    p.ask(&json!({"cmd": "timer-add", "seconds": 90, "label": "Rice"}));
    p.until("the time for the root helper", |p| {
        let next = fs::read_to_string(p.root.join("run/clock-next")).unwrap_or_default();
        next.trim() == ((asked + 2000) / 1000).to_string()
    });
    p.until("the ring", |p| p.state()["rings"][0]["label"] == "Egg");
    p.until("the ring in the store", |p| !p.kept()["rings"][0].is_null());
    let late = p.kept()["rings"][0]["began"]["wall"].as_i64().unwrap() - asked - 2000;
    assert!((-5..300).contains(&late), "{late} ms late");
    assert_eq!(p.state()["timers"][1]["state"], "running");
    // Media is muted at 20%: the speaker comes up for this, and goes back after
    p.until("the sound", |p| {
        p.sounds()
            .contains("play --media-role Alarm --volume=1.000")
    });
    assert!(p.sounds().contains("set-mute @DEFAULT_AUDIO_SINK@ 0"));
    assert_eq!(mode(&p.stored()), 0o600);
    assert_eq!(mode(&p.root.join("run/clock.json")), 0o600);
    p.ask(&json!({"cmd": "stop", "kind": "timer", "id": 1}));
    p.until("quiet", |p| {
        p.sounds()
            .trim_end()
            .ends_with("set-mute @DEFAULT_AUDIO_SINK@ 1")
    });
    assert!(p.sounds().contains("set-volume @DEFAULT_AUDIO_SINK@ 0.200"));
    p.until("its full length again", |p| {
        p.state()["timers"][0]["state"] == "ready"
    });
}

#[test]
fn it_goes_on_after_the_watcher_is_killed() {
    let mut p = Phone::new("killed");
    p.start();
    p.ask(&json!({"cmd": "stopwatch-start", "at": wall() - 100}));
    p.ask(&json!({"cmd": "stopwatch-lap"}));
    p.ask(&json!({"cmd": "timer-add", "seconds": 1}));
    p.ask(&json!({"cmd": "alarm-save", "hour": 7, "minute": 0, "days": [1, 2], "sound": "bells"}));
    p.until("the alarm", |p| p.state()["alarms"][0]["hour"] == 7);
    let since = p.state()["stopwatch"]["since"].as_i64().unwrap();
    p.kill();
    sleep(Duration::from_millis(1200));
    p.start();
    p.until("the late ring", |p| {
        p.state()["rings"][0]["kind"] == "timer"
    });
    let s = p.state();
    assert!(
        (s["stopwatch"]["since"].as_i64().unwrap() - since).abs() < 60,
        "{s}"
    );
    assert_eq!(s["stopwatch"]["laps"].as_array().unwrap().len(), 1);
    // Killed as it rings: it rings again, and the speaker is still put back in the end
    p.kill();
    p.start();
    p.until("the ring again", |p| {
        p.state()["rings"][0]["kind"] == "timer"
    });
    p.ask(&json!({"cmd": "stop", "kind": "timer", "id": p.state()["rings"][0]["id"]}));
    p.until("quiet", |p| {
        p.sounds()
            .trim_end()
            .ends_with("set-mute @DEFAULT_AUDIO_SINK@ 1")
    });
    // Only one may watch
    let second = p
        .command()
        .arg("watch")
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(!second.success());
}

#[test]
fn an_alarm_from_long_ago_is_missed_and_said_once() {
    let mut p = Phone::new("missed");
    p.ask(&json!({"cmd": "alarm-save", "hour": 7, "minute": 0, "days": [1, 2, 3, 4, 5, 6, 7], "label": "Up"}));
    p.change(|v| v["alarms"][0]["since"] = json!(wall() - 26 * 3_600_000));
    p.start();
    p.until("the missed one", |p| {
        !p.state()["missed"][0].is_null() || !p.state()["rings"][0].is_null()
    });
    // Unless this runs just after seven
    if p.state()["rings"][0].is_null() {
        assert_eq!(p.state()["missed"].as_array().unwrap().len(), 1);
        assert_eq!(p.state()["missed"][0]["label"], "Up");
        assert_eq!(p.sounds(), "");
    }
    p.ask(&json!({"cmd": "missed-seen"}));
    p.until("none", |p| {
        p.state()["missed"].as_array().unwrap().is_empty()
    });
}

#[test]
fn a_call_gets_one_note_and_the_ring_after_it() {
    let mut p = Phone::new("call");
    p.start();
    let call = p.root.join("run/telephony.json");
    fs::write(&call, r#"{"call": {"id": "1", "state": "active"}}"#).unwrap();
    p.ask(&json!({"cmd": "timer-add", "seconds": 1}));
    p.until("the note", |p| p.sounds().contains("clock-soft.wav"));
    sleep(Duration::from_millis(2500));
    assert_eq!(p.sounds().lines().count(), 1, "{}", p.sounds());
    fs::write(&call, r#"{"call": null}"#).unwrap();
    p.until("the ring", |p| p.sounds().contains("clock-timer.wav"));
}

#[test]
fn a_new_time_zone_moves_the_alarms_at_once() {
    let mut p = Phone::new("zone");
    p.ask(&json!({"cmd": "alarm-save", "time": "07:00", "days": [1, 2, 3, 4, 5, 6, 7]}));
    p.ask(&json!({"cmd": "city-add", "zone": "Asia/Kolkata"}));
    p.start();
    let london = p.state()["next"]["at"].as_i64().unwrap();
    p.zone("Asia/Tokyo");
    p.until("Tokyo", |p| p.state()["city"] == "Tokyo");
    let s = p.state();
    assert_eq!(
        (&s["next"]["time"], &s["offset"]),
        (&json!("07:00"), &json!(32_400))
    );
    assert_ne!(s["next"]["at"], london);
    assert_eq!(s["cities"][0]["offset"], 19_800);
    assert!(s["missed"].as_array().unwrap().is_empty());
}

#[test]
fn a_full_disk_does_not_keep_it_ringing() {
    let mut p = Phone::new("full");
    p.start();
    p.ask(&json!({"cmd": "timer-add", "seconds": 1}));
    // Nothing new can be written beside the store
    fs::create_dir(p.stored().with_extension("new")).unwrap();
    p.until("the ring", |p| p.state()["rings"][0]["id"] == 1);
    assert_eq!(
        p.ask(&json!({"cmd": "stop", "kind": "timer", "id": 1}))["ok"],
        true
    );
    p.until("quiet", |p| {
        p.state()["rings"].as_array().unwrap().is_empty()
    });
    sleep(Duration::from_millis(1500));
    assert!(p.state()["rings"].as_array().unwrap().is_empty());
    let r = p.ask(&json!({"cmd": "timer-add", "seconds": 5}));
    assert!(r["error"].as_str().unwrap().contains("full"));
}

#[test]
fn a_damaged_file_is_kept_and_the_clock_works() {
    let p = Phone::new("damaged");
    fs::create_dir_all(p.stored().parent().unwrap()).unwrap();
    fs::write(p.stored(), "{\"alarms\": [").unwrap();
    assert_eq!(
        p.ask(&json!({"cmd": "alarm-save", "time": "06:15"}))["ok"],
        true
    );
    assert!(p.stored().with_extension("damaged").exists());
}

#[test]
fn requests_that_make_no_sense() {
    let p = Phone::new("bad");
    for q in [
        json!({"cmd": "alarm-save", "hour": 24, "minute": 0}),
        json!({"cmd": "alarm-save", "time": "seven"}),
        json!({"cmd": "alarm-save", "time": "07:00", "sound": "../../etc/passwd"}),
        json!({"cmd": "alarm-set", "id": 9, "on": true}),
        json!({"cmd": "city-add", "zone": "../../etc/passwd"}),
        json!({"cmd": "timer-add", "seconds": -1}),
        json!({"cmd": "sound-try", "sound": "x"}),
        json!({"cmd": "watch"}),
        json!("nothing"),
    ] {
        let r = p.ask(&q);
        assert_eq!(r["ok"], false, "{q}");
        assert!(r["error"].is_string());
    }
}

#[test]
fn the_hardware_clock() {
    let p = Phone::new("rtc");
    let (wake, next) = (p.root.join("wakealarm"), p.root.join("next"));
    let arm = || {
        p.command()
            .arg("arm-rtc")
            .env("OSMUND_RTC_WAKE", &wake)
            .env("OSMUND_CLOCK_NEXT", &next)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success()
    };
    assert!(!arm(), "no such clock");
    fs::write(&wake, "").unwrap();
    fs::write(&next, format!("{}\n", wall() / 1000 + 600)).unwrap();
    assert!(arm());
    let ahead: i64 = fs::read_to_string(&wake)
        .unwrap()
        .trim_start_matches('+')
        .parse()
        .unwrap();
    assert!((575..=580).contains(&ahead));
    fs::write(&next, "0\n").unwrap();
    assert!(arm());
    assert_eq!(fs::read_to_string(&wake).unwrap(), "0");
}

#[test]
fn one_more_minute_does_not_change_the_timer() {
    let p = Phone::new("more");
    p.ask(&json!({"cmd": "timer-add", "seconds": 60}));
    p.ask(&json!({"cmd": "timer-more", "id": 1}));
    p.ask(&json!({"cmd": "timer-pause", "id": 1}));
    let t = p.ask(&json!({"cmd": "status"}))["timers"][0].clone();
    assert_eq!(
        (&t["length"], &t["state"]),
        (&json!(60_000), &json!("paused"))
    );
    assert!(t["left"].as_i64().unwrap() > 110_000);
    p.ask(&json!({"cmd": "timer-reset", "id": 1}));
    let t = p.ask(&json!({"cmd": "status"}))["timers"][0].clone();
    assert_eq!((&t["left"], &t["state"]), (&json!(60_000), &json!("ready")));
}

#[test]
fn a_reminder_rings_once_and_can_be_put_off() {
    let mut p = Phone::new("reminder");
    p.start();
    let soon = wall() + 1500;
    let list = |at: i64| {
        json!({"cmd": "reminders", "list": [
            {"key": "a", "at": at, "label": "Dentist, 14:30"},
            {"key": "b", "at": at + 86_400_000, "label": "Later"},
            {"key": "old", "at": 1000, "label": "Long ago"},
        ]})
    };
    assert_eq!(p.ask(&list(soon))["count"], 2);
    p.until("it rings", |p| p.state()["rings"][0]["kind"] == "reminder");
    let ring = p.state()["rings"][0].clone();
    assert_eq!(
        (&ring["label"], &ring["snooze"]),
        (&json!("Dentist, 14:30"), &json!(10))
    );
    // The same list again neither stops it nor makes another
    p.ask(&list(soon));
    assert_eq!(p.state()["rings"].as_array().unwrap().len(), 1);
    p.ask(&json!({"cmd": "snooze", "kind": "reminder", "id": ring["id"]}));
    p.until("it is put off", |p| p.state()["rings"] == json!([]));
    // Put off, it outlives a list without it
    p.ask(&json!({"cmd": "reminders", "list": []}));
    let kept = p.kept();
    assert_eq!(kept["reminders"].as_array().unwrap().len(), 1);
    assert!(kept["reminders"][0]["snoozed"].is_object());
}
