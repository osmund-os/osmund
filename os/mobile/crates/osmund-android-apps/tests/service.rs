//! Installing, keeping and sharing, with packages made here and a stand-in for Android.

use osmund_android_apps::android::{why, Android};
use osmund_android_apps::service::{Places, Service};
use osmund_android_apps::share::Rules;
use osmund_android_apps::{apk, Result};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

// ---- making packages -------------------------------------------------------------------------------

#[derive(Clone)]
enum V {
    T(String),
    N(u32),
}

/// An element: how deep, its name, and its attributes by number and name.
type Part<'a> = (usize, &'a str, Vec<(u32, &'a str, V)>);

fn t(s: &str) -> V {
    V::T(s.into())
}

/// Android's packed XML: elements with their depth and attributes (number, name, value).
fn axml(all: &[Part]) -> Vec<u8> {
    let mut names: Vec<String> = vec![];
    let mut ids = vec![];
    // Attributes with a number come first in the list of texts
    for (_, _, a) in all {
        for (id, n, _) in a.iter().filter(|a| a.0 != 0) {
            if !names.iter().any(|x| x == n) {
                names.push(n.to_string());
                ids.push(*id);
            }
        }
    }
    let at = |names: &mut Vec<String>, s: &str| {
        names.iter().position(|n| n == s).unwrap_or_else(|| {
            names.push(s.into());
            names.len() - 1
        }) as u32
    };
    let w = |o: &mut Vec<u8>, l: &[u32]| l.iter().for_each(|n| o.extend(n.to_le_bytes()));
    let h = |o: &mut Vec<u8>, l: &[u16]| l.iter().for_each(|n| o.extend(n.to_le_bytes()));
    let (mut body, mut open): (Vec<u8>, Vec<(usize, u32)>) = (vec![], vec![]);
    let close = |body: &mut Vec<u8>, n: u32| {
        h(body, &[0x103, 16]);
        w(body, &[24, 0, u32::MAX, u32::MAX, n]);
    };
    for (depth, name, attrs) in all {
        while open.last().is_some_and(|o| o.0 >= *depth) {
            close(&mut body, open.pop().unwrap().1);
        }
        let n = at(&mut names, name);
        h(&mut body, &[0x102, 16]);
        w(
            &mut body,
            &[36 + 20 * attrs.len() as u32, 0, u32::MAX, u32::MAX, n],
        );
        h(&mut body, &[20, 20, attrs.len() as u16, 0, 0, 0]);
        for (_, k, v) in attrs {
            let k = at(&mut names, k);
            w(&mut body, &[u32::MAX, k, u32::MAX]);
            h(&mut body, &[8]);
            match v {
                V::T(s) => {
                    body.extend([0, 3]);
                    let s = at(&mut names, s);
                    w(&mut body, &[s]);
                }
                V::N(n) => {
                    body.extend([0, 16]);
                    w(&mut body, &[*n]);
                }
            }
        }
        open.push((*depth, n));
    }
    while let Some(o) = open.pop() {
        close(&mut body, o.1);
    }
    let (mut places, mut texts) = (vec![], vec![]);
    for n in &names {
        places.push(texts.len() as u32);
        texts.extend([n.chars().count() as u8, n.len() as u8]);
        texts.extend(n.as_bytes());
        texts.push(0);
    }
    texts.resize(texts.len().next_multiple_of(4), 0);
    let mut pool = vec![];
    h(&mut pool, &[1, 28]);
    let start = 28 + 4 * places.len() as u32;
    w(
        &mut pool,
        &[
            start + texts.len() as u32,
            places.len() as u32,
            0,
            0x100,
            start,
            0,
        ],
    );
    w(&mut pool, &places);
    pool.extend(texts);
    let mut map = vec![];
    h(&mut map, &[0x180, 8]);
    w(&mut map, &[8 + 4 * ids.len() as u32]);
    w(&mut map, &ids);
    let mut out = vec![];
    h(&mut out, &[3, 8]);
    w(
        &mut out,
        &[(8 + pool.len() + map.len() + body.len()) as u32],
    );
    [out, pool, map, body].concat()
}

/// A zip with everything stored, and a signature before its list if `signer` is given.
fn zip(files: &[(&str, Vec<u8>)], signer: Option<&[u8]>) -> Vec<u8> {
    let (mut out, mut list) = (vec![], vec![]);
    for (name, b) in files {
        let sum = flate2_crc(b);
        let mut head = vec![];
        [20u16, 0, 0, 0, 0]
            .iter()
            .for_each(|n| head.extend(n.to_le_bytes()));
        [sum, b.len() as u32, b.len() as u32]
            .iter()
            .for_each(|n| head.extend(n.to_le_bytes()));
        head.extend((name.len() as u16).to_le_bytes());
        head.extend(0u16.to_le_bytes());
        list.extend(b"PK\x01\x02\x14\x00");
        list.extend(&head);
        [0u16, 0, 0]
            .iter()
            .for_each(|n| list.extend(n.to_le_bytes()));
        [0u32, out.len() as u32]
            .iter()
            .for_each(|n| list.extend(n.to_le_bytes()));
        list.extend(name.as_bytes());
        out.extend(b"PK\x03\x04");
        out.extend(head);
        out.extend(name.as_bytes());
        out.extend(b);
    }
    if let Some(c) = signer {
        let sized = |b: &[u8]| [&(b.len() as u32).to_le_bytes()[..], b].concat();
        let signed = [sized(b""), sized(&sized(c)), sized(b"")].concat();
        let block = sized(&sized(&[sized(&signed), sized(b""), sized(b"")].concat()));
        let pair = [
            &((block.len() + 4) as u64).to_le_bytes()[..],
            &0x7109_871au32.to_le_bytes(),
            &block,
        ]
        .concat();
        let size = (pair.len() as u64 + 24).to_le_bytes();
        out.extend([&size[..], &pair, &size, b"APK Sig Block 42"].concat());
    }
    let at = out.len() as u32;
    out.extend(&list);
    out.extend(b"PK\x05\x06\0\0\0\0");
    [files.len() as u16, files.len() as u16]
        .iter()
        .for_each(|n| out.extend(n.to_le_bytes()));
    [list.len() as u32, at]
        .iter()
        .for_each(|n| out.extend(n.to_le_bytes()));
    out.extend([0, 0]);
    out
}

fn flate2_crc(b: &[u8]) -> u32 {
    let mut c = flate2::Crc::new();
    c.update(b);
    c.sum()
}

#[derive(Clone)]
struct Make {
    package: &'static str,
    name: &'static str,
    code: u32,
    min: u32,
    target: u32,
    signer: &'static [u8],
    permissions: Vec<&'static str>,
    libs: Vec<&'static str>,
    split: &'static str,
    extra: Vec<Part<'static>>,
}

fn make() -> Make {
    Make {
        package: "org.example.app",
        name: "Example",
        code: 5,
        min: 26,
        target: 35,
        signer: b"maker one",
        permissions: vec![],
        libs: vec![],
        split: "",
        extra: vec![],
    }
}

impl Make {
    fn bytes(&self) -> Vec<u8> {
        let mut root = vec![
            (0x0101_021b, "versionCode", V::N(self.code)),
            (0x0101_021c, "versionName", t("1.0")),
            (0, "package", t(self.package)),
        ];
        if !self.split.is_empty() {
            root.push((0, "split", t(self.split)));
        }
        let mut all = vec![
            (0, "manifest", root),
            (
                1,
                "uses-sdk",
                vec![
                    (0x0101_020c, "minSdkVersion", V::N(self.min)),
                    (0x0101_0270, "targetSdkVersion", V::N(self.target)),
                ],
            ),
        ];
        all.extend(
            self.permissions
                .iter()
                .map(|p| (1, "uses-permission", vec![(0x0101_0003, "name", t(p))])),
        );
        all.push((1, "application", vec![(0x0101_0001, "label", t(self.name))]));
        all.extend(self.extra.clone());
        let mut files = vec![("AndroidManifest.xml", axml(&all))];
        files.extend(self.libs.iter().map(|l| (*l, b"code".to_vec())));
        zip(&files, Some(self.signer))
    }
}

// ---- a stand-in for Android ------------------------------------------------------------------------

#[derive(Default)]
struct Pretend {
    up: Mutex<bool>,
    frozen: Mutex<bool>,
    starts: Mutex<u32>,
    freezes: Mutex<u32>,
    thaws: Mutex<u32>,
    apps: Mutex<BTreeMap<String, u32>>,
    said: Mutex<Vec<String>>,
}

impl Android for Pretend {
    fn there(&self) -> bool {
        true
    }
    fn up(&self) -> bool {
        *self.up.lock().unwrap() && !*self.frozen.lock().unwrap()
    }
    fn frozen(&self) -> bool {
        *self.frozen.lock().unwrap()
    }
    fn start(&self) -> Result<()> {
        *self.up.lock().unwrap() = true;
        *self.frozen.lock().unwrap() = false;
        *self.starts.lock().unwrap() += 1;
        Ok(())
    }
    fn freeze(&self) -> Result<()> {
        *self.frozen.lock().unwrap() = true;
        *self.freezes.lock().unwrap() += 1;
        Ok(())
    }
    fn thaw(&self) -> Result<()> {
        *self.frozen.lock().unwrap() = false;
        *self.thaws.lock().unwrap() += 1;
        Ok(())
    }
    fn stop(&self) -> Result<()> {
        *self.up.lock().unwrap() = false;
        *self.frozen.lock().unwrap() = false;
        Ok(())
    }
    fn install(&self, files: &[PathBuf], told: &mut dyn FnMut(u64)) -> Result<()> {
        let a = apk::inspect(&files[0], Path::new("/nonexistent")).unwrap();
        if a.package == "org.example.refused" {
            return Err(why("Failure [INSTALL_PARSE_FAILED_NO_CERTIFICATES: x]"));
        }
        told(files[0].metadata().unwrap().len());
        let mut apps = self.apps.lock().unwrap();
        let next = 10_100 + apps.len() as u32;
        apps.entry(a.package).or_insert(next);
        self.said
            .lock()
            .unwrap()
            .push(format!("install {}", files.len()));
        Ok(())
    }
    fn uninstall(&self, package: &str, keep: bool) -> Result<()> {
        self.apps.lock().unwrap().remove(package);
        self.said
            .lock()
            .unwrap()
            .push(format!("uninstall {package} {keep}"));
        Ok(())
    }
    fn user(&self, package: &str) -> Option<u32> {
        self.apps.lock().unwrap().get(package).copied()
    }
    fn permit(&self, package: &str, permission: &str, yes: bool) {
        self.said.lock().unwrap().push(format!(
            "{package} {} {yes}",
            permission.rsplit('.').next().unwrap()
        ));
    }
    fn open(&self, package: &str) -> Result<()> {
        self.said.lock().unwrap().push(format!("open {package}"));
        Ok(())
    }
    fn end(&self, _: &str) -> Result<()> {
        Ok(())
    }
    fn clear(&self, _: &str) -> Result<()> {
        Ok(())
    }
    fn runs(&self, _: &str) -> bool {
        false
    }
}

struct Phone {
    t: tempfile::TempDir,
    android: Arc<Pretend>,
    rules: Arc<Mutex<Rules>>,
    s: Arc<Service>,
}

fn service(t: &Path, android: &Arc<Pretend>, rules: &Arc<Mutex<Rules>>) -> Arc<Service> {
    let places = Places {
        state: t.join("state"),
        home: t.join("home"),
        told: t.join("told.json"),
        desktop: t.join("desktop"),
    };
    let r = rules.clone();
    Service::new(
        places,
        android.clone(),
        Box::new(move |new| *r.lock().unwrap() = new),
    )
    .unwrap()
}

impl Phone {
    fn new() -> Self {
        let t = tempfile::tempdir().unwrap();
        for d in ["home/Pictures", "home/.ssh", "home/Documents"] {
            fs::create_dir_all(t.path().join(d)).unwrap();
        }
        fs::write(t.path().join("home/Pictures/a.jpg"), "x").unwrap();
        let (android, rules) = (Arc::new(Pretend::default()), Arc::default());
        let s = service(t.path(), &android, &rules);
        Self {
            t,
            android,
            rules,
            s,
        }
    }
    fn home(&self, p: &str) -> PathBuf {
        self.t.path().join("home").join(p)
    }
    fn file(&self, name: &str, b: &[u8]) -> PathBuf {
        let p = self.home(name);
        fs::File::create(&p).unwrap().write_all(b).unwrap();
        p
    }
    fn ask(&self, q: Value) -> Value {
        self.s.ask(&q)
    }
    fn told(&self) -> Value {
        serde_json::from_slice(&fs::read(self.t.path().join("told.json")).unwrap()).unwrap()
    }
    /// Does it, and waits for its job.
    fn job(&self, q: Value) -> Value {
        let r = self.ask(q);
        assert_eq!(r["ok"], true, "{r}");
        for _ in 0..500 {
            let told = self.told();
            let j = told["jobs"]
                .as_array()
                .unwrap()
                .iter()
                .find(|j| j["id"] == r["job"])
                .unwrap()
                .clone();
            if j["state"] != "working" {
                return j;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("never ends");
    }
    fn install(&self, m: &Make) -> Value {
        let p = self.file("x.apk", &m.bytes());
        self.job(json!({"cmd": "install", "path": p}))
    }
}

// ---- what must be true -----------------------------------------------------------------------------

#[test]
fn an_app_is_read_before_anything_happens() {
    let p = Phone::new();
    let mut m = make();
    m.permissions = vec![
        "android.permission.INTERNET",
        "android.permission.CAMERA",
        "android.permission.VIBRATE",
        "android.permission.READ_MEDIA_IMAGES",
    ];
    m.libs = vec!["lib/arm64-v8a/a.so", "lib/x86_64/a.so"];
    let r = p.ask(json!({"cmd": "inspect", "path": p.file("x.apk", &m.bytes())}));
    assert_eq!(r["ok"], true, "{r}");
    for (k, v) in [
        ("package", json!("org.example.app")),
        ("name", json!("Example")),
        ("version_code", json!(5)),
        ("fits", json!(true)),
        ("needs_google", json!("no")),
        ("network", json!("on")),
        ("installed", Value::Null),
        ("native", json!(["arm64-v8a", "x86_64"])),
        ("other_permissions", json!(["android.permission.VIBRATE"])),
    ] {
        assert_eq!(r[k], v, "{k}");
    }
    let ids: Vec<_> = r["permissions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| format!("{} {}", p["id"], p["state"]))
        .collect();
    assert_eq!(
        ids,
        [
            "\"network\" \"on\"",
            "\"camera\" \"ask\"",
            "\"files\" \"own\""
        ]
    );
    assert!(
        p.android.said.lock().unwrap().is_empty() && !p.android.up(),
        "Android was not needed"
    );
}

#[test]
fn apps_that_do_not_fit_say_why() {
    let p = Phone::new();
    let old: Vec<&'static str> = vec!["lib/armeabi-v7a/a.so"];
    for (m, word) in [
        (Make { min: 99, ..make() }, "newer Android"),
        (
            Make {
                libs: old,
                ..make()
            },
            "32-bit",
        ),
        (
            Make {
                target: 20,
                ..make()
            },
            "so old",
        ),
    ] {
        let path = p.file("x.apk", &m.bytes());
        let r = p.ask(json!({"cmd": "inspect", "path": path}));
        assert!(
            r["fits"] == false && r["why_not"].as_str().unwrap().contains(word),
            "{r}"
        );
        assert_eq!(
            p.ask(json!({"cmd": "install", "path": path}))["error"],
            "not-for-this-phone"
        );
    }
    let google = Make {
        extra: vec![(
            2,
            "meta-data",
            vec![(0x0101_0003, "name", t("com.google.android.gms.version"))],
        )],
        ..make()
    };
    assert_eq!(
        p.ask(json!({"cmd": "inspect", "path": p.file("x.apk", &google.bytes())}))["needs_google"],
        "some"
    );
}

#[test]
fn hostile_files_are_refused_and_never_crash_it() {
    let p = Phone::new();
    let good = make().bytes();
    let refused = |b: &[u8], what: &str| {
        let r = p.ask(json!({"cmd": "inspect", "path": p.file("x.apk", b)}));
        assert_eq!(r["ok"], false, "{what}: {r}");
        assert!(!r["message"].as_str().unwrap().is_empty());
    };
    refused(b"", "empty");
    refused(b"PK\x05\x06", "cut");
    refused(
        &zip(
            &[("AndroidManifest.xml", axml(&[(0, "manifest", vec![])]))],
            Some(b"m"),
        ),
        "no name",
    );
    for bad in ["../../etc", "a", "a b.c", "a.b;rm", "android"] {
        refused(
            &Make {
                package: Box::leak(bad.to_string().into_boxed_str()),
                ..make()
            }
            .bytes(),
            bad,
        );
    }
    let manifest = axml(&[
        (0, "manifest", vec![(0, "package", t("a.b"))]),
        (1, "application", vec![]),
    ]);
    refused(
        &zip(
            &[
                ("AndroidManifest.xml", manifest.clone()),
                ("AndroidManifest.xml", manifest.clone()),
            ],
            Some(b"m"),
        ),
        "the same name twice",
    );
    refused(
        &zip(&[("AndroidManifest.xml", manifest)], None),
        "not signed",
    );
    // Every byte changed in turn, and cut at every length: an error or an answer, never a crash
    for i in 0..good.len() {
        for change in [0x00, 0xff, good[i] ^ 0x80] {
            let mut b = good.clone();
            b[i] = change;
            p.ask(json!({"cmd": "inspect", "path": p.file("x.apk", &b)}));
        }
        p.ask(json!({"cmd": "inspect", "path": p.file("x.apk", &good[..i])}));
    }
    assert_eq!(
        p.ask(json!({"cmd": "inspect", "path": "/dev/zero"}))["ok"],
        false
    );
    let link = p.home("link.apk");
    std::os::unix::fs::symlink("/etc/passwd", &link).unwrap();
    assert_eq!(p.ask(json!({"cmd": "inspect", "path": link}))["ok"], false);
}

#[test]
fn installed_apps_are_on_home_and_stay_after_a_restart() {
    let p = Phone::new();
    let mut m = make();
    (m.name, m.permissions) = (
        "Exa\u{202e}mple\nExec=evil",
        vec!["android.permission.CAMERA"],
    );
    assert_eq!(p.install(&m)["state"], "done");
    let d = fs::read_to_string(p.t.path().join("desktop/android.org.example.app.desktop")).unwrap();
    assert!(
        d.contains(
            "\nName=ExampleExec=evil\nExec=/usr/lib/osmund/android-apps start org.example.app\n"
        ),
        "{d}"
    );
    assert!(
        d.contains("StartupWMClass=android.org.example.app") && d.matches("\nExec=").count() == 1
    );
    assert_eq!(
        *p.android.said.lock().unwrap(),
        ["install 1", "org.example.app CAMERA false"]
    );

    let again = service(p.t.path(), &p.android, &p.rules);
    let l = again.ask(&json!({"cmd": "list"}));
    assert_eq!(
        (
            &l["apps"][0]["package"],
            &l["apps"][0]["storage"],
            &l["apps"][0]["running"]
        ),
        (&json!("org.example.app"), &json!("own"), &json!(false))
    );
    assert_eq!(
        again.ask(&json!({"cmd": "start", "package": "org.example.app"}))["ok"],
        true
    );
    assert_eq!(
        again.ask(&json!({"cmd": "start", "package": "org.none"}))["error"],
        "not-found"
    );
    assert_eq!(
        p.rules.lock().unwrap().apps[&10_100].package,
        "org.example.app"
    );
}

#[test]
fn updates_only_from_the_same_maker_and_never_back() {
    let p = Phone::new();
    p.install(&make());
    let with = |m: Make, cmd: &str| p.ask(json!({"cmd": cmd, "path": p.file("y.apk", &m.bytes())}));
    assert_eq!(with(make(), "install")["error"], "already-installed");
    assert_eq!(
        with(
            Make {
                code: 6,
                signer: b"maker two",
                ..make()
            },
            "update"
        )["error"],
        "other-signer"
    );
    assert_eq!(with(Make { code: 4, ..make() }, "update")["error"], "older");
    assert_eq!(
        with(
            Make {
                package: "org.example.other",
                ..make()
            },
            "update"
        )["error"],
        "not-found"
    );
    p.ask(json!({"cmd": "permission-set", "package": "org.example.app", "id": "clipboard", "state": "on"}));
    let j = p.job(
        json!({"cmd": "update", "path": p.file("y.apk", &Make { code: 6, ..make() }.bytes())}),
    );
    assert_eq!(j["state"], "done");
    let a = p.ask(json!({"cmd": "app", "package": "org.example.app"}));
    assert_eq!(a["app"]["version_code"], 6);
    let clip = a["permissions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "clipboard")
        .unwrap();
    assert_eq!(clip["state"], "on", "an update keeps what was chosen");
}

#[test]
fn a_signature_android_rejects_installs_nothing() {
    let p = Phone::new();
    let j = p.install(&Make {
        package: "org.example.refused",
        ..make()
    });
    assert_eq!(
        (&j["state"], &j["error"]),
        (&json!("failed"), &json!("bad-apk"))
    );
    assert_eq!(p.ask(json!({"cmd": "list"}))["apps"], json!([]));
    assert!(!p.t.path().join("desktop").exists());
}

#[test]
fn bundles_bring_only_the_parts_for_this_phone() {
    let p = Phone::new();
    let code = apk::CODE.replace('-', "_");
    let mine: &'static str = Box::leak(format!("config.{code}").into_boxed_str());
    let part = |split: &'static str| Make { split, ..make() };
    let bundle = |parts: Vec<Make>| {
        let all: Vec<(String, Vec<u8>)> = parts
            .iter()
            .enumerate()
            .map(|(i, m)| (format!("../../{i}.apk"), m.bytes()))
            .collect();
        zip(
            &all.iter()
                .map(|(n, b)| (n.as_str(), b.clone()))
                .collect::<Vec<_>>(),
            None,
        )
    };
    let b = bundle(vec![
        part("config.armeabi_v7a"),
        make(),
        part(mine),
        part("config.de"),
        part("config.hdpi"),
        part("config.xxhdpi"),
    ]);
    assert_eq!(
        p.job(json!({"cmd": "install", "path": p.file("x.apks", &b)}))["state"],
        "done"
    );
    assert_eq!(p.android.said.lock().unwrap()[0], "install 4");
    for (parts, what) in [
        (vec![part(mine)], "no app"),
        (
            vec![
                make(),
                Make {
                    signer: b"maker two",
                    ..part(mine)
                },
            ],
            "another maker",
        ),
        (
            vec![
                make(),
                Make {
                    code: 9,
                    ..part(mine)
                },
            ],
            "another version",
        ),
    ] {
        assert_eq!(
            p.ask(json!({"cmd": "inspect", "path": p.file("x.apks", &bundle(parts))}))["error"],
            "bad-apk",
            "{what}"
        );
    }
}

#[test]
fn files_are_shared_as_chosen_and_taken_back() {
    let p = Phone::new();
    p.install(&make());
    let app = "org.example.app";
    let share = |path: &str, write: bool| {
        p.ask(json!({"cmd": "storage-share", "package": app, "path": p.home(path), "write": write}))
    };
    assert_eq!(share(".ssh", false)["error"], "refused");
    let r = share("Pictures", true);
    assert_eq!(
        (
            &r["storage"]["mode"],
            &r["storage"]["shared"][0]["write"],
            &r["restart"]
        ),
        (&json!("chosen"), &json!(true), &json!(false))
    );
    assert_eq!(
        p.rules.lock().unwrap().phone(10_100),
        ["Pictures"],
        "the file server knows at once"
    );
    let real = r["storage"]["shared"][0]["path"].clone();
    assert_eq!(
        p.ask(json!({"cmd": "storage-unshare", "package": app, "path": real}))["storage"]["shared"],
        json!([])
    );
    assert!(p.rules.lock().unwrap().phone(10_100).is_empty());
    assert_eq!(
        p.ask(json!({"cmd": "storage-set", "package": app, "mode": "all"}))["storage"]["write"],
        false
    );
    assert_eq!(
        p.ask(json!({"cmd": "storage-set", "package": app, "mode": "everything"}))["error"],
        "bad-request"
    );
    assert_eq!(
        p.ask(json!({"cmd": "storage-set", "package": app, "mode": "own"}))["storage"]["mode"],
        "own"
    );
    assert!(p.rules.lock().unwrap().phone(10_100).is_empty());
}

/// Waits for a question, answers it, and gives it back.
fn answer(p: &Phone, a: Value) -> Value {
    for _ in 0..500 {
        let q = p.told()["questions"][0].clone();
        if !q.is_null() {
            let mut a = a.clone();
            (a["cmd"], a["id"]) = (json!("answer"), q["id"].clone());
            assert_eq!(p.ask(a.clone())["ok"], true);
            assert_eq!(p.ask(a)["error"], "not-found", "only once");
            return q;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("nobody asked");
}

#[test]
fn the_person_is_asked_and_the_answer_counts() {
    let p = Phone::new();
    p.install(&Make {
        permissions: vec!["android.permission.CAMERA"],
        ..make()
    });
    let app = "org.example.app";
    let ask = || {
        let s = p.s.clone();
        std::thread::spawn(move || s.may(app, "camera"))
    };
    for (choice, yes, after) in [("once", true, "ask"), ("no", false, "no")] {
        let t = ask();
        let q = answer(&p, json!({"choice": choice}));
        assert_eq!(
            (&q["kind"], &q["permission"], &q["name"]),
            (&json!("permission"), &json!("camera"), &json!("Example"))
        );
        assert_eq!(t.join().unwrap(), yes, "{choice}");
        let l = p.ask(json!({"cmd": "permissions", "package": app}));
        let camera = l["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == "camera")
            .unwrap()
            .clone();
        assert_eq!(camera["state"], after);
    }
    assert!(
        !p.s.may(app, "camera"),
        "no is remembered, and nobody is asked again"
    );
    assert_eq!(
        p.ask(json!({"cmd": "app", "package": app}))["log"]
            .as_array()
            .unwrap()
            .len(),
        1,
        "only what was really used"
    );
    assert!(!p.s.may("org.none", "camera"));
}

#[test]
fn the_file_picker_hands_over_just_what_was_picked() {
    let p = Phone::new();
    p.install(&make());
    let app = "org.example.app";
    let s = p.s.clone();
    let t = std::thread::spawn(move || {
        s.pick(
            app,
            json!({"many": true, "write": false, "types": ["image/*"]}),
        )
    });
    let q = answer(
        &p,
        json!({"paths": [p.home("Pictures/a.jpg"), p.home(".ssh")]}),
    );
    assert_eq!(
        (&q["kind"], &q["types"]),
        (&json!("pick-files"), &json!(["image/*"]))
    );
    assert_eq!(
        t.join().unwrap(),
        [Path::new("Phone/a.jpg")],
        "never what is private, even if picked"
    );
    let shared = p.ask(json!({"cmd": "storage", "package": app}))["storage"]["shared"].clone();
    assert_eq!(
        (&shared[0]["from"], &shared[0]["write"]),
        (&json!("picker"), &json!(false))
    );
}

#[test]
fn save_as_never_writes_over_a_file() {
    let p = Phone::new();
    p.install(&make());
    let go = |to: &str| {
        let s = p.s.clone();
        let t =
            std::thread::spawn(move || s.save("org.example.app", "new.txt", json!(["text/plain"])));
        let q = answer(&p, json!({"paths": [p.home(to)]}));
        assert_eq!(q["suggested"], "new.txt");
        t.join().unwrap()
    };
    assert_eq!(go("Pictures/a.jpg").unwrap_err().error, "refused");
    assert_eq!(fs::read_to_string(p.home("Pictures/a.jpg")).unwrap(), "x");
    assert_eq!(go("Documents/new.txt").unwrap(), Path::new("Phone/new.txt"));
    assert!(p.home("Documents/new.txt").exists());
    assert_eq!(go(".ssh/authorized_keys").unwrap_err().error, "refused");
    assert!(!p.home(".ssh/authorized_keys").exists());
}

#[test]
fn removing_takes_its_files_unless_kept() {
    for keep in [true, false] {
        let p = Phone::new();
        p.install(&make());
        let own = p.t.path().join("state/own/org.example.app");
        fs::create_dir_all(&own).unwrap();
        fs::write(own.join("note"), "12345").unwrap();
        assert_eq!(
            p.ask(json!({"cmd": "app", "package": "org.example.app"}))["app"]["data_size"],
            5
        );
        assert_eq!(
            p.job(json!({"cmd": "uninstall", "package": "org.example.app", "keep_data": keep}))
                ["state"],
            "done"
        );
        assert_eq!(own.exists(), keep);
        assert!(!p
            .t
            .path()
            .join("desktop/android.org.example.app.desktop")
            .exists());
        assert_eq!(
            p.ask(json!({"cmd": "app", "package": "org.example.app"}))["error"],
            "not-found"
        );
        assert!(p.rules.lock().unwrap().apps.is_empty());
    }
}

#[test]
fn nonsense_requests_are_answered() {
    let p = Phone::new();
    for q in [
        json!(null),
        json!([]),
        json!({"cmd": 5}),
        json!({"cmd": "nothing"}),
        json!({"cmd": "start"}),
        json!({"cmd": "install", "path": 7}),
    ] {
        assert_eq!(p.ask(q.clone())["error"], "bad-request", "{q}");
    }
}

#[test]
fn warm_boot_freezes_and_tap_thaws_without_rebooting() {
    let p = Phone::new();
    p.install(&make());
    assert_eq!(p.ask(json!({"cmd": "android-stop"}))["ok"], true);
    assert_eq!(*p.android.starts.lock().unwrap(), 1);

    // Background warm-boot starts Android once and immediately freezes it at 0% CPU.
    let w = p.ask(json!({"cmd": "android-warm"}));
    assert_eq!(w["ok"], true, "{w}");
    assert_eq!(w["state"], "frozen");
    assert_eq!(*p.android.starts.lock().unwrap(), 2);
    assert_eq!(*p.android.freezes.lock().unwrap(), 1);
    assert_eq!(p.told()["android"]["state"], "frozen");

    let st = p.ask(json!({"cmd": "status"}));
    assert_eq!(st["android"]["state"], "frozen");
    assert_eq!(st["android"]["warm_ready"], true);

    // Tapping an app thaws without rebooting.
    let open = p.ask(json!({"cmd": "start", "package": "org.example.app"}));
    assert_eq!(open["ok"], true, "{open}");
    assert_eq!(*p.android.starts.lock().unwrap(), 2, "must not reboot");
    assert_eq!(*p.android.thaws.lock().unwrap(), 1, "must thaw once");
    assert_eq!(p.told()["android"]["state"], "on");

    // Second tap (warm switch) does not thaw or reboot again.
    let open2 = p.ask(json!({"cmd": "start", "package": "org.example.app"}));
    assert_eq!(open2["ok"], true, "{open2}");
    assert_eq!(*p.android.starts.lock().unwrap(), 2);
    assert_eq!(*p.android.thaws.lock().unwrap(), 1);
}

#[test]
fn idle_auto_freeze_waits_until_windows_close() {
    let p = Phone::new();
    p.install(&make());
    p.s.set_idle_freeze(Some(Duration::from_millis(500)));

    // Open a window: must stay thawed even past the idle timeout.
    p.s.windows(BTreeMap::from([("org.example.app".into(), 4242)]));
    std::thread::sleep(Duration::from_millis(600));
    p.s.maybe_freeze_idle();
    assert_eq!(p.told()["android"]["state"], "on");
    assert!(!p.android.frozen());

    // Close the window: once idle timeout elapses, auto-freeze kicks in.
    p.s.windows(BTreeMap::new());
    p.s.maybe_freeze_idle();
    assert!(!p.android.frozen(), "does not freeze immediately on close");
    std::thread::sleep(Duration::from_millis(600));
    p.s.maybe_freeze_idle();
    assert!(p.android.frozen());
    assert_eq!(p.told()["android"]["state"], "frozen");

    // Explicit thaw / freeze commands work cleanly.
    let t = p.ask(json!({"cmd": "android-thaw"}));
    assert_eq!(t["ok"], true, "{t}");
    assert_eq!(t["state"], "on");
    let f = p.ask(json!({"cmd": "android-freeze"}));
    assert_eq!(f["ok"], true, "{f}");
    assert_eq!(f["state"], "frozen");
}
