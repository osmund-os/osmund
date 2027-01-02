//! The whole program on a made-up phone: groups, speeds, a battery and a clock that is moved by hand.

use std::fs;
use std::path::{Path, PathBuf};

use osmund_battery::choices::{self, How};
use osmund_battery::places::Places;
use osmund_battery::processor::{self, Settings};
use osmund_battery::usage::Record;
use serde_json::Value;

const T: i64 = 1_798_790_400;

struct Phone {
    root: PathBuf,
    places: Places,
}

impl Phone {
    fn new(name: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("osmund-battery-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let places = Places::under(Some(&root));
        let p = Self { root, places };
        p.put("proc/sys/kernel/random/boot_id", "one\n");
        p.put("var/lib/osmund/x", "");
        p.put("run/osmund/buttons.json", "{\"screen_off\": false}");
        p.put("sys/class/power_supply/gauge/type", "Battery\n");
        p.put("sys/class/power_supply/gauge/charge_full", "5000000\n");
        p.battery("Charging", 5_000_000);
        for (policy, most, speeds) in [
            (0, 1803, "300000 1803000"),
            (4, 2253, "400000 1491000 1663000 2253000"),
            (6, 2802, "500000 1826000 2048000 2802000"),
        ] {
            let at = format!("sys/devices/system/cpu/cpufreq/policy{policy}");
            p.put(&format!("{at}/cpuinfo_max_freq"), &format!("{most}000\n"));
            p.put(&format!("{at}/scaling_max_freq"), &format!("{most}000\n"));
            p.put(&format!("{at}/scaling_available_frequencies"), speeds);
        }
        p.put(
            "sys/devices/system/cpu/cpufreq/schedutil/rate_limit_us",
            "750\n",
        );
        p
    }
    fn put(&self, at: &str, text: &str) {
        let file = self.root.join(at);
        fs::create_dir_all(file.parent().unwrap_or(Path::new("/"))).unwrap();
        fs::write(file, text).unwrap();
    }
    fn get(&self, at: &str) -> String {
        fs::read_to_string(self.root.join(at))
            .unwrap_or_default()
            .trim()
            .into()
    }
    fn battery(&self, status: &str, left: i64) {
        self.put("sys/class/power_supply/gauge/status", status);
        self.put("sys/class/power_supply/gauge/charge_now", &left.to_string());
    }
    /// Seconds of processor time each group has had
    fn used(&self, all: &[(&str, u64)]) {
        for (group, s) in all {
            self.put(
                &format!("sys/fs/cgroup/{group}/cpu.stat"),
                &format!("usage_usec {}\nuser_usec 1\n", s * 1_000_000),
            );
        }
    }
}

impl Drop for Phone {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn row<'a>(shown: &'a Value, id: &str) -> &'a Value {
    shown["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == id)
        .unwrap_or(&Value::Null)
}

const PHONE: &str = "system.slice/osmund-phone.service";

#[test]
fn time_goes_to_the_app_that_used_it() {
    let p = Phone::new("use");
    p.put(
        "usr/share/applications/firefox.desktop",
        "[Desktop Entry]\nName=Firefox\nExec=firefox\n",
    );
    let app = format!("{PHONE}/app-10");
    p.used(&[
        ("", 100),
        ("system.slice", 60),
        (PHONE, 50),
        (&app, 20),
        ("system.slice/tailscaled.service", 5),
        ("init.scope", 1),
        ("user.slice", 2),
    ]);
    p.put(
        "run/osmund-phone/apps.json",
        r#"{"apps":[{"id":10,"app":"org.mozilla.firefox"}]}"#,
    );
    let mut r = Record::default();
    r.add(&p.places, T, false);
    assert_eq!(
        row(&r.show(&p.places, T), "org.mozilla.firefox")["seconds"],
        0,
        "what was before the first look is not counted"
    );

    // Ten minutes with the screen on: 30 s of Firefox, 10 s of ours, 2 s of Tailscale, 3 s of a service that ended, 5 s of Linux
    p.used(&[
        ("", 150),
        ("system.slice", 105),
        (PHONE, 90),
        (&app, 50),
        ("system.slice/tailscaled.service", 7),
    ]);
    r.add(&p.places, T + 600, true);
    let s = r.show(&p.places, T + 600);
    for (id, seconds) in [
        ("org.mozilla.firefox", 30),
        ("screens", 10),
        ("tailscale", 2),
        ("system", 3),
        ("kernel", 5),
        ("remote", 0),
    ] {
        assert_eq!(
            row(&s, id)["seconds"].as_i64().unwrap_or(0),
            seconds,
            "{id}: {s}"
        );
    }
    let firefox = row(&s, "org.mozilla.firefox");
    assert_eq!(
        (
            firefox["name"].as_str(),
            firefox["share"].as_i64(),
            firefox["choice"].as_str()
        ),
        (Some("Firefox"), Some(60), Some("normal"))
    );
    assert_eq!(
        s["rows"][0]["id"], "org.mozilla.firefox",
        "the most used first"
    );

    // In the dark it runs 4 s more and closes. What it used is not lost, and not counted twice
    fs::remove_dir_all(p.root.join("sys/fs/cgroup").join(&app)).unwrap();
    p.put("run/osmund-phone/apps.json", r#"{"apps":[]}"#);
    p.put(
        "run/osmund-phone/apps-gone.json",
        r#"{"10":{"app":"org.mozilla.firefox","usec":54000000}}"#,
    );
    p.used(&[("", 155), ("system.slice", 110), (PHONE, 95)]);
    r.add(&p.places, T + 1200, false);
    r.add(&p.places, T + 1300, false);
    let s = r.show(&p.places, T + 1300);
    let firefox = row(&s, "org.mozilla.firefox");
    assert_eq!(
        (
            firefox["seconds"].as_i64(),
            firefox["dark_seconds"].as_i64()
        ),
        (Some(34), Some(4))
    );
    assert_eq!(row(&s, "screens")["seconds"], 11);
    assert_eq!(
        (s["lit_seconds"].as_i64(), s["dark_seconds"].as_i64()),
        (Some(700), Some(600))
    );

    // The session starts again: its count begins at nothing
    p.put("run/osmund-phone/apps-gone.json", "{}");
    p.used(&[("", 160), ("system.slice", 115), (PHONE, 5)]);
    r.add(&p.places, T + 1400, false);
    assert_eq!(row(&r.show(&p.places, T + 1400), "screens")["seconds"], 16);
}

#[test]
fn a_restart_of_the_phone_and_a_moved_clock_add_nothing() {
    let p = Phone::new("boot");
    p.used(&[("", 100), ("system.slice", 60), (PHONE, 50)]);
    let mut r = Record::default();
    r.add(&p.places, T, false);
    p.put("proc/sys/kernel/random/boot_id", "two\n");
    p.used(&[("", 900), ("system.slice", 600), (PHONE, 500)]);
    r.add(&p.places, T + 60, false);
    r.add(&p.places, T - 90 * 86400, false);
    r.add(&p.places, T + 120, false);
    let s = r.show(&p.places, T + 120);
    assert_eq!(s["rows"].as_array().unwrap().len(), 0, "{s}");
    assert!(s["since"].is_null());
}

#[test]
fn only_what_the_battery_gave_counts_and_a_day_is_shown() {
    let p = Phone::new("battery");
    p.battery("Discharging", 5_000_000);
    let mut r = Record::default();
    r.add(&p.places, T, true);
    p.battery("Discharging", 4_750_000);
    r.add(&p.places, T + 1800, false);
    // Charging says nothing about what was used
    p.battery("Charging", 4_900_000);
    r.add(&p.places, T + 3600, false);
    let s = r.show(&p.places, T + 3600);
    assert_eq!(s["dark_rate"], 100, "5% in half an hour is 10.0% an hour");
    assert!(s["lit_rate"].is_null(), "{s}");
    for h in 1..80 {
        r.add(&p.places, T + 3600 * h, false);
    }
    assert!(r.hours.len() <= 49, "{}", r.hours.len());
    assert!(
        r.show(&p.places, T + 3600 * 79)["dark_rate"].is_null(),
        "older than a day"
    );
}

#[test]
fn a_choice_is_kept_and_a_bad_one_refused() {
    let p = Phone::new("choice");
    p.put(
        "home/.config/osmund/app-battery.json",
        r#"{"x":"on","old":"what"}"#,
    );
    choices::choose(&p.places, "t3-code", How::Frozen).unwrap();
    let all = choices::read(&p.places);
    assert_eq!(
        (all.get("x"), all.get("t3-code"), all.get("old")),
        (Some(&How::On), Some(&How::Frozen), None)
    );
    choices::choose(&p.places, "x", How::Normal).unwrap();
    assert_eq!(choices::read(&p.places).len(), 1);
    for bad in ["", "../x", "a\nb", "a\"b"] {
        assert!(choices::choose(&p.places, bad, How::On).is_err(), "{bad:?}");
    }
    let r = Record::default();
    assert_eq!(
        row(&r.show(&p.places, T), "t3-code")["choice"],
        "frozen",
        "one with a choice is listed"
    );
}

#[test]
fn the_processor_is_slowed_and_put_back() {
    let p = Phone::new("speed");
    let speed = |n: u32| {
        p.get(&format!(
            "sys/devices/system/cpu/cpufreq/policy{n}/scaling_max_freq"
        ))
    };
    let rate = || p.get("sys/devices/system/cpu/cpufreq/schedutil/rate_limit_us");
    let shipped = fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../rootfs-overlay/etc/osmund/mobile/battery.conf"
    ))
    .unwrap();
    let set = Settings::read(&shipped);
    assert_eq!(
        set,
        Settings {
            fastest: Some(75),
            steady: Some(10_000),
            screen: None
        }
    );
    // The kernel keeps it cool just now: that must not become the limit for ever
    p.put(
        "sys/devices/system/cpu/cpufreq/policy6/scaling_max_freq",
        "1826000",
    );
    processor::dark(&p.places, &set);
    assert_eq!(
        (speed(0), speed(4), speed(6), rate()),
        (
            "1803000".into(),
            "1663000".into(),
            "2048000".into(),
            "10000".into()
        )
    );
    processor::dark(&p.places, &set);
    processor::light(&p.places);
    assert_eq!(
        (speed(4), speed(6), rate()),
        ("2253000".into(), "2802000".into(), "750".into())
    );
    assert!(!p.root.join("run/osmund/processor-was.json").exists());
    // Without the file nothing changes
    processor::dark(&p.places, &Settings::read(""));
    assert_eq!((speed(6), rate()), ("2802000".into(), "750".into()));
    // Silly numbers don't count
    assert_eq!(
        Settings::read("dark_fastest = 5\ndark_steady = 9999999\nscreen_off = 7\nscreen = off"),
        Settings::default()
    );
    assert_eq!(
        Settings::read("screen = off # really\nscreen_off = 1").screen,
        Some(1)
    );
    assert_eq!(
        Settings::read("screen = black\nscreen_off = 1").screen,
        None
    );
}

#[test]
fn the_service_follows_the_screen() {
    let p = Phone::new("serve");
    p.put("etc/osmund/mobile/battery.conf", "dark_fastest = 75\n");
    p.put("run/osmund-phone/apps.json", r#"{"apps":[]}"#);
    p.used(&[("", 100), ("system.slice", 60), (PHONE, 50)]);
    let run = |word: &str| {
        let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_osmund-battery"));
        c.arg(word).env("OSMUND_BATTERY_ROOT", &p.root);
        c
    };
    let mut service = run("serve").spawn().unwrap();
    let speed = || p.get("sys/devices/system/cpu/cpufreq/policy6/scaling_max_freq");
    let until = |what: &str| {
        for _ in 0..200 {
            if speed() == what {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        false
    };
    for _ in 0..200 {
        if p.root.join("run/osmund/battery-use.json").exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    p.put("run/osmund/buttons.json", "{\"screen_off\": true}");
    let (slowed, _) = (
        until("2048000"),
        p.put("run/osmund/buttons.json", "{\"screen_off\": false}"),
    );
    let back = until("2802000");
    p.put("run/osmund/buttons.json", "{\"screen_off\": true}");
    let again = until("2048000");
    // It is stopped in the dark: what systemd runs after it puts the speed back
    service.kill().unwrap();
    service.wait().unwrap();
    assert!(slowed && back && again);
    assert!(run("light").status().unwrap().success());
    assert_eq!(speed(), "2802000");
    let shown = run("use").output().unwrap();
    let shown: Value = serde_json::from_slice(&shown.stdout).unwrap();
    assert_eq!(shown["ok"], true);
}
