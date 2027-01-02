//! The service as the shell uses it, with a Flea that the test plays itself, so that answers can come late
//! and in the wrong order. With OSMUND_FLEA_TEST naming a real Flea, that one is used for the rest.
//! Everything happens in a folder of the test's own.

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

struct Page {
    child: Child,
    said: Receiver<Value>,
    dir: tempfile::TempDir,
}

fn lines(from: impl std::io::Read + Send + 'static) -> Receiver<Value> {
    let (to, said) = channel();
    std::thread::spawn(move || {
        for l in BufReader::new(from).lines().map_while(Result::ok) {
            let _ = to.send(serde_json::from_str(&l).unwrap());
        }
    });
    said
}

impl Page {
    fn new(flea: &str, dir: tempfile::TempDir) -> Self {
        let home = dir.path().join("home");
        for f in [
            "home/Downloads",
            "home/Pictures",
            "run",
            "root/proc/self",
            "root/sys/class/block",
            "none",
        ] {
            fs::create_dir_all(dir.path().join(f)).unwrap();
        }
        let mut child = Command::new(env!("CARGO_BIN_EXE_osmund-files"))
            .args(["serve", "test"])
            .env_clear()
            .env("HOME", &home)
            .env("XDG_RUNTIME_DIR", dir.path().join("run"))
            .env("XDG_DATA_DIRS", dir.path().join("none"))
            .env("PATH", dir.path().join("none"))
            .env("OSMUND_FILES_ROOT", dir.path().join("root"))
            .env("OSMUND_FLEA", flea)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let said = lines(child.stdout.take().unwrap());
        Self { child, said, dir }
    }

    fn real() -> Option<Self> {
        let Ok(flea) = std::env::var("OSMUND_FLEA_TEST") else {
            eprintln!("skipped: OSMUND_FLEA_TEST isn't set");
            return None;
        };
        Some(Self::new(&flea, tempfile::tempdir().unwrap()))
    }

    fn home(&self) -> PathBuf {
        self.dir.path().join("home")
    }

    fn ask(&self, mut v: Value) {
        v["to"] = "test".into();
        let mut c = Command::new(env!("CARGO_BIN_EXE_osmund-files"))
            .arg("ask")
            .env("XDG_RUNTIME_DIR", self.dir.path().join("run"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        c.stdin
            .take()
            .unwrap()
            .write_all(v.to_string().as_bytes())
            .unwrap();
        assert_eq!(c.wait_with_output().unwrap().stdout, b"{\"ok\":true}\n");
    }

    /// The next thing said of this kind.
    fn hear(&self, kind: &str) -> Value {
        let end = Instant::now() + Duration::from_secs(10);
        while let Ok(v) = self.said.recv_timeout(end - Instant::now()) {
            if v["e"] == kind {
                return v;
            }
        }
        panic!("nothing said: {kind}");
    }

    fn quiet(&self, ms: u64) {
        match self.said.recv_timeout(Duration::from_millis(ms)) {
            Err(RecvTimeoutError::Timeout) => {}
            other => panic!("{other:?}"),
        }
    }

    fn go(&self, page: u64, path: &Path) -> Value {
        self.ask(json!({ "cmd": "go", "page": page, "path": path }));
        self.hear("list")
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn names(list: &Value) -> Vec<&str> {
    list["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["n"].as_str().unwrap())
        .collect()
}

/// A Flea whose lines the test reads and writes.
struct Fake {
    asked: Receiver<Value>,
    to: File,
}

impl Fake {
    fn new() -> (Page, Self) {
        let dir = tempfile::tempdir().unwrap();
        let (a, b, script) = (
            dir.path().join("asked"),
            dir.path().join("told"),
            dir.path().join("flea"),
        );
        for f in [&a, &b] {
            assert!(Command::new("mkfifo").arg(f).status().unwrap().success());
        }
        let cat = if Path::new("/usr/bin/cat").exists() {
            "/usr/bin/cat"
        } else {
            "/bin/cat"
        };
        fs::write(
            &script,
            format!(
                "#!/bin/sh\n{cat} '{}' &\nexec {cat} > '{}'\n",
                b.display(),
                a.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let page = Page::new(script.to_str().unwrap(), dir);
        let to = File::options().write(true).open(b).unwrap();
        let asked = lines(File::open(a).unwrap());
        (page, Self { asked, to })
    }

    fn asked(&self) -> Value {
        self.asked.recv_timeout(Duration::from_secs(5)).unwrap()
    }

    fn say(&mut self, v: Value) {
        writeln!(self.to, "{v}").unwrap();
    }

    fn rows(&mut self, request: &Value, listing: u64, n: usize, start: usize, names: &[&str]) {
        let rows: Vec<Value> = names
            .iter()
            .map(|n| json!({ "n": n, "d": false, "s": 1, "m": 0, "p": 33188, "i": "" }))
            .collect();
        self.say(json!({ "t": "listed", "n": n, "path": request["path"], "w": true, "class": "", "pickerGen": request["pickerGen"] }));
        self.say(json!({ "t": "rows", "start": start, "rows": rows, "listing": listing, "pickerGen": request["pickerGen"] }));
    }
}

#[test]
fn late_answers_never_show_in_the_wrong_folder() {
    let (page, mut flea) = Fake::new();
    page.ask(json!({ "cmd": "go", "page": 1, "path": page.home().join("Downloads") }));
    let first = flea.asked();
    page.ask(json!({ "cmd": "go", "page": 2, "path": page.home().join("Pictures") }));
    let second = flea.asked();
    // The second answers first
    flea.rows(&second, 2, 1, 0, &["right.jpg"]);
    flea.rows(&first, 1, 1, 0, &["wrong.txt"]);
    let got = page.hear("list");
    assert_eq!(
        (got["page"].as_u64(), names(&got)),
        (Some(2), vec!["right.jpg"])
    );
    page.quiet(300);
    // Rows of a listing that is over
    flea.say(json!({ "t": "rows", "start": 0, "rows": [{ "n": "old", "p": 1 }], "listing": 1 }));
    flea.say(json!({ "t": "error", "where": "scan", "msg": "permission denied", "pickerGen": first["pickerGen"] }));
    page.quiet(300);
    // Rows the page wants of a listing it no longer has aren't even asked for
    page.ask(json!({ "cmd": "rows", "v": 1, "from": 0, "count": 60 }));
    assert!(flea.asked.recv_timeout(Duration::from_millis(300)).is_err());
}

#[test]
fn a_folder_that_changes_keeps_its_place() {
    let (page, mut flea) = Fake::new();
    let folder = page.home().join("Downloads");
    page.ask(json!({ "cmd": "go", "page": 1, "path": folder }));
    let r = flea.asked();
    flea.rows(&r, 1, 500, 0, &["a"]);
    assert_eq!(page.hear("list")["again"], false);
    page.ask(json!({ "cmd": "rows", "v": 1, "from": 200, "count": 40 }));
    assert_eq!(
        flea.asked(),
        json!({ "c": "window", "start": 200, "count": 40 })
    );
    // Three changes in a burst are one new listing
    for _ in 0..3 {
        flea.say(json!({ "t": "changed", "path": folder }));
    }
    let r = flea.asked();
    assert_eq!(
        (r["c"].as_str(), r["first"].as_u64()),
        (Some("list"), Some(0))
    );
    // The window asked for before comes in the middle, with the old numbers
    flea.say(json!({ "t": "rows", "start": 200, "rows": [{ "n": "old", "p": 1 }], "listing": 1 }));
    flea.rows(&r, 2, 210, 0, &[]);
    assert_eq!(
        flea.asked(),
        json!({ "c": "window", "start": 170, "count": 40 })
    );
    flea.say(json!({ "t": "rows", "start": 170, "rows": [{ "n": "new", "p": 1 }], "listing": 2 }));
    let got = page.hear("list");
    assert_eq!(
        (
            got["again"].as_bool(),
            got["n"].as_u64(),
            got["from"].as_u64(),
            names(&got)
        ),
        (Some(true), Some(210), Some(170), vec!["new"])
    );
    // What was selected and is gone
    fs::write(folder.join("here"), "").unwrap();
    page.ask(json!({ "cmd": "still", "paths": [folder.join("here"), folder.join("away")] }));
    assert_eq!(page.hear("gone")["paths"], json!([folder.join("away")]));
    // Everything but one, by a listing that has moved on, does nothing
    page.ask(json!({ "cmd": "delete", "all": true, "except": [], "v": 1 }));
    assert_eq!(
        page.hear("note")["text"],
        "The folder has just changed. Try again"
    );
    page.ask(json!({ "cmd": "delete", "all": true, "except": [folder.join("b")], "v": 2 }));
    assert_eq!(flea.asked()["c"], "paths");
    flea.say(json!({ "t": "paths", "paths": [folder.join("a"), folder.join("b")] }));
    let r = flea.asked();
    assert_eq!(
        (r["c"].as_str(), &r["paths"]),
        (Some("trash"), &json!([folder.join("a")]))
    );
    // Somebody else's answer isn't ours
    flea.say(json!({ "t": "trashed", "id": 99999, "ok": 1, "failed": 0 }));
    flea.say(
        json!({ "t": "trashed", "id": r["id"], "ok": 0, "failed": 1, "err": "permission denied" }),
    );
    let done = page.hear("done");
    assert_eq!(
        (done["ok"].as_bool(), done["text"].as_str()),
        (Some(false), Some("You don't have permission for that"))
    );
}

#[test]
fn without_an_engine_it_says_so() {
    let page = Page::new("/nonexistent/flea", tempfile::tempdir().unwrap());
    assert_eq!(page.hear("broken")["text"], "Flea isn't installed");
}

#[test]
fn odd_names_are_deleted_and_come_back() {
    let Some(page) = Page::real() else { return };
    let folder = page.home().join("Downloads");
    let odd = [
        "a b.txt",
        "it's \"so\".txt",
        "two\nlines.txt",
        "smile \u{1f600}.txt",
        "-rf",
        "$(touch x).txt",
        "back\\slash",
    ];
    for n in odd {
        fs::write(folder.join(n), n).unwrap();
    }
    use std::os::unix::ffi::OsStrExt;
    let raw = folder.join(std::ffi::OsStr::from_bytes(b"bad\xff.txt"));
    fs::write(&raw, "raw").unwrap();
    let list = page.go(1, &folder);
    assert_eq!(list["n"], 8);
    let paths: Vec<&Value> = list["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| &r["p"])
        .collect();
    page.ask(json!({ "cmd": "delete", "paths": paths }));
    let done = page.hear("done");
    assert_eq!(
        (done["text"].as_str(), done["undo"].as_bool()),
        (Some("8 items are in the Trash"), Some(true)),
        "{done}"
    );
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
    // The folder in view follows by itself
    let mut list = page.hear("list");
    while list["n"] != 0 {
        list = page.hear("list");
    }
    assert_eq!(list["again"], true);
    page.ask(json!({ "cmd": "undo" }));
    assert_eq!(page.hear("done")["ok"], true);
    for n in odd {
        assert_eq!(fs::read_to_string(folder.join(n)).unwrap(), n);
    }
    assert!(raw.exists());

    // By way of the Trash too
    page.ask(
        json!({ "cmd": "delete", "paths": [folder.join("two\nlines.txt"), folder.join("-rf")] }),
    );
    page.hear("done");
    page.ask(json!({ "cmd": "trash", "page": 2 }));
    let bin = page.hear("list");
    assert_eq!(
        (
            bin["n"].as_u64(),
            bin["kind"].as_str(),
            bin["rows"][0]["w"].as_str()
        ),
        (Some(2), Some("trash"), Some("Downloads")),
        "{bin}"
    );
    let two = bin["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["n"] == "two lines.txt")
        .unwrap();
    page.ask(json!({ "cmd": "restore", "paths": [two["p"]] }));
    assert_eq!(page.hear("note")["text"], "It is back where it was");
    assert!(folder.join("two\nlines.txt").exists());
    // Nothing outside the Trash is ever deleted for good
    page.ask(json!({ "cmd": "erase", "paths": [folder.join("a b.txt")] }));
    assert_eq!(page.hear("note")["text"], "That isn't in the Trash");
    page.ask(json!({ "cmd": "empty" }));
    assert_eq!(page.hear("note")["text"], "The Trash is empty");
    assert_eq!(page.hear("start")["trash"], 0);
    assert!(folder.join("a b.txt").exists() && !folder.join("-rf").exists());
}

#[test]
fn folders_copies_and_names_that_are_taken() {
    let Some(page) = Page::real() else { return };
    let (from, to) = (page.home().join("Downloads"), page.home().join("Pictures"));
    page.go(1, &from);
    page.ask(json!({ "cmd": "folder", "path": from, "name": "New one" }));
    assert_eq!(page.hear("done")["path"], json!(from.join("New one")));
    page.ask(json!({ "cmd": "rename", "path": from.join("New one"), "name": "Trip \"2\"" }));
    assert_eq!(page.hear("done")["text"], "It is now called “Trip \"2\"”");
    page.ask(json!({ "cmd": "rename", "path": from.join("Trip \"2\""), "name": "../x" }));
    assert_eq!(page.hear("done")["ok"], false);
    fs::write(from.join("a.txt"), "new").unwrap();
    fs::write(to.join("a.txt"), "old").unwrap();
    let copy = |how: &str| {
        page.ask(json!({ "cmd": "put", "move": false, "paths": [from.join("a.txt")], "dest": to }));
        assert_eq!(page.hear("taken")["text"], "“a.txt” is already there");
        page.ask(json!({ "cmd": "taken", "how": how }));
    };
    copy("keep");
    assert_eq!(page.hear("done")["text"], "“a.txt” copied to Pictures");
    assert_eq!(fs::read_to_string(to.join("a.txt")).unwrap(), "old");
    assert_eq!(fs::read_to_string(to.join("a copy.txt")).unwrap(), "new");
    copy("replace");
    assert_eq!(page.hear("done")["ok"], true);
    assert_eq!(fs::read_to_string(to.join("a.txt")).unwrap(), "new");
    page.ask(json!({ "cmd": "undo" }));
    page.hear("done");
    assert_eq!(fs::read_to_string(to.join("a.txt")).unwrap(), "old");
    // Said no: the next one still works
    copy("stop");
    page.ask(json!({ "cmd": "put", "move": true, "paths": [from.join("Trip \"2\"")], "dest": to }));
    assert_eq!(page.hear("done")["text"], "“Trip \"2\"” moved to Pictures");
    assert!(to.join("Trip \"2\"").is_dir());
}

#[test]
fn closed_folders_and_system_folders_say_why() {
    let Some(page) = Page::real() else { return };
    let folder = page.home().join("Downloads");
    let closed = folder.join("closed");
    fs::create_dir(&closed).unwrap();
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
    symlink("/etc", folder.join("way out")).unwrap();
    fs::create_dir(page.home().join(".secret")).unwrap();
    let wrong = |path: &Path| {
        page.ask(json!({ "cmd": "go", "page": 1, "path": path }));
        page.hear("wrong")["text"].as_str().unwrap().to_string()
    };
    if fs::read_dir(&closed).is_err() {
        assert_eq!(
            wrong(&closed),
            "You don't have permission to open this folder"
        );
    }
    for p in [
        Path::new("/etc"),
        &folder.join("way out"),
        &page.home().join(".secret"),
        &folder.join("../../../etc"),
    ] {
        assert!(
            wrong(p).starts_with("This folder belongs to the system"),
            "{p:?}"
        );
    }
    assert_eq!(names(&page.go(2, &page.home())), ["Downloads", "Pictures"]);
    page.ask(json!({ "cmd": "set", "name": "system", "value": true }));
    assert!(names(&page.hear("list")).contains(&".secret"));
    assert!(page.go(3, Path::new("/etc"))["n"].as_u64().unwrap() > 0);
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn searching_recent_and_five_thousand_files() {
    let Some(page) = Page::real() else { return };
    let folder = page.home().join("Downloads");
    fs::create_dir(folder.join("deep")).unwrap();
    for i in 0..5000 {
        fs::write(folder.join(format!("file {i:04}.txt")), "").unwrap();
    }
    let old = std::time::SystemTime::now() + Duration::from_secs(60);
    let f = File::create(folder.join("deep/newest cat.jpg")).unwrap();
    f.set_modified(old).unwrap();
    let list = page.go(1, &folder);
    assert_eq!(
        (list["n"].as_u64(), list["rows"].as_array().unwrap().len()),
        (Some(5001), 60)
    );
    assert_eq!(
        list["rows"][0]["s"].as_str().unwrap().split(',').next(),
        Some("1 item")
    );
    let begun = Instant::now();
    for i in 0..20 {
        page.ask(json!({ "cmd": "rows", "v": list["v"], "from": i * 240, "count": 60 }));
        assert_eq!(page.hear("rows")["from"], i * 240);
    }
    eprintln!(
        "a window of rows, with starting the program that asks: {:?}",
        begun.elapsed() / 20
    );
    page.ask(
        json!({ "cmd": "pick", "all": true, "except": [list["rows"][0]["p"]], "v": list["v"] }),
    );
    assert_eq!(page.hear("picked")["paths"].as_array().unwrap().len(), 5000);
    page.ask(json!({ "cmd": "search", "page": 2, "path": page.home(), "text": "newest cat" }));
    let mut got = page.hear("list");
    while got["n"] == 0 {
        got = page.hear("list");
    }
    assert_eq!(
        (got["rows"][0]["n"].as_str(), got["rows"][0]["w"].as_str()),
        (Some("newest cat.jpg"), Some("Downloads › deep"))
    );
    page.ask(json!({ "cmd": "recent", "page": 3 }));
    let got = page.hear("list");
    assert_eq!(
        (got["n"].as_u64(), got["rows"][0]["n"].as_str()),
        (Some(200), Some("newest cat.jpg"))
    );
}

#[test]
fn files_open_the_right_way() {
    let Some(page) = Page::real() else { return };
    let folder = page.home().join("Downloads");
    let open = |name: &str, body: &[u8], kind: &str| {
        fs::write(folder.join(name), body).unwrap();
        page.ask(json!({ "cmd": "open", "path": folder.join(name) }));
        page.hear(kind)
    };
    assert_eq!(open("a.md", b"hi", "show")["as"], "text");
    assert_eq!(open("README", b"hi", "show")["as"], "text");
    assert_eq!(
        open("a \"b\" $(x).pdf", b"", "link")["url"],
        format!("file://{}/a%20%22b%22%20%24%28x%29.pdf", folder.display())
    );
    assert_eq!(
        open("a.xyz", &[0, 1], "cannot")["text"],
        "Nothing on this phone can open .xyz files yet"
    );
    open(
        "long.txt",
        "one two three\n".repeat(1000).as_bytes(),
        "show",
    );
    page.ask(json!({ "cmd": "text", "path": folder.join("long.txt"), "columns": 40 }));
    let text = page.hear("text");
    assert_eq!(
        (text["n"].as_u64(), text["lines"].as_array().unwrap().len()),
        (Some(1000), 200)
    );
    image::RgbImage::new(300, 200)
        .save(folder.join("p.png"))
        .unwrap();
    page.ask(json!({ "cmd": "picture", "path": folder.join("p.png"), "wide": 600, "high": 900 }));
    let p = page.hear("picture");
    assert_eq!((p["w"].as_u64(), p["h"].as_u64()), (Some(600), Some(400)));
    assert!(Path::new(p["file"].as_str().unwrap()).exists());
    page.ask(json!({ "cmd": "small", "paths": [folder.join("p.png"), folder.join("a.xyz")], "side": 48 }));
    // More than one works at them, so either can be first
    let mut small = [page.hear("small"), page.hear("small")];
    small.sort_by_key(|s| s["file"] == "");
    assert!(
        small[0]["file"].as_str().unwrap().ends_with(".png") && small[1]["file"] == "",
        "{small:?}"
    );
}

#[test]
fn drives_show_and_the_phones_own_parts_never() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    let put = |path: &str, text: &str| {
        let p = root.join(path);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    };
    put("sys/devices/usb1/block/sdb/removable", "0\n");
    put("sys/devices/usb1/block/sdb/sdb1/partition", "1\n");
    put("sys/devices/ufs/block/sda/removable", "1\n");
    put("sys/devices/ufs/block/sda/sda1/partition", "1\n");
    put("sys/devices/mmc/block/mmcblk1/device/type", "SD\n");
    put("sys/devices/mmc/block/mmcblk1/mmcblk1p1/partition", "1\n");
    fs::create_dir_all(root.join("sys/class/block")).unwrap();
    for (name, at) in [
        ("sdb", "usb1/block/sdb"),
        ("sdb1", "usb1/block/sdb/sdb1"),
        ("sda1", "ufs/block/sda/sda1"),
        ("mmcblk1p1", "mmc/block/mmcblk1/mmcblk1p1"),
    ] {
        symlink(
            root.join("sys/devices").join(at),
            root.join("sys/class/block").join(name),
        )
        .unwrap();
    }
    for (kind, name, to) in [
        ("label", "My\\x20stick", "sdb1"),
        ("uuid", "1", "sdb1"),
        ("uuid", "2", "sda1"),
        ("uuid", "3", "mmcblk1p1"),
    ] {
        fs::create_dir_all(root.join(format!("dev/disk/by-{kind}"))).unwrap();
        symlink(
            format!("../../{to}"),
            root.join(format!("dev/disk/by-{kind}")).join(name),
        )
        .unwrap();
    }
    put(
        "proc/self/mountinfo",
        "31 1 8:17 / /media/me/My\\040stick rw - vfat /dev/sdb1 rw\n",
    );
    let page = Page::new("/nonexistent/flea", dir);
    page.ask(json!({ "cmd": "start" }));
    assert_eq!(
        page.hear("start")["drives"],
        json!([
            { "id": "mmcblk1p1", "name": "Memory card", "card": true, "path": "" },
            { "id": "sdb1", "name": "My stick", "card": false, "path": "/media/me/My stick" },
        ])
    );
}

#[test]
fn photos_finds_a_wanted_picture() {
    let dir = tempfile::tempdir().unwrap();
    let page = Page::new("/nonexistent/flea", dir);
    let pics = page.home().join("Pictures");
    let first = pics.join("IMG_20270101_080000.png");
    let second = pics.join("IMG_20270102_090000.png");
    image::RgbImage::new(4, 4).save(&first).unwrap();
    image::RgbImage::new(4, 4).save(&second).unwrap();
    // Newest first: second is 0, first is 1
    page.ask(json!({ "cmd": "photos", "path": first }));
    let got = page.hear("photos");
    assert_eq!(
        (got["n"].as_u64(), got["at"].as_i64(), got["asked"].as_str()),
        (Some(2), Some(1), first.to_str())
    );
    let missing = pics.join("not-here.png");
    page.ask(json!({ "cmd": "photos", "path": missing }));
    let got = page.hear("photos");
    assert_eq!(
        (got["at"].as_i64(), got["asked"].as_str()),
        (Some(-1), missing.to_str())
    );
}
