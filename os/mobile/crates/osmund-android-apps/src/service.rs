//! Every request in ANDROID-APPS-API.md, and what is kept about each app.

use crate::android::Android;
use crate::apk::{self, App};
use crate::permissions::{self, Permissions};
use crate::share::{self, Mode3, Rules, Storage, Who};
use crate::{problem, Problem, Result};
use osmund_android_bridge::link::good_package;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub struct Places {
    /// What is kept: /var/lib/osmund/android
    pub state: PathBuf,
    /// The person's home folder.
    pub home: PathBuf,
    /// The file the screens watch.
    pub told: PathBuf,
    /// Where `.desktop` files go.
    pub desktop: PathBuf,
}

#[derive(Debug, Clone, Default)]
struct Kept {
    app: Value,
    user: u32,
    asks: BTreeSet<String>,
    permissions: Permissions,
    storage: Storage,
}

struct Job {
    id: String,
    what: &'static str,
    package: String,
    name: String,
    percent: u64,
    /// None while it works.
    end: Option<(std::result::Result<(), Problem>, Instant)>,
}

struct Question {
    body: Value,
    answer: Option<Value>,
}

struct State {
    apps: BTreeMap<String, Kept>,
    jobs: Vec<Job>,
    questions: BTreeMap<String, Question>,
    running: BTreeMap<String, u32>,
    badges: HashMap<String, u32>,
    android: (&'static str, String),
    last: u64,
    last_active: Instant,
    idle_freeze: Option<Duration>,
    warm_boot_ms: Option<u64>,
    last_freeze_us: Option<u64>,
    last_thaw_us: Option<u64>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            apps: BTreeMap::new(),
            jobs: Vec::new(),
            questions: BTreeMap::new(),
            running: BTreeMap::new(),
            badges: HashMap::new(),
            android: ("off", String::new()),
            last: 0,
            last_active: Instant::now(),
            idle_freeze: Some(DEFAULT_IDLE_FREEZE),
            warm_boot_ms: None,
            last_freeze_us: None,
            last_thaw_us: None,
        }
    }
}

pub struct Service {
    places: Places,
    android: Arc<dyn Android>,
    /// Gives new rules to the file server.
    files: Box<dyn Fn(Rules) + Send + Sync>,
    state: Mutex<State>,
    answered: Condvar,
    /// One change to Android's apps at a time.
    busy: Mutex<()>,
    /// Serialises container start, warm-boot, freeze, thaw and stop.
    lifecycle: Mutex<()>,
}

const ANSWER_WAIT: Duration = Duration::from_secs(120);
const FINISHED_STAYS: Duration = Duration::from_secs(60);
const DEFAULT_IDLE_FREEZE: Duration = Duration::from_secs(30);

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn io(e: std::io::Error) -> Problem {
    let error = if e.kind() == std::io::ErrorKind::StorageFull {
        "no-space"
    } else {
        "failed"
    };
    Problem {
        error,
        message: e.to_string(),
    }
}

/// Written beside the old one and then put in its place, so that nobody reads half of it.
fn write_whole(path: &Path, text: &[u8]) -> Result<()> {
    let new = path.with_extension("new");
    fs::write(&new, text)
        .and_then(|_| fs::rename(&new, path))
        .map_err(io)
}

fn text<'a>(q: &'a Value, k: &str) -> Result<&'a str> {
    q[k].as_str().ok_or_else(|| Problem {
        error: "bad-request",
        message: format!("\"{k}\" is missing."),
    })
}

fn size_of(dir: &Path) -> u64 {
    let (mut todo, mut sum) = (vec![dir.to_path_buf()], 0);
    while let Some(d) = todo.pop() {
        for e in fs::read_dir(d).into_iter().flatten().flatten() {
            match e.metadata() {
                Ok(m) if m.is_dir() => todo.push(e.path()),
                Ok(m) => sum += m.len(),
                Err(_) => {}
            }
        }
    }
    sum
}

impl Service {
    pub fn new(
        places: Places,
        android: Arc<dyn Android>,
        files: Box<dyn Fn(Rules) + Send + Sync>,
    ) -> Result<Arc<Self>> {
        for d in ["apps", "own", "work"] {
            fs::DirBuilder::new()
                .mode(0o700)
                .recursive(true)
                .create(places.state.join(d))
                .map_err(io)?;
        }
        // Left from a phone that went off in the middle
        let work = places.state.join("work");
        let _ = fs::remove_dir_all(&work).and_then(|_| fs::create_dir(&work));
        let mut state = State {
            android: (
                if android.there() { "off" } else { "missing" },
                String::new(),
            ),
            ..Default::default()
        };
        for e in fs::read_dir(places.state.join("apps"))
            .map_err(io)?
            .flatten()
        {
            let package = e.file_name().to_string_lossy().into_owned();
            let v: Value = fs::read(e.path().join("app.json"))
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_default();
            if good_package(&package) && v["app"]["package"] == package {
                let asks = v["asks"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|a| Some(a.as_str()?.into()))
                    .collect();
                let k = Kept {
                    app: v["app"].clone(),
                    user: v["user"].as_u64().unwrap_or(0) as u32,
                    asks,
                    permissions: Permissions::from_json(&v["permissions"]),
                    storage: Storage::from_json(&v["storage"]),
                };
                state.apps.insert(package, k);
            }
        }
        let s = Arc::new(Self {
            places,
            android,
            files,
            state: Mutex::new(state),
            answered: Condvar::new(),
            busy: Mutex::new(()),
            lifecycle: Mutex::new(()),
        });
        s.rules();
        s.tell();
        Ok(s)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn rules(&self) {
        let s = self.state();
        let who = |(p, k): (&String, &Kept)| {
            (
                k.user,
                Who {
                    package: p.clone(),
                    storage: k.storage.clone(),
                },
            )
        };
        // Only apps that ask Android for the internet, and are not switched off
        let online = |k: &&Kept| {
            k.user > 0
                && k.permissions.state("network") == "on"
                && k.asks.contains("android.permission.INTERNET")
        };
        self.android
            .internet(s.apps.values().filter(online).map(|k| k.user).collect());
        let apps = s.apps.iter().filter(|(_, k)| k.user > 0).map(who).collect();
        let home = self
            .places
            .home
            .canonicalize()
            .unwrap_or_else(|_| self.places.home.clone());
        (self.files)(Rules {
            home,
            own: self.places.state.join("own"),
            apps,
            in_android: true,
        });
    }

    /// Rewrites the file the screens watch.
    fn tell(&self) {
        let mut s = self.state();
        s.jobs.retain(|j| {
            j.end
                .as_ref()
                .is_none_or(|e| e.1.elapsed() < FINISHED_STAYS)
        });
        let job = |j: &Job| {
            let (state, error, message) = match &j.end {
                None => ("working", "", String::new()),
                Some((Ok(()), _)) => ("done", "", String::new()),
                Some((Err(e), _)) => ("failed", e.error, e.message.clone()),
            };
            json!({"id": j.id, "what": j.what, "package": j.package, "name": j.name, "percent": j.percent, "state": state, "error": error, "message": message})
        };
        let v = json!({
            "android": {"state": s.android.0, "message": s.android.1},
            "jobs": s.jobs.iter().map(job).collect::<Vec<_>>(),
            "questions": s.questions.values().filter(|q| q.answer.is_none()).map(|q| &q.body).collect::<Vec<_>>(),
            "running": s.running.iter().map(|(p, pid)| json!({"package": p, "pid": pid})).collect::<Vec<_>>(),
            "badges": s.badges,
        });
        let _ = write_whole(&self.places.told, format!("{v}\n").as_bytes());
    }

    fn keep(&self, package: &str) -> Result<()> {
        let s = self.state();
        let Some(k) = s.apps.get(package) else {
            return Ok(());
        };
        let v = json!({"app": k.app, "user": k.user, "asks": k.asks, "permissions": k.permissions.to_json(), "storage": k.storage.to_json()});
        let dir = self.folder(package);
        fs::create_dir_all(&dir).map_err(io)?;
        write_whole(&dir.join("app.json"), v.to_string().as_bytes())
    }

    fn folder(&self, package: &str) -> PathBuf {
        self.places.state.join("apps").join(package)
    }

    fn with<T>(&self, package: &str, f: impl FnOnce(&mut Kept) -> Result<T>) -> Result<T> {
        let mut s = self.state();
        let k = s.apps.get_mut(package).ok_or_else(|| Problem {
            error: "not-found",
            message: "That app is not installed.".into(),
        })?;
        f(k)
    }

    /// One request, as the screens send it.
    pub fn ask(self: &Arc<Self>, q: &Value) -> Value {
        let r = self.answer(q);
        self.tell();
        match r {
            Ok(mut v) => {
                v["ok"] = json!(true);
                v
            }
            Err(e) => json!({"ok": false, "error": e.error, "message": e.message}),
        }
    }

    fn answer(self: &Arc<Self>, q: &Value) -> Result<Value> {
        let package = || text(q, "package");
        match text(q, "cmd")? {
            "status" => {
                let s = self.state();
                let warm_ready = matches!(s.android.0, "on" | "frozen");
                Ok(json!({
                    "android": {
                        "state": s.android.0,
                        "message": s.android.1,
                        "version": "16",
                        "warm_ready": warm_ready,
                        "warm_boot_ms": s.warm_boot_ms,
                        "last_freeze_us": s.last_freeze_us,
                        "last_thaw_us": s.last_thaw_us,
                    },
                    "apps": s.apps.len()
                }))
            }
            "inspect" => self.inspect(Path::new(text(q, "path")?)),
            "install" => self.install(text(q, "path")?.into(), false),
            "update" => self.install(text(q, "path")?.into(), true),
            "uninstall" => self.uninstall(package()?, q["keep_data"] == true),
            "list" => {
                let all: Vec<String> = self.state().apps.keys().cloned().collect();
                Ok(json!({"apps": all.iter().filter_map(|p| self.one(p).ok()).collect::<Vec<_>>()}))
            }
            "app" => {
                let p = package()?;
                let mut v = json!({"app": self.one(p)?});
                self.with(p, |k| {
                    v["permissions"] = k.permissions.list(&k.asks);
                    v["storage"] = k.storage.to_json();
                    v["log"] = k.permissions.log();
                    Ok(())
                })?;
                Ok(v)
            }
            "start" => {
                let p = package()?;
                self.with(p, |_| Ok(()))?;
                self.android_up()?;
                self.android.open(p)?;
                Ok(json!({}))
            }
            "stop" => {
                let p = package()?;
                self.with(p, |_| Ok(()))?;
                if self.android.up() {
                    self.android.end(p)?;
                }
                Ok(json!({}))
            }
            "clear-data" => {
                let p = package()?;
                self.with(p, |_| Ok(()))?;
                self.android_up()?;
                self.android.clear(p)?;
                let _ = fs::remove_dir_all(self.places.state.join("own").join(p));
                self.with(p, |k| {
                    (k.permissions, k.storage) = Default::default();
                    Ok(())
                })?;
                self.keep(p)?;
                self.rules();
                self.permit(p);
                Ok(json!({}))
            }
            "permissions" => self.with(package()?, |k| {
                Ok(json!({"permissions": k.permissions.list(&k.asks)}))
            }),
            "permission-set" => {
                let (p, id, state) = (package()?, text(q, "id")?, text(q, "state")?);
                self.with(p, |k| {
                    let asks = k.asks.clone();
                    k.permissions.set(id, state, &asks)
                })?;
                self.rules();
                self.keep(p)?;
                self.permit(p);
                self.with(p, |k| {
                    Ok(json!({"permissions": k.permissions.list(&k.asks)}))
                })
            }
            "contacts-set" => {
                let p = package()?;
                let ids = q["ids"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|i| Some(i.as_str()?.to_string()))
                    .collect();
                self.with(p, |k| {
                    k.permissions.contacts = ids;
                    Ok(())
                })?;
                self.keep(p)?;
                Ok(json!({}))
            }
            "storage" => self.with(package()?, |k| Ok(json!({"storage": k.storage.to_json()}))),
            "storage-set" => {
                let mode = share::mode(text(q, "mode")?).ok_or_else(|| Problem {
                    error: "bad-request",
                    message: "There is no such choice.".into(),
                })?;
                self.storage(package()?, |_, s| {
                    (s.mode, s.write) = (mode, mode == Mode3::All && q["write"] == true);
                    Ok(())
                })
            }
            "storage-share" => {
                let path = PathBuf::from(text(q, "path")?);
                self.storage(package()?, |home, s| {
                    s.share(home, &path, q["write"] == true, "person")
                })
            }
            "storage-unshare" => {
                let path = PathBuf::from(text(q, "path")?);
                self.storage(package()?, |_, s| s.unshare(&path))
            }
            "answer" => {
                let id = text(q, "id")?;
                let mut s = self.state();
                let Some(a) = s.questions.get_mut(id).filter(|a| a.answer.is_none()) else {
                    return problem("not-found", "Nobody is waiting for that answer any more.");
                };
                a.answer = Some(q.clone());
                self.answered.notify_all();
                Ok(json!({}))
            }
            "android-stop" => {
                let _life = self.lifecycle.lock().unwrap_or_else(|e| e.into_inner());
                self.android.stop()?;
                let mut s = self.state();
                s.android = ("off", String::new());
                s.running.clear();
                Ok(json!({}))
            }
            "android-warm" => {
                self.warm_up()?;
                let s = self.state();
                Ok(json!({
                    "state": s.android.0,
                    "warm_boot_ms": s.warm_boot_ms,
                    "last_freeze_us": s.last_freeze_us,
                }))
            }
            "android-freeze" => {
                self.freeze_now()?;
                let s = self.state();
                Ok(json!({
                    "state": s.android.0,
                    "last_freeze_us": s.last_freeze_us,
                }))
            }
            "android-thaw" => {
                self.thaw_now()?;
                let s = self.state();
                Ok(json!({
                    "state": s.android.0,
                    "last_thaw_us": s.last_thaw_us,
                }))
            }
            _ => problem("bad-request", "There is no such request."),
        }
    }

    /// Changes an app's files, and tells the file server before anything else.
    fn storage(
        &self,
        package: &str,
        f: impl FnOnce(&Path, &mut Storage) -> Result<()>,
    ) -> Result<Value> {
        let v = self.with(package, |k| {
            f(&self.places.home, &mut k.storage)?;
            Ok(json!({"storage": k.storage.to_json(), "restart": false}))
        })?;
        self.rules();
        self.keep(package)?;
        Ok(v)
    }

    fn permit(&self, package: &str) {
        let Ok(all) = self.with(package, |k| {
            Ok(permissions::for_android(&k.permissions, &k.asks))
        }) else {
            return;
        };
        if self.android.up() {
            all.into_iter()
                .for_each(|(p, yes)| self.android.permit(package, p, yes));
        }
    }

    /// Configures how long Android stays thawed with no open windows before auto-freezing.
    /// `None` (or zero duration) disables automatic idle freezing.
    pub fn set_idle_freeze(&self, after: Option<Duration>) {
        self.state().idle_freeze = after.filter(|d| !d.is_zero());
    }

    fn has_active_work(s: &State) -> bool {
        !s.running.is_empty()
            || s.jobs.iter().any(|j| j.end.is_none())
            || s.questions.values().any(|q| q.answer.is_none())
    }

    fn android_up(&self) -> Result<()> {
        let _life = self.lifecycle.lock().unwrap_or_else(|e| e.into_inner());
        if self.android.frozen() {
            let began = Instant::now();
            self.android.thaw()?;
            let elapsed = began.elapsed().as_micros() as u64;
            let mut s = self.state();
            s.android = ("on", String::new());
            s.last_active = Instant::now();
            s.last_thaw_us = Some(elapsed);
            drop(s);
            self.tell();
            return Ok(());
        }
        if self.android.up() {
            let mut s = self.state();
            s.android = ("on", String::new());
            s.last_active = Instant::now();
            return Ok(());
        }
        if !self.android.there() {
            return problem("android-not-ready", "This phone has no Android system yet.");
        }
        self.state().android = ("starting", String::new());
        self.tell();
        let began = Instant::now();
        let r = self.android.start();
        let elapsed_ms = began.elapsed().as_millis() as u64;
        {
            let mut s = self.state();
            s.android = match &r {
                Ok(()) => {
                    s.last_active = Instant::now();
                    s.warm_boot_ms = Some(elapsed_ms);
                    ("on", String::new())
                }
                Err(e) => ("failed", e.message.clone()),
            };
        }
        self.tell();
        r
    }

    /// Boots Android in the background and immediately freezes it at 0% CPU if idle.
    pub fn warm_up(&self) -> Result<()> {
        let _life = self.lifecycle.lock().unwrap_or_else(|e| e.into_inner());
        if !self.android.there() {
            return Ok(());
        }
        if self.android.frozen() {
            self.state().android = ("frozen", String::new());
            self.tell();
            return Ok(());
        }
        if self.android.up() {
            self.state().android = ("on", String::new());
            self.tell();
            return Ok(());
        }
        self.state().android = ("starting", String::new());
        self.tell();
        let began = Instant::now();
        if let Err(e) = self.android.start() {
            self.state().android = ("failed", e.message.clone());
            self.tell();
            return Err(e);
        }
        let boot_ms = began.elapsed().as_millis() as u64;
        let active = {
            let mut s = self.state();
            s.warm_boot_ms = Some(boot_ms);
            s.last_active = Instant::now();
            Self::has_active_work(&s)
        };
        if active {
            self.state().android = ("on", String::new());
            self.tell();
            return Ok(());
        }
        let f0 = Instant::now();
        match self.android.freeze() {
            Ok(()) => {
                let mut s = self.state();
                s.last_freeze_us = Some(f0.elapsed().as_micros() as u64);
                s.android = ("frozen", String::new());
            }
            Err(_) => {
                // Keep Android running if freezing fails; apps still launch instantly.
                self.state().android = ("on", String::new());
            }
        }
        self.tell();
        Ok(())
    }

    /// Freezes a running Android container immediately.
    pub fn freeze_now(&self) -> Result<()> {
        let _life = self.lifecycle.lock().unwrap_or_else(|e| e.into_inner());
        if self.android.frozen() {
            self.state().android = ("frozen", String::new());
            self.tell();
            return Ok(());
        }
        if !self.android.up() {
            return problem("android-not-ready", "Android is not running.");
        }
        let f0 = Instant::now();
        self.android.freeze()?;
        let elapsed = f0.elapsed().as_micros() as u64;
        {
            let mut s = self.state();
            s.last_freeze_us = Some(elapsed);
            s.android = ("frozen", String::new());
        }
        self.tell();
        Ok(())
    }

    /// Thaws a frozen Android container (or boots it if stopped).
    pub fn thaw_now(&self) -> Result<()> {
        self.android_up()
    }

    /// Freezes Android automatically once it has been idle with no windows open.
    /// Uses `try_lock` so it never contends with an incoming app launch.
    pub fn maybe_freeze_idle(&self) {
        let Ok(_life) = self.lifecycle.try_lock() else {
            return;
        };
        let should = {
            let s = self.state();
            let Some(limit) = s.idle_freeze else {
                return;
            };
            !Self::has_active_work(&s) && s.last_active.elapsed() >= limit
        };
        if !should || !self.android.up() || self.android.frozen() {
            return;
        }
        let f0 = Instant::now();
        if self.android.freeze().is_ok() {
            let mut s = self.state();
            s.last_freeze_us = Some(f0.elapsed().as_micros() as u64);
            s.android = ("frozen", String::new());
            drop(s);
            self.tell();
        }
    }

    fn one(&self, package: &str) -> Result<Value> {
        let (mut v, storage) = self.with(package, |k| {
            Ok((k.app.clone(), k.storage.to_json()["mode"].clone()))
        })?;
        let icon = self.folder(package).join("icon.png");
        v["icon"] = if icon.exists() {
            json!(icon)
        } else {
            json!("")
        };
        v["data_size"] = json!(size_of(&self.places.state.join("own").join(package)));
        v["running"] = json!(self.state().running.contains_key(package));
        v["storage"] = storage;
        Ok(v)
    }

    fn inspect(&self, path: &Path) -> Result<Value> {
        let work = self.work("inspect");
        let a = apk::inspect(path, &work);
        let _ = fs::remove_dir_all(&work);
        let a = a?;
        let mut icon = json!("");
        if let Some(png) = &a.icon {
            let dir = self.places.told.with_extension("icons");
            let to = dir.join(format!("{}-{}.png", &a.signer.sha256[..8], a.package));
            if fs::create_dir_all(&dir)
                .and_then(|_| fs::write(&to, png))
                .is_ok()
            {
                icon = json!(to);
            }
        }
        let (permissions, other) = permissions::wanted(&a.permissions);
        let installed = self.with(&a.package, |k| {
            Ok(json!({"version": k.app["version"], "version_code": k.app["version_code"],
                "same_signer": k.app["signer"]["sha256"] == a.signer.sha256, "newer": a.version_code > k.app["version_code"].as_u64().unwrap_or(0)}))
        });
        Ok(json!({
            "package": a.package, "name": a.name, "icon": icon, "version": a.version, "version_code": a.version_code, "size": a.size,
            "signer": {"sha256": a.signer.sha256, "name": a.signer.name}, "min_android": a.min_android, "target_android": a.target_android,
            "fits": a.why_not.is_empty(), "why_not": a.why_not, "native": a.native, "needs_google": a.needs_google,
            "permissions": permissions, "other_permissions": other, "network": "on", "installed": installed.unwrap_or(Value::Null), "warnings": a.warnings,
        }))
    }

    fn work(&self, what: &str) -> PathBuf {
        let mut s = self.state();
        s.last += 1;
        self.places
            .state
            .join("work")
            .join(format!("{what}-{}", s.last))
    }

    fn job(&self, what: &'static str, package: &str, name: &str) -> String {
        let mut s = self.state();
        s.last += 1;
        let id = format!("j{}", s.last);
        s.jobs.push(Job {
            id: id.clone(),
            what,
            package: package.into(),
            name: name.into(),
            percent: 0,
            end: None,
        });
        id
    }

    fn percent(&self, id: &str, n: u64) {
        let changed = self
            .state()
            .jobs
            .iter_mut()
            .find(|j| j.id == id)
            .is_some_and(|j| std::mem::replace(&mut j.percent, n) != n);
        if changed {
            self.tell();
        }
    }

    fn finish(&self, id: &str, r: Result<()>) {
        if let Some(j) = self.state().jobs.iter_mut().find(|j| j.id == id) {
            if r.is_ok() {
                j.percent = 100;
            }
            j.end = Some((r, Instant::now()));
        }
        self.tell();
    }

    fn install(self: &Arc<Self>, path: PathBuf, update: bool) -> Result<Value> {
        // Our own copy first: what is checked is what is installed, whatever happens to the file meanwhile
        let work = self.work("install");
        let r =
            (|| {
                fs::create_dir_all(&work).map_err(io)?;
                let file = work.join("given");
                fs::copy(&path, &file).map_err(|e| {
                    if e.kind() == std::io::ErrorKind::NotFound {
                        Problem {
                            error: "not-found",
                            message: "That file is not there any more.".into(),
                        }
                    } else {
                        io(e)
                    }
                })?;
                let app = apk::inspect(&file, &work.join("parts"))?;
                if !app.why_not.is_empty() {
                    return problem("not-for-this-phone", app.why_not.clone());
                }
                let old = self.with(&app.package, |k| {
                    Ok((
                        k.app["signer"]["sha256"] == app.signer.sha256,
                        k.app["version_code"].as_u64().unwrap_or(0),
                    ))
                });
                match (old, update) {
                    (Ok(_), false) => {
                        return problem("already-installed", "This app is installed already.")
                    }
                    (Ok((false, _)), true) => return problem(
                        "other-signer",
                        "This is not from the maker of the installed app, so it was not installed.",
                    ),
                    (Ok((true, v)), true) if v > app.version_code => {
                        return problem("older", "The installed one is newer.")
                    }
                    (Err(e), true) => return Err(e),
                    _ => {}
                }
                Ok(app)
            })();
        let app = match r {
            Ok(a) => a,
            Err(e) => {
                let _ = fs::remove_dir_all(&work);
                return Err(e);
            }
        };
        let id = self.job(
            if update { "update" } else { "install" },
            &app.package,
            &app.name,
        );
        let (me, job) = (self.clone(), id.clone());
        std::thread::spawn(move || {
            let r = me.install_now(&app, &job);
            let _ = fs::remove_dir_all(&work);
            me.finish(&job, r);
        });
        Ok(json!({"job": id}))
    }

    fn install_now(&self, a: &App, job: &str) -> Result<()> {
        let _one = self.busy.lock().unwrap_or_else(|e| e.into_inner());
        self.percent(job, 5);
        self.android_up()?;
        self.percent(job, 20);
        let all: u64 = a
            .files
            .iter()
            .filter_map(|f| f.metadata().ok())
            .map(|m| m.len())
            .sum();
        self.android.install(&a.files, &mut |n| {
            self.percent(job, 20 + n * 60 / all.max(1))
        })?;
        self.percent(job, 85);
        let Some(user) = self.android.user(&a.package) else {
            return problem("failed", "Android did not install it.");
        };
        let dir = self.folder(&a.package);
        fs::create_dir_all(&dir).map_err(io)?;
        if let Some(png) = &a.icon {
            write_whole(&dir.join("icon.png"), png)?;
        }
        {
            let mut s = self.state();
            let k = s.apps.entry(a.package.clone()).or_default();
            let first = k.app["installed_at"].as_u64().unwrap_or_else(now);
            k.app = json!({"package": a.package, "name": a.name, "version": a.version, "version_code": a.version_code, "installed_at": first,
                "updated_at": now(), "app_size": all, "signer": {"sha256": a.signer.sha256, "name": a.signer.name}});
            (k.user, k.asks) = (user, a.permissions.clone());
        }
        self.keep(&a.package)?;
        self.rules();
        self.permit(&a.package);
        self.desktop(&a.package, &a.name)
    }

    /// So that it is on home, in search and in recents like any other app.
    fn desktop(&self, package: &str, name: &str) -> Result<()> {
        fs::create_dir_all(&self.places.desktop).map_err(io)?;
        let icon = self.folder(package).join("icon.png");
        let icon = if icon.exists() {
            icon.display().to_string()
        } else {
            "application-x-executable".into()
        };
        let name: String = name
            .chars()
            .filter(|c| !c.is_control())
            .collect::<String>()
            .replace('\\', "\\\\");
        let t = format!(
            "[Desktop Entry]\nType=Application\nName={name}\nExec=/usr/lib/osmund/android-apps start {package}\nIcon={icon}\n\
             StartupWMClass=android.{package}\nTerminal=false\nCategories=Utility;\nX-OSmund-Android={package}\n"
        );
        write_whole(
            &self
                .places
                .desktop
                .join(format!("android.{package}.desktop")),
            t.as_bytes(),
        )
    }

    fn uninstall(self: &Arc<Self>, package: &str, keep: bool) -> Result<Value> {
        let name = self.with(package, |k| {
            Ok(k.app["name"].as_str().unwrap_or("").to_string())
        })?;
        let id = self.job("uninstall", package, &name);
        let (me, job, package) = (self.clone(), id.clone(), package.to_string());
        std::thread::spawn(move || {
            let r = (|| {
                let _one = me.busy.lock().unwrap_or_else(|e| e.into_inner());
                me.percent(&job, 10);
                me.android_up()?;
                me.percent(&job, 50);
                me.android.uninstall(&package, keep)?;
                // From here it is gone, whatever else happens
                me.state().apps.remove(&package);
                me.rules();
                let _ =
                    fs::remove_file(me.places.desktop.join(format!("android.{package}.desktop")));
                let _ = fs::remove_dir_all(me.folder(&package));
                if !keep {
                    let _ = fs::remove_dir_all(me.places.state.join("own").join(&package));
                }
                Ok(())
            })();
            me.finish(&job, r);
        });
        Ok(json!({"job": id}))
    }

    /// Puts a question to the person and waits. None is "no": no answer came, or the app is gone.
    pub fn question(&self, kind: &str, package: &str, more: Value) -> Option<Value> {
        let name = self.with(package, |k| Ok(k.app["name"].clone())).ok()?;
        let icon = self.folder(package).join("icon.png");
        let id = {
            let mut s = self.state();
            s.last += 1;
            let id = format!("q{}", s.last);
            let mut body = json!({"id": id, "kind": kind, "package": package, "name": name, "icon": if icon.exists() { json!(icon) } else { json!("") }});
            for (k, v) in more.as_object().into_iter().flatten() {
                body[k] = v.clone();
            }
            s.questions
                .insert(id.clone(), Question { body, answer: None });
            id
        };
        self.tell();
        let end = Instant::now() + ANSWER_WAIT;
        let mut s = self.state();
        while s.questions.get(&id).is_some_and(|q| q.answer.is_none()) && Instant::now() < end {
            let wait = end.saturating_duration_since(Instant::now());
            s = self
                .answered
                .wait_timeout(s, wait)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        let a = s.questions.remove(&id).and_then(|q| q.answer);
        drop(s);
        self.tell();
        a
    }

    /// An app wants to use something. Asks the person if that is what was chosen.
    pub fn may(&self, package: &str, id: &str) -> bool {
        let Ok(state) = self.with(package, |k| Ok(k.permissions.state(id).to_string())) else {
            return false;
        };
        let yes = match state.as_str() {
            "on" | "while-using" | "always" | "chosen" => true,
            "ask" => match self
                .question("permission", package, json!({"permission": id}))
                .and_then(|a| Some(a["choice"].as_str()?.to_string()))
                .as_deref()
            {
                Some("once") => true,
                Some(s @ ("always" | "while-using" | "no")) => {
                    let s = if id == "notifications" && s != "no" {
                        "on"
                    } else {
                        s
                    };
                    let kept = self.with(package, |k| {
                        let asks = k.asks.clone();
                        k.permissions
                            .set(id, s, &asks)
                            .or_else(|_| k.permissions.set(id, "while-using", &asks))
                    });
                    let _ = kept.and_then(|_| self.keep(package));
                    s != "no"
                }
                _ => false,
            },
            _ => false,
        };
        if yes {
            let _ = self.with(package, |k| {
                k.permissions.used(id, now());
                Ok(())
            });
            let _ = self.keep(package);
        }
        yes
    }

    /// Android's own file picker, answered by ours. What was picked is shared with the app, and can be taken
    /// back like anything else. Gives back where the app finds it.
    pub fn pick(&self, package: &str, want: Value) -> Vec<PathBuf> {
        let write = want["write"] == true;
        let Some(a) = self.question("pick-files", package, want) else {
            return vec![];
        };
        let picked: Vec<PathBuf> = a["paths"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| p.as_str().map(Into::into))
            .collect();
        let r = self.with(package, |k| {
            picked
                .iter()
                .for_each(|p| drop(k.storage.share(&self.places.home, p, write, "picker")));
            let real = picked.iter().filter_map(|p| p.canonicalize().ok());
            let name = |p: PathBuf| {
                k.storage
                    .shared
                    .iter()
                    .find(|s| s.path == p)
                    .map(|s| Path::new(share::PHONE).join(&s.name))
            };
            Ok(real.filter_map(name).collect())
        });
        self.rules();
        let _ = self.keep(package);
        r.unwrap_or_default()
    }

    /// "Save as": a new file where the person said. One that exists is never written over.
    pub fn save(&self, package: &str, suggested: &str, types: Value) -> Result<PathBuf> {
        let a = self.question(
            "save-file",
            package,
            json!({"suggested": suggested, "types": types}),
        );
        let Some(path) = a.and_then(|a| a["paths"][0].as_str().map(PathBuf::from)) else {
            return problem("refused", "Nothing was chosen.");
        };
        fs::File::options()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::AlreadyExists => Problem {
                    error: "refused",
                    message: "There is a file of that name already.".into(),
                },
                _ => io(e),
            })?;
        let shared = self.with(package, |k| {
            k.storage.share(&self.places.home, &path, true, "picker")
        });
        if let Err(e) = shared {
            let _ = fs::remove_file(&path);
            return Err(e);
        }
        self.rules();
        self.keep(package)?;
        let real = path.canonicalize().map_err(io)?;
        self.with(package, |k| {
            Ok(k.storage
                .shared
                .iter()
                .find(|s| s.path == real)
                .map(|s| Path::new(share::PHONE).join(&s.name))
                .unwrap_or_default())
        })
    }

    pub fn look_after(&self) {
        self.android.look_after();
    }

    pub fn windows(&self, running: BTreeMap<String, u32>) {
        let mut s = self.state();
        let changed = s.running != running;
        let had = !s.running.is_empty();
        let has = !running.is_empty();
        if changed {
            s.running = running;
        }
        if has || (had && !has) {
            s.last_active = Instant::now();
        }
        drop(s);
        if changed {
            self.tell();
        }
    }
}
