//! The service behind one Files page. The page sends requests through `files ask`; what happens comes
//! back as lines of JSON on our output.
//!
//! Flea answers in its own time, and row numbers mean nothing once a folder is listed again. So every
//! listing has a number of ours (`serial`), rows are taken only for the listing they belong to, and
//! anything done to a file names its whole path.

use std::collections::{HashSet, VecDeque};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::engine::Engine;
use crate::places::{self, Places};
use crate::sound::Player;
use crate::text::Text;
use crate::trash::{self, Bin};
use crate::words::{self, Calendar};
use crate::{apps, names, photos, picture};

type Then = Box<dyn FnOnce(&mut Serve) + Send>;
type WithPaths = Box<dyn FnOnce(&mut Serve, Vec<String>)>;

pub enum Heard {
    Flea(Value),
    FleaGone,
    Ask(Value),
    /// Work done on another thread, and what to do with it
    Did(Then),
}

/// How long the service waits for the page to come back
const STAY: Duration = Duration::from_secs(30);
/// Changes in a folder come in bursts
const SETTLE: Duration = Duration::from_millis(250);
const LINES: usize = 200;

fn runtime() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from)
}

fn socket(name: &str) -> Result<PathBuf, String> {
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_lowercase()) {
        return Err("A page's name is small letters only".into());
    }
    Ok(runtime().join(format!("osmund-files-{name}.sock")))
}

/// Hands a request to the page's service. It may still be starting.
pub fn ask(line: &str) -> Result<Value, String> {
    let v: Value = serde_json::from_str(line.trim()).map_err(|e| e.to_string())?;
    let at = socket(v["to"].as_str().unwrap_or(""))?;
    for _ in 0..100 {
        if let Ok(mut s) = UnixStream::connect(&at) {
            writeln!(s, "{v}").map_err(|e| e.to_string())?;
            let mut reply = String::new();
            BufReader::new(s)
                .read_line(&mut reply)
                .map_err(|e| e.to_string())?;
            return serde_json::from_str(&reply).map_err(|e| e.to_string());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Err("The files service isn't running".into())
}

pub fn run(name: &str) -> Result<(), String> {
    let at = socket(name)?;
    // We belong to the shell, and go when it does
    let _ = rustix::process::set_parent_process_death_signal(Some(rustix::process::Signal::TERM));
    let (tell, heard) = channel();
    let flea = Engine::start(tell.clone()).map_err(|_| "Flea isn't installed".to_string());
    let _ = fs::remove_file(&at);
    let listener = UnixListener::bind(&at).map_err(|e| e.to_string())?;
    let _ = fs::set_permissions(&at, fs::Permissions::from_mode(0o600));
    let to = tell.clone();
    std::thread::spawn(move || {
        for s in listener.incoming().flatten() {
            let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
            let mut line = String::new();
            if BufReader::new(&s).read_line(&mut line).is_err() {
                continue;
            }
            let ok = serde_json::from_str(&line).is_ok_and(|v| to.send(Heard::Ask(v)).is_ok());
            let _ = writeln!(&s, "{}", json!({ "ok": ok }));
        }
    });
    let folder = runtime().join(format!("osmund-files-{name}"));
    let _ = fs::remove_dir_all(&folder);
    let mut serve = Serve::new(folder, tell);
    match flea {
        Ok(flea) => serve.flea = Some(flea),
        Err(why) => serve.say(json!({ "e": "broken", "text": why })),
    }
    serve.follow(&heard);
    let _ = fs::remove_file(&at);
    let _ = fs::remove_dir_all(&serve.folder);
    Ok(())
}

#[derive(Clone, Copy, PartialEq)]
enum Shows {
    Nothing,
    Folder,
    Search,
    /// Rows we have ourselves
    Recent,
    Trash,
}

/// What of a listing has not come yet
#[derive(Clone, Copy, PartialEq)]
enum Wait {
    No,
    /// `listed`, then its first rows
    Listed,
    Rows,
    /// The rows that were in view before the folder changed
    Window,
}

/// What the page is looking at.
struct View {
    shows: Shows,
    /// The page's own number for it
    page: u64,
    path: String,
    serial: u64,
    wait: Wait,
    /// The page has had it once: this is the same place after a change
    again: bool,
    n: usize,
    stamp: u64,
    local: bool,
    write: bool,
    seen: (usize, usize),
    own: Vec<Value>,
}

struct Put {
    moving: bool,
    paths: Vec<String>,
    dest: String,
    fat: bool,
}

enum Job {
    Trash(Vec<String>),
    Undo,
    Folder { path: String, name: String },
    Rename { path: String, to: String },
    Put(Put),
}

struct Doing {
    job: Job,
    id: u64,
    /// Flea's number for it, for Cancel
    flea: Option<u64>,
    why: String,
}

struct Settings {
    grid: bool,
    sort: String,
    desc: bool,
    system: bool,
}

type Small = Arc<(Mutex<Vec<(String, u32)>>, Condvar)>;

pub struct Serve {
    flea: Option<Engine>,
    tell: Sender<Heard>,
    places: Places,
    calendar: Calendar,
    folder: PathBuf,
    settings: Settings,
    view: View,
    serial: u64,
    searching: String,
    relist: Option<Instant>,
    jobs: VecDeque<Job>,
    doing: Option<Doing>,
    /// A question about names that are taken, waiting for its answer
    asked: bool,
    wants_paths: VecDeque<WithPaths>,
    small: Small,
    open: Arc<Mutex<Option<(PathBuf, picture::Open)>>>,
    looking: u64,
    shown: Vec<PathBuf>,
    photos: Arc<Vec<photos::Photo>>,
    photos_no: u64,
    text: Option<Text>,
    player: Option<Player>,
    ticked: Instant,
    leave: Option<Instant>,
    over: bool,
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}

/// The shell's numbers are often floating.
fn number(v: &Value, key: &str) -> u64 {
    v[key]
        .as_u64()
        .or_else(|| v[key].as_f64().map(|f| f.max(0.0) as u64))
        .unwrap_or(0)
}

fn list(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p.as_str())
        .map(String::from)
        .collect()
}

fn things(paths: &[String]) -> String {
    match paths {
        [one] => format!("“{}”", names::shown(names::last(one))),
        more => format!("{} items", more.len()),
    }
}

impl Serve {
    fn new(folder: PathBuf, tell: Sender<Heard>) -> Self {
        let places = Places::here();
        let cache = std::env::var_os("XDG_CACHE_HOME")
            .map_or_else(|| places.home.join(".cache"), PathBuf::from);
        let kept = cache.join("osmund/files");
        let small = Small::default();
        picture::tidy(&kept);
        // Half the cores: the other half draws
        let half = std::thread::available_parallelism().map_or(1, |n| n.get() / 2);
        for _ in 0..half.clamp(1, 4) {
            small_worker(Arc::clone(&small), kept.clone(), tell.clone());
        }
        Self {
            flea: None,
            tell,
            calendar: Calendar::here(),
            folder,
            settings: Settings::read(&places.home),
            places,
            view: View {
                shows: Shows::Nothing,
                page: 0,
                path: String::new(),
                serial: 0,
                wait: Wait::No,
                again: false,
                n: 0,
                stamp: 0,
                local: true,
                write: false,
                seen: (0, 60),
                own: vec![],
            },
            serial: 0,
            searching: String::new(),
            relist: None,
            jobs: VecDeque::new(),
            doing: None,
            asked: false,
            wants_paths: VecDeque::new(),
            small,
            open: Arc::default(),
            looking: 0,
            shown: vec![],
            photos: Arc::default(),
            photos_no: 0,
            text: None,
            player: None,
            ticked: Instant::now(),
            leave: None,
            over: false,
        }
    }

    fn say(&mut self, v: Value) {
        let mut out = std::io::stdout().lock();
        // Nobody is listening any more
        if writeln!(out, "{v}").and_then(|()| out.flush()).is_err() {
            self.over = true;
        }
    }

    fn note(&mut self, words: impl Into<String>) {
        self.say(json!({ "e": "note", "text": words.into() }));
    }

    fn flea(&mut self, request: &Value) {
        if let Some(f) = &mut self.flea {
            f.ask(request);
        }
    }

    /// Does something slow elsewhere, then `after` here.
    fn aside<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
        after: impl FnOnce(&mut Self, T) + Send + 'static,
    ) {
        let tell = self.tell.clone();
        std::thread::spawn(move || {
            let got = work();
            let _ = tell.send(Heard::Did(Box::new(move |s| after(s, got))));
        });
    }

    fn follow(&mut self, heard: &Receiver<Heard>) {
        while !self.over {
            let tick = self
                .player
                .as_ref()
                .filter(|p| p.playing())
                .map(|_| self.ticked + Duration::from_millis(500));
            let next = [self.relist, tick, self.leave].into_iter().flatten().min();
            let wait = next.map_or(Duration::from_secs(3600), |n| {
                n.saturating_duration_since(Instant::now())
            });
            match heard.recv_timeout(wait) {
                Ok(Heard::Flea(v)) => self.flea_said(&v),
                Ok(Heard::Ask(v)) => self.asked_for(&v),
                Ok(Heard::Did(then)) => then(self),
                Ok(Heard::FleaGone) => {
                    self.say(json!({ "e": "broken", "text": "The files engine stopped" }));
                    return;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            let now = Instant::now();
            if self.relist.is_some_and(|t| t <= now) {
                self.relist = None;
                self.list_again();
            }
            if tick.is_some_and(|t| t <= now) {
                self.tick();
            }
            if self.leave.is_some_and(|t| t <= now) {
                if self.doing.is_none() && self.jobs.is_empty() {
                    return;
                }
                self.leave = Some(now + STAY);
            }
        }
    }

    // ---- What the page asks for

    fn asked_for(&mut self, v: &Value) {
        self.leave = None;
        let path = text(v, "path").to_string();
        match text(v, "cmd") {
            "start" => self.start(),
            "go" => self.go(number(v, "page"), &path),
            "recent" => self.recent(number(v, "page")),
            "trash" => self.show_trash(number(v, "page"), false),
            "search" => self.search(number(v, "page"), &path, text(v, "text")),
            "rows" => self.rows_wanted(
                number(v, "v"),
                number(v, "from") as usize,
                number(v, "count") as usize,
            ),
            "again" => self.list_again(),
            "set" => self.set(text(v, "name"), &v["value"]),
            "small" => {
                let side = (number(v, "side") as u32).clamp(16, 1024);
                // The last one asked for is made first, so the order is turned round
                let want = list(&v["paths"])
                    .into_iter()
                    .rev()
                    .map(|p| (p, side))
                    .collect();
                *self.small.0.lock().unwrap_or_else(|e| e.into_inner()) = want;
                self.small.1.notify_all();
            }
            "still" => {
                let gone: Vec<String> = list(&v["paths"])
                    .into_iter()
                    .filter(|p| fs::symlink_metadata(names::real(p)).is_err())
                    .collect();
                if !gone.is_empty() {
                    self.say(json!({ "e": "gone", "paths": gone }));
                }
            }
            "delete" => self.with_paths(v, |s, paths| s.job(Job::Trash(paths))),
            "undo" => self.job(Job::Undo),
            "folder" => self.job(Job::Folder {
                path,
                name: text(v, "name").trim().into(),
            }),
            "rename" => self.job(Job::Rename {
                path,
                to: text(v, "name").trim().into(),
            }),
            "put" => {
                let (moving, dest) = (v["move"] == true, text(v, "dest").to_string());
                self.job(Job::Put(Put {
                    moving,
                    paths: list(&v["paths"]),
                    dest,
                    fat: false,
                }));
            }
            "pick" => self.with_paths(v, |s, paths| {
                s.say(json!({ "e": "picked", "paths": paths }))
            }),
            "taken" => self.answered(text(v, "how")),
            "cancel" => {
                if let Some(id) = self.doing.as_ref().and_then(|d| d.flea) {
                    self.flea(&json!({ "c": "transfercancel", "id": id }));
                }
            }
            "restore" => self.with_paths(v, |s, paths| s.out_of_trash(paths, true)),
            "erase" => self.with_paths(v, |s, paths| s.out_of_trash(paths, false)),
            "empty" => {
                let bins = self.bins();
                self.aside(
                    move || {
                        trash::list(&bins)
                            .iter()
                            .filter_map(|g| trash::erase(&bins, &g.held).err())
                            .collect::<Vec<_>>()
                    },
                    |s, wrong| s.trashed(wrong, "The Trash is empty".into()),
                );
            }
            "open" => self.open_file(&path),
            "picture" => self.show_picture(
                &path,
                None,
                number(v, "wide") as u32,
                number(v, "high") as u32,
            ),
            "part" => {
                let share = |k: &str| v[k].as_f64().unwrap_or(0.0);
                self.show_picture(
                    &path,
                    Some([share("x"), share("y"), share("w"), share("h")]),
                    number(v, "wide") as u32,
                    number(v, "high") as u32,
                );
            }
            "photos" => self.look_for_photos(names::real(&path)),
            "shots" => self.shots(number(v, "v"), number(v, "from"), number(v, "count")),
            "edit" => {
                let n = |i: usize| v["part"][i].as_f64().unwrap_or(0.0);
                let (from, turn) = (names::real(&path), number(v, "turn"));
                let part = [n(0), n(1), n(2), n(3)];
                self.aside(
                    move || photos::edited(&from, turn, part),
                    |s, made| {
                        let v = match made {
                            Ok(to) => {
                                json!({"e": "edited", "ok": true, "path": names::tell(&to)})
                            }
                            Err(e) => json!({"e": "edited", "ok": false, "text": e}),
                        };
                        s.say(v);
                    },
                );
            }
            "text" => self.show_text(path, number(v, "columns") as usize),
            "lines" => self.lines(number(v, "from") as usize),
            "sound" => self.sound(&path, text(v, "do"), v["at"].as_f64().unwrap_or(0.0)),
            "shut" => self.shut(),
            "devices" => self.aside(apps::devices, |s, d| {
                s.say(json!({ "e": "devices", "on": d["on"], "devices": d["devices"] }))
            }),
            "send" => {
                let (to, name) = (text(v, "device").to_string(), text(v, "name").to_string());
                self.with_paths(v, move |s, paths| s.send(paths, to, name));
            }
            "clip" => self.with_paths(v, |s, paths| {
                let what = things(&paths);
                let paths: Vec<_> = paths.iter().map(|p| names::real(p)).collect();
                s.aside(
                    move || apps::clip(&paths),
                    move |s, r| {
                        s.note(r.map_or_else(
                            |e| e,
                            |()| format!("{what} can now be pasted in another app"),
                        ));
                    },
                );
            }),
            what @ ("mount" | "unmount") => {
                let (what, id) = (what.to_string(), text(v, "id").to_string());
                if !self.places.drives().iter().any(|d| d.id == id) {
                    self.note("That drive isn't here any more");
                    return;
                }
                let on = what == "mount";
                let drive = id.clone();
                self.aside(
                    move || places::udisks(&what, &drive),
                    move |s, r| {
                        match r {
                            Err(e) => s.note(e),
                            Ok(()) if !on => s.note("It's safe to unplug now"),
                            Ok(()) => {
                                let path = s
                                    .places
                                    .drives()
                                    .into_iter()
                                    .find(|d| d.id == id)
                                    .and_then(|d| d.path);
                                if let Some(p) = path {
                                    s.say(json!({ "e": "mounted", "path": names::tell(&p) }));
                                }
                            }
                        }
                        s.start();
                    },
                );
            }
            "leave" => {
                self.shut();
                self.leave = Some(Instant::now() + STAY);
            }
            _ => {}
        }
    }

    /// The files a request is about: named one by one, or all in view but some.
    fn with_paths(&mut self, v: &Value, then: impl FnOnce(&mut Self, Vec<String>) + 'static) {
        if v["all"] != true {
            let paths = list(&v["paths"]);
            if !paths.is_empty() {
                then(self, paths);
            }
            return;
        }
        let but: HashSet<String> = list(&v["except"]).into_iter().collect();
        let then = move |s: &mut Self, mut paths: Vec<String>| {
            paths.retain(|p| !but.contains(p));
            if !paths.is_empty() {
                then(s, paths);
            }
        };
        if matches!(self.view.shows, Shows::Recent | Shows::Trash) {
            let paths = self
                .view
                .own
                .iter()
                .map(|r| text(r, "p").to_string())
                .collect();
            then(self, paths);
            return;
        }
        if number(v, "v") != self.view.stamp {
            self.note("The folder has just changed. Try again");
            return;
        }
        let rows: Vec<usize> = (0..self.view.n).collect();
        self.wants_paths.push_back(Box::new(then));
        self.flea(&json!({ "c": "paths", "rows": rows, "listing": self.view.stamp }));
    }

    fn start(&mut self) {
        let (free, all) = self.places.space();
        let folders: Vec<Value> = self
            .places
            .folders()
            .iter()
            .map(|p| json!({ "id": p.id, "name": p.name, "path": names::tell(&p.path) }))
            .collect();
        let drives: Vec<Value> = self
            .places
            .drives()
            .iter()
            .map(places::Drive::tell)
            .collect();
        let trash = trash::count(&self.bins());
        let s = &self.settings;
        let v = json!({
            "e": "start", "home": names::tell(&self.places.home), "places": folders, "drives": drives,
            "free": format!("{} free of {}", words::size(free), words::size(all)),
            "used": if all == 0 { 0.0 } else { (all - free.min(all)) as f64 / all as f64 },
            "trash": trash, "grid": s.grid, "sort": s.sort, "desc": s.desc, "system": s.system,
        });
        self.say(v);
    }

    fn set(&mut self, name: &str, value: &Value) {
        let s = &mut self.settings;
        match name {
            "grid" => s.grid = value == true,
            "system" => s.system = value == true,
            "desc" => s.desc = value == true,
            "sort" if ["name", "date", "size", "kind"].contains(&value.as_str().unwrap_or("")) => {
                s.sort = value.as_str().unwrap_or("name").into();
            }
            _ => return,
        }
        s.write(&self.places.home);
        self.start();
        if matches!(name, "sort" | "desc" | "system") && self.view.shows == Shows::Folder {
            self.view.seen = (0, self.view.seen.1);
            self.list_again();
        }
    }

    // ---- What is in view

    fn view(&mut self, shows: Shows, page: u64, path: &str) {
        self.serial += 1;
        self.relist = None;
        self.view = View {
            shows,
            page,
            path: path.into(),
            serial: self.serial,
            wait: Wait::Listed,
            again: false,
            n: 0,
            stamp: 0,
            local: true,
            write: false,
            seen: (0, 60),
            own: vec![],
        };
    }

    fn wrong(&mut self, words: &str) {
        self.view.wait = Wait::No;
        self.view.shows = Shows::Nothing;
        let v = json!({ "e": "wrong", "page": self.view.page, "path": self.view.path, "title": self.title(), "crumbs": self.crumbs(), "text": words });
        self.say(v);
    }

    fn go(&mut self, page: u64, path: &str) {
        self.view(Shows::Folder, page, path);
        self.searching.clear();
        let real = names::real(path);
        if !path.starts_with('/') {
            return self.wrong("That isn't a folder");
        }
        // One of the usual folders that nobody has needed yet
        if !real.exists() && self.places.folders().iter().any(|p| p.path == real) {
            let _ = fs::create_dir_all(&real);
        }
        if !self.settings.system && !self.places.mine(&real) {
            return self.wrong("This folder belongs to the system. To look in it, turn on Show system files in the settings of Files");
        }
        self.ask_list(self.view.seen.1);
    }

    fn ask_list(&mut self, first: usize) {
        let s = &self.settings;
        let request = json!({
            "c": "list", "path": names::to_flea(&self.view.path), "first": first, "hidden": s.system,
            "by": s.sort, "desc": s.desc, "pickerGen": self.view.serial,
        });
        self.flea(&request);
    }

    /// The same place, after something changed in it. The page keeps where it was.
    fn list_again(&mut self) {
        match self.view.shows {
            Shows::Folder => {
                self.serial += 1;
                self.view.serial = self.serial;
                self.view.wait = Wait::Listed;
                let first = if self.view.seen.0 == 0 {
                    self.view.seen.1
                } else {
                    0
                };
                self.ask_list(first);
            }
            Shows::Recent => self.recent(self.view.page),
            Shows::Trash => self.show_trash(self.view.page, true),
            // A search follows changes by itself
            Shows::Search | Shows::Nothing => {}
        }
    }

    fn search(&mut self, page: u64, path: &str, words: &str) {
        self.view(Shows::Search, page, path);
        if self.searching != path {
            self.searching = path.into();
            self.flea(&json!({ "c": "searchopen", "path": names::to_flea(path), "hidden": self.settings.system, "folder": names::to_flea(path) }));
        }
        self.flea(
            &json!({ "c": "searchquery", "query": words, "gen": self.view.serial, "count": 60 }),
        );
    }

    fn recent(&mut self, page: u64) {
        let (again, seen) = (
            self.view.shows == Shows::Recent && self.view.page == page,
            self.view.seen,
        );
        self.view(Shows::Recent, page, "");
        if again {
            (self.view.again, self.view.seen) = (true, seen);
        }
        self.searching.clear();
        let (serial, places) = (
            self.serial,
            Places {
                home: self.places.home.clone(),
                root: self.places.root.clone(),
            },
        );
        self.aside(move || places.recent(200), move |s, found| {
            if s.view.serial != serial {
                return;
            }
            let at = now();
            let rows = found.iter().map(|(path, size, when)| {
                let p = names::tell(path);
                let kind = words::kind(names::last(&p));
                json!({ "n": names::shown(names::last(&p)), "p": p, "d": false, "k": kind, "t": kind == "picture",
                        "s": format!("{}, {}", words::size(*size), s.calendar.when(*when, at)), "w": s.where_is(names::parent(&p)) })
            }).collect();
            s.own_rows(rows);
        });
    }

    fn bins(&self) -> Vec<Bin> {
        trash::bins(
            &self.places.home,
            self.places.drives().into_iter().filter_map(|d| d.path),
        )
    }

    fn show_trash(&mut self, page: u64, again: bool) {
        let seen = self.view.seen;
        self.view(Shows::Trash, page, "");
        if again {
            (self.view.again, self.view.seen) = (true, seen);
        }
        self.searching.clear();
        let at = now();
        let rows = trash::list(&self.bins()).iter().map(|g| {
            let from = names::tell(&g.from);
            let kind = words::kind(names::last(&from));
            let size = if g.folder { "Folder".into() } else { words::size(g.size) };
            json!({ "n": names::shown(names::last(&from)), "p": names::tell(&g.held), "d": g.folder, "k": kind, "t": !g.folder && kind == "picture",
                    "s": format!("{size}, {}", self.calendar.written(&g.deleted, at)), "w": self.where_is(names::parent(&from)) })
        }).collect();
        self.own_rows(rows);
    }

    fn own_rows(&mut self, rows: Vec<Value>) {
        self.view.n = rows.len();
        self.view.own = rows;
        self.view.stamp = self.view.serial;
        self.view.wait = Wait::No;
        let (from, count) = if self.view.again {
            self.view.seen
        } else {
            (0, 60)
        };
        self.tell_list(
            from,
            self.view
                .own
                .iter()
                .skip(from)
                .take(count)
                .cloned()
                .collect(),
        );
    }

    fn rows_wanted(&mut self, stamp: u64, from: usize, count: usize) {
        let count = count.min(300);
        self.view.seen = (from, count.max(20));
        // The rows of a listing that is gone, or is just coming
        if stamp != self.view.stamp || self.view.wait != Wait::No {
            return;
        }
        if matches!(self.view.shows, Shows::Recent | Shows::Trash) {
            let rows: Vec<Value> = self
                .view
                .own
                .iter()
                .skip(from)
                .take(count)
                .cloned()
                .collect();
            self.say(json!({ "e": "rows", "v": stamp, "from": from, "rows": rows }));
        } else {
            self.flea(&json!({ "c": "window", "start": from, "count": count }));
        }
    }

    fn tell_list(&mut self, from: usize, rows: Vec<Value>) {
        let view = &self.view;
        let kind = match view.shows {
            Shows::Search => "search",
            Shows::Recent => "recent",
            Shows::Trash => "trash",
            _ => "folder",
        };
        let v = json!({
            "e": "list", "page": view.page, "kind": kind, "path": view.path, "title": self.title(), "crumbs": self.crumbs(),
            "n": view.n, "v": view.stamp, "again": view.again, "write": view.write, "from": from, "rows": rows,
        });
        self.view.again = true;
        self.say(v);
    }

    fn title(&self) -> String {
        match self.view.shows {
            Shows::Recent => "Recent".into(),
            Shows::Trash => "Trash".into(),
            _ => self
                .crumbs()
                .last()
                .map_or_else(String::new, |c| text(c, "name").to_string()),
        }
    }

    /// The way to a folder, from a place people know.
    fn crumbs(&self) -> Vec<Value> {
        let path = names::real(&self.view.path);
        if self.view.path.is_empty() {
            return vec![];
        }
        let mut tops = vec![(self.places.home.clone(), "Phone".to_string())];
        tops.extend(
            self.places
                .drives()
                .into_iter()
                .filter_map(|d| Some((d.path?, d.name))),
        );
        tops.push(("/".into(), "System".into()));
        let Some((top, name)) = tops.into_iter().find(|(t, _)| path.starts_with(t)) else {
            return vec![];
        };
        let mut out = vec![json!({ "name": name, "path": names::tell(&top) })];
        let mut at = top.clone();
        for part in path
            .strip_prefix(&top)
            .into_iter()
            .flat_map(Path::components)
        {
            at.push(part);
            let told = names::tell(&at);
            out.push(json!({ "name": names::shown(names::last(&told)), "path": told }));
        }
        out
    }

    /// A folder in a few words, for a file seen somewhere else.
    fn where_is(&self, folder: &str) -> String {
        let real = names::real(folder);
        if real == self.places.home {
            return "Phone".into();
        }
        match real.strip_prefix(&self.places.home) {
            Ok(rest) => names::tell(rest)
                .split('/')
                .map(names::shown)
                .collect::<Vec<_>>()
                .join(" › "),
            Err(_) => names::shown(names::last(folder)),
        }
    }

    fn row(&self, r: &Value, at: i64) -> Value {
        let raw = names::from_flea(text(r, "n"));
        let name = names::last(&raw).to_string();
        // A link to a folder opens like one
        let folder = r["d"] == true || text(r, "i") == "folder";
        let path = format!("{}/{raw}", self.view.path.trim_end_matches('/'));
        let kind = words::kind(&name);
        let when = self.calendar.when(r["m"].as_i64().unwrap_or(0), at);
        let about = if number(r, "p") == 0 {
            // It went while we looked
            String::new()
        } else if folder {
            let n = if self.view.local {
                inside(&names::real(&path), self.settings.system)
            } else {
                None
            };
            n.map_or_else(
                || when.clone(),
                |n| {
                    if n > 999 {
                        format!("Over 999 items, {when}")
                    } else {
                        format!(
                            "{}, {when}",
                            if n == 0 {
                                "Empty".into()
                            } else {
                                words::count(n, "item")
                            }
                        )
                    }
                },
            )
        } else {
            format!("{}, {when}", words::size(number(r, "s")))
        };
        let mut v = json!({ "n": names::shown(&name), "p": path, "d": folder, "k": kind, "t": !folder && kind == "picture", "s": about });
        if self.view.shows == Shows::Search {
            v["w"] = self.where_is(names::parent(&path)).into();
        }
        v
    }

    // ---- What Flea says

    fn flea_said(&mut self, v: &Value) {
        match text(v, "t") {
            "listed" => {
                let mine = match self.view.shows {
                    Shows::Folder => v["pickerGen"] == self.view.serial,
                    Shows::Search => v["gen"] == self.view.serial,
                    _ => false,
                };
                if !mine {
                    return;
                }
                self.view.n = number(v, "n") as usize;
                self.view.local = text(v, "class").is_empty();
                self.view.write = v["w"] != false;
                self.view.wait = Wait::Rows;
            }
            "rows" => self.rows_came(v),
            "searched"
                if v["gen"] == self.view.serial
                    && self.view.shows == Shows::Search
                    && self.view.wait == Wait::No =>
            {
                self.say(json!({ "e": "searched", "page": self.view.page, "more": v["walking"] == true }));
            }
            "changed"
                if names::from_flea(text(v, "path")) == self.view.path
                    && self.view.shows == Shows::Folder =>
            {
                self.relist.get_or_insert(Instant::now() + SETTLE);
            }
            "gone" | "unmounted" if self.view.shows == Shows::Folder => {
                self.wrong("This folder isn't here any more");
            }
            "error" => self.error(v),
            "paths" => {
                if let Some(then) = self.wants_paths.pop_front() {
                    let paths = list(&v["paths"])
                        .iter()
                        .map(|p| names::from_flea(p))
                        .collect();
                    then(self, paths);
                }
            }
            t => self.job_said(t, v),
        }
    }

    fn rows_came(&mut self, v: &Value) {
        let stamp = number(v, "listing");
        let from = number(v, "start") as usize;
        match self.view.wait {
            Wait::Rows => {
                let mine = match self.view.shows {
                    Shows::Folder => v["pickerGen"] == self.view.serial,
                    Shows::Search => v["gen"] == self.view.serial,
                    _ => false,
                };
                if !mine {
                    return;
                }
                self.view.stamp = stamp;
                if self.view.again
                    && self.view.seen.0 > 0
                    && self.view.shows == Shows::Folder
                    && self.view.n > 0
                {
                    let (at, count) = self.view.seen;
                    let at = at.min(self.view.n.saturating_sub(count));
                    self.view.wait = Wait::Window;
                    self.flea(&json!({ "c": "window", "start": at, "count": count }));
                    return;
                }
                self.view.wait = Wait::No;
            }
            Wait::Window if stamp == self.view.stamp => self.view.wait = Wait::No,
            // Rows of the listing in view, and of no other
            Wait::No
                if stamp == self.view.stamp
                    && matches!(self.view.shows, Shows::Folder | Shows::Search) =>
            {
                let rows = self.rows(v);
                self.say(json!({ "e": "rows", "v": stamp, "from": from, "rows": rows }));
                return;
            }
            _ => return,
        }
        let rows = self.rows(v);
        self.tell_list(from, rows);
    }

    fn rows(&self, v: &Value) -> Vec<Value> {
        let at = now();
        v["rows"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| self.row(r, at))
            .collect()
    }

    fn error(&mut self, v: &Value) {
        let why = words::reason(text(v, "msg"));
        match text(v, "where") {
            "scan" => {
                if v["pickerGen"] == self.view.serial {
                    let locked = text(v, "msg").contains("permission");
                    self.wrong(if locked {
                        "You don't have permission to open this folder"
                    } else {
                        &why
                    });
                }
            }
            "stale" => {
                self.wants_paths.pop_front();
                self.note("The folder has just changed. Try again");
            }
            "window" | "sort" | "read" => {}
            _ if self.doing.is_some() => self.finished(Err(why)),
            _ => {}
        }
    }

    // ---- Changing things, one at a time

    fn job(&mut self, job: Job) {
        self.jobs.push_back(job);
        self.next_job();
    }

    fn next_job(&mut self) {
        if self.doing.is_some() {
            return;
        }
        let Some(job) = self.jobs.pop_front() else {
            return;
        };
        self.serial += 1;
        let id = self.serial;
        // The view keeps its own number: only new listings compare against `serial`
        let flea = |paths: &[String]| paths.iter().map(|p| names::to_flea(p)).collect::<Vec<_>>();
        let request = match &job {
            Job::Trash(paths) => json!({ "c": "trash", "id": id, "paths": flea(paths) }),
            Job::Undo => json!({ "c": "undo" }),
            Job::Folder { path, name } => {
                json!({ "c": "mkdir", "path": names::to_flea(path), "name": name })
            }
            Job::Rename { path, to } => {
                json!({ "c": "rename", "path": names::to_flea(path), "to": to })
            }
            Job::Put(p) => {
                json!({ "c": "collisions", "id": id, "paths": flea(&p.paths), "dest": names::to_flea(&p.dest) })
            }
        };
        self.doing = Some(Doing {
            job,
            id,
            flea: None,
            why: String::new(),
        });
        self.flea(&request);
    }

    fn job_said(&mut self, t: &str, v: &Value) {
        let Some(d) = &mut self.doing else { return };
        match (t, &mut d.job) {
            ("trashed", Job::Trash(_)) if v["id"] == d.id => {
                let why = text(v, "err").to_string();
                let failed = number(v, "failed");
                self.finished(if failed == 0 {
                    Ok(None)
                } else {
                    Err(words::reason(&why))
                });
            }
            ("undone", Job::Undo)
            | ("made", Job::Folder { .. })
            | ("renamed", Job::Rename { .. }) => {
                let path = v["path"].as_str().map(names::from_flea);
                self.finished(Ok(path));
            }
            // A drive that can't hold some names: Flea changes what it must
            ("fatnames", Job::Put(p)) if !p.fat => {
                p.fat = true;
                let paths: Vec<_> = p.paths.iter().map(|p| names::to_flea(p)).collect();
                let request = json!({ "c": "collisions", "id": d.id, "paths": paths, "dest": names::to_flea(&p.dest), "fat": "rename" });
                self.flea(&request);
            }
            ("collisions", Job::Put(p)) if v["id"] == d.id => {
                let n = number(v, "total");
                if n == 0 {
                    return self.answered("keep");
                }
                self.asked = true;
                let first = v["names"][0]["n"]
                    .as_str()
                    .map(|n| names::shown(names::last(&names::from_flea(n))))
                    .unwrap_or_default();
                let question = if n == 1 {
                    format!("“{first}” is already there")
                } else {
                    format!("{n} of these are already there")
                };
                let v = json!({ "e": "taken", "text": question, "move": p.moving });
                self.say(v);
            }
            ("transferstarted", Job::Put(_)) => d.flea = v["id"].as_u64(),
            ("job", Job::Put(p)) => {
                let j = &v["job"];
                let (done, all) = (
                    j["bytes"].as_f64().unwrap_or(0.0),
                    j["totalBytes"].as_f64().unwrap_or(0.0),
                );
                if text(j, "state") == "running" || text(j, "state") == "waiting" {
                    let v = json!({ "e": "work", "text": format!("{} {}", if p.moving { "Moving" } else { "Copying" }, things(&p.paths)),
                                    "part": if all > 0.0 { (done / all).min(1.0) } else { 0.0 } });
                    self.say(v);
                }
            }
            ("transferitem", Job::Put(_)) if v["ok"] == false && d.why.is_empty() => {
                d.why = words::reason(text(v, "err"))
            }
            ("transferdone", Job::Put(_)) => {
                let (ok, failed) = (number(v, "ok"), number(v, "failed"));
                let why = std::mem::take(&mut d.why);
                let end = if v["cancelled"] == true {
                    Err("Stopped".into())
                } else if failed > 0 && ok > 0 {
                    Err(format!("{ok} done, {failed} not. {why}"))
                } else if failed > 0 {
                    Err(why)
                } else {
                    Ok(None)
                };
                self.finished(end);
            }
            _ => {}
        }
    }

    /// Goes on with a copy or a move once we know what to do with names that are taken.
    fn answered(&mut self, how: &str) {
        self.asked = false;
        let Some(Doing {
            job: Job::Put(p),
            id,
            ..
        }) = &self.doing
        else {
            return;
        };
        if !["keep", "replace", "skip"].contains(&how) {
            self.doing = None;
            return self.next_job();
        }
        let paths: Vec<_> = p.paths.iter().map(|p| names::to_flea(p)).collect();
        let mut request = json!({
            "c": "transfer", "op": if p.moving { "move" } else { "copy" }, "paths": paths, "dest": names::to_flea(&p.dest),
            "collide": how, "collideId": id,
        });
        if p.fat {
            request["fat"] = "rename".into();
        }
        self.flea(&request);
    }

    fn finished(&mut self, end: Result<Option<String>, String>) {
        let Some(d) = self.doing.take() else { return };
        self.asked = false;
        let words = match &d.job {
            Job::Trash(p) if p.len() == 1 => format!("{} is in the Trash", things(p)),
            Job::Trash(p) => format!("{} are in the Trash", things(p)),
            Job::Undo => "Put back as it was".into(),
            Job::Folder { name, .. } => format!("“{}” is made", names::shown(name)),
            Job::Rename { to, .. } => format!("It is now called “{}”", names::shown(to)),
            Job::Put(p) => format!(
                "{} {} to {}",
                things(&p.paths),
                if p.moving { "moved" } else { "copied" },
                names::shown(names::last(&p.dest))
            ),
        };
        let v = match end {
            Ok(path) => {
                json!({ "e": "done", "ok": true, "text": words, "undo": !matches!(d.job, Job::Undo), "path": path.unwrap_or_default() })
            }
            Err(why) => json!({ "e": "done", "ok": false, "text": why, "undo": false, "path": "" }),
        };
        self.say(v);
        // Flea watches the folder in view, but not Recent, and not one on a slow drive
        self.relist.get_or_insert(Instant::now() + SETTLE);
        self.next_job();
    }

    fn out_of_trash(&mut self, paths: Vec<String>, back: bool) {
        let bins = self.bins();
        let words = match (back, paths.len()) {
            (true, 1) => "It is back where it was".into(),
            (true, n) => format!("{n} items are back where they were"),
            (false, 1) => "It is deleted".into(),
            (false, n) => format!("{n} items are deleted"),
        };
        self.aside(
            move || {
                let all = paths.iter().map(|p| names::real(p));
                all.filter_map(|p| {
                    if back {
                        trash::restore(&bins, &p).err()
                    } else {
                        trash::erase(&bins, &p).err()
                    }
                })
                .collect::<Vec<_>>()
            },
            |s, wrong| s.trashed(wrong, words),
        );
    }

    fn trashed(&mut self, wrong: Vec<String>, words: String) {
        match wrong.first() {
            None => self.note(words),
            Some(why) => self.note(why.clone()),
        }
        if self.view.shows == Shows::Trash {
            self.list_again();
        }
        self.start();
    }

    // ---- Opening files

    fn open_file(&mut self, path: &str) {
        let real = names::real(path);
        let name = names::last(path);
        let shown = names::shown(name);
        let Ok(m) = fs::metadata(&real) else {
            return self.cannot(path, "It isn't there any more, or it is a link to nothing");
        };
        if m.is_dir() {
            return self.say(json!({ "e": "enter", "path": path }));
        }
        if !m.is_file() {
            return self.cannot(path, "It isn't an ordinary file");
        }
        if fs::File::open(&real).is_err() {
            return self.cannot(path, "You don't have permission to read it");
        }
        let kind = words::kind(name);
        match kind {
            "picture" | "sound" | "text" => {
                return self.say(json!({ "e": "show", "as": kind, "path": path, "name": shown }))
            }
            // The calendar looks at it, and asks before it adds anything
            "dates" => return self.say(json!({ "e": "dates", "path": real.to_string_lossy() })),
            "pdf" | "web" | "video" => {
                return self.say(json!({ "e": "link", "url": names::url(&real) }))
            }
            _ => {}
        }
        // With an app, if one says it can
        if let Some(app) = apps::find(&names::shown(name)) {
            let words = json!({ "e": "opened", "name": app.name });
            return match app.open(&real) {
                Ok(()) => self.say(words),
                Err(e) => self.cannot(path, &e),
            };
        }
        if crate::text::looks_like(&real) {
            return self.say(json!({ "e": "show", "as": "text", "path": path, "name": shown }));
        }
        let what = match name.rsplit_once('.') {
            Some((stem, end)) if !stem.is_empty() => format!(
                "Nothing on this phone can open .{} files yet",
                names::shown(end)
            ),
            _ => "This phone doesn't know what kind of file this is".into(),
        };
        self.cannot(path, &what);
    }

    fn cannot(&mut self, path: &str, why: &str) {
        self.say(json!({ "e": "cannot", "path": path, "name": names::shown(names::last(path)), "text": why }));
    }

    fn show_picture(&mut self, path: &str, part: Option<[f64; 4]>, wide: u32, high: u32) {
        self.looking += 1;
        let turn = self.looking;
        let (real, told) = (names::real(path), path.to_string());
        let to = self.folder.join(format!("picture-{turn}.png"));
        let (folder, open, file) = (self.folder.clone(), Arc::clone(&self.open), to.clone());
        let (wide, high) = (wide.clamp(16, 4096), high.clamp(16, 4096));
        self.aside(
            move || -> Result<(u32, u32), String> {
                let mut open = open.lock().unwrap_or_else(|e| e.into_inner());
                if open.as_ref().is_none_or(|o| o.0 != real) {
                    // The one before goes first: there isn't room for two big ones
                    *open = None;
                    *open = Some((real.clone(), picture::Open::read(&real)?));
                }
                let Some((_, p)) = open.as_ref() else { return Err(String::new()) };
                let made = part.map_or_else(|| p.whole(wide, high), |at| p.part(at, wide, high));
                let _ = fs::create_dir_all(&folder);
                picture::write_plain(&made, &file).map_err(|_| "There isn't room to show this picture".to_string())?;
                Ok((made.width(), made.height()))
            },
            move |s, made| {
                if s.looking != turn {
                    let _ = fs::remove_file(&to);
                    return;
                }
                match made {
                    Ok((w, h)) => {
                        s.say(json!({ "e": if part.is_some() { "part" } else { "picture" }, "path": told, "file": names::tell(&to), "w": w, "h": h }));
                        s.shown.push(to);
                        // The shell may still be reading the last two
                        if s.shown.len() > 3 {
                            let _ = fs::remove_file(s.shown.remove(0));
                        }
                    }
                    Err(e) => s.cannot(&told, &e),
                }
            },
        );
    }

    fn show_text(&mut self, path: String, columns: usize) {
        self.looking += 1;
        let (turn, real) = (self.looking, names::real(&path));
        self.aside(move || crate::text::read(&real, columns), move |s, got| {
            if s.looking != turn {
                return;
            }
            match got {
                Ok(t) => {
                    let first: Vec<&String> = t.lines.iter().take(LINES).collect();
                    let v = json!({ "e": "text", "path": path, "n": t.lines.len(), "cut": t.cut, "lines": first });
                    s.text = Some(t);
                    s.say(v);
                }
                Err(e) => s.cannot(&path, &e),
            }
        });
    }

    fn lines(&mut self, from: usize) {
        if let Some(t) = &self.text {
            let lines: Vec<&String> = t.lines.iter().skip(from).take(LINES).collect();
            let v = json!({ "e": "lines", "from": from, "lines": lines });
            self.say(v);
        }
    }

    fn sound(&mut self, path: &str, what: &str, at: f64) {
        let done = match (what, &mut self.player) {
            ("start", _) => {
                // The one before stops first
                self.player = None;
                Player::start(&names::real(path)).map(|p| self.player = Some(p))
            }
            ("play", Some(p)) => p.play(),
            ("pause", Some(p)) => {
                p.pause();
                Ok(())
            }
            ("seek", Some(p)) => p.seek(at),
            _ => Ok(()),
        };
        match done {
            Ok(()) => self.tell_sound(),
            Err(e) => self.cannot(path, &e),
        }
    }

    fn tell_sound(&mut self) {
        self.ticked = Instant::now();
        if let Some(p) = &self.player {
            let v = json!({ "e": "sound", "path": names::tell(&p.path), "on": p.playing(), "at": p.position(), "length": p.length(), "seeks": p.seeks() });
            self.say(v);
        }
    }

    fn tick(&mut self) {
        let Some(p) = &mut self.player else { return };
        let path = names::tell(&p.path);
        if p.ended() == Some(false) {
            self.player = None;
            return self.cannot(&path, "This sound can't be played here");
        }
        self.tell_sound();
    }

    /// Every picture and video there is. The page has only the months at first, and asks for what it shows.
    /// `wanted` is one that someone wants to see: its number comes with them, or -1.
    fn look_for_photos(&mut self, wanted: PathBuf) {
        let folders = photos::folders(&self.places.home);
        self.aside(
            move || photos::all(&folders),
            move |s, all| {
                // The same as before keeps its number, so nothing is asked for again
                if *s.photos != all || s.photos_no == 0 {
                    s.photos = Arc::new(all);
                    // Not one that the service before this one used
                    s.photos_no = (s.photos_no + 1).max(now().unsigned_abs());
                }
                let months: Vec<Value> = photos::months(&s.photos)
                    .into_iter()
                    .map(|(name, n)| json!({"name": name, "n": n}))
                    .collect();
                let at = s.photos.iter().position(|p| p.path == wanted);
                let at = at.map_or(-1, |i| i as i64);
                let v = json!({"e": "photos", "v": s.photos_no, "n": s.photos.len(), "months": months,
                    "at": at, "asked": names::tell(&wanted)});
                s.say(v);
            },
        );
    }

    fn shots(&mut self, no: u64, from: u64, count: u64) {
        if no != self.photos_no {
            return;
        }
        let from = (from as usize).min(self.photos.len());
        let to = (from + count.min(300) as usize).min(self.photos.len());
        let rows: Vec<Value> = self.photos[from..to]
            .iter()
            .map(|p| {
                let path = names::tell(&p.path);
                let kind = words::kind(names::last(&path));
                json!({"n": names::shown(names::last(&path)), "k": kind, "w": photos::when(p.at), "p": path})
            })
            .collect();
        self.say(json!({"e": "shots", "v": no, "from": from, "rows": rows}));
    }

    /// Nothing is being looked at any more.
    fn shut(&mut self) {
        self.looking += 1;
        self.player = None;
        self.text = None;
        let open = Arc::clone(&self.open);
        // A picture may be in the middle of being read
        std::thread::spawn(move || *open.lock().unwrap_or_else(|e| e.into_inner()) = None);
        for f in std::mem::take(&mut self.shown) {
            let _ = fs::remove_file(f);
        }
    }

    fn send(&mut self, paths: Vec<String>, to: String, name: String) {
        let real: Vec<_> = paths.iter().map(|p| names::real(p)).collect();
        if real.iter().any(|p| p.is_dir()) {
            return self.note("Tailscale sends files, not folders");
        }
        let what = things(&paths);
        self.note(format!("Sending {what} to {name}"));
        self.aside(
            move || apps::send(&real, &to),
            move |s, r| {
                s.note(r.map_or_else(|e| e, |()| format!("{what} sent to {name}")));
            },
        );
    }
}

/// How many things are in a folder, up to a thousand.
fn inside(folder: &Path, hidden: bool) -> Option<usize> {
    let all = fs::read_dir(folder).ok()?;
    Some(
        all.flatten()
            .filter(|e| hidden || !e.file_name().to_string_lossy().starts_with('.'))
            .take(1000)
            .count(),
    )
}

/// Makes small pictures, newest wish first. What scrolled away before its turn is never made.
fn small_worker(wants: Small, kept: PathBuf, tell: Sender<Heard>) {
    std::thread::spawn(move || {
        // Scrolling comes first
        let _ = rustix::process::setpriority_process(None, 10);
        loop {
            let (path, side) = {
                let mut all = wants.0.lock().unwrap_or_else(|e| e.into_inner());
                loop {
                    if let Some(one) = all.pop() {
                        break one;
                    }
                    all = wants.1.wait(all).unwrap_or_else(|e| e.into_inner());
                }
            };
            let file = picture::small(&names::real(&path), side, &kept)
                .map(|f| names::tell(&f))
                .unwrap_or_default();
            let v = json!({ "e": "small", "path": path, "file": file });
            if tell.send(Heard::Did(Box::new(move |s| s.say(v)))).is_err() {
                return;
            }
        }
    });
}

impl Settings {
    fn file(home: &Path) -> PathBuf {
        home.join(".config/osmund/files.json")
    }

    fn read(home: &Path) -> Self {
        let v: Value = fs::read(Self::file(home))
            .ok()
            .and_then(|t| serde_json::from_slice(&t).ok())
            .unwrap_or(Value::Null);
        let sort = text(&v, "sort");
        Self {
            grid: v["grid"] == true,
            sort: if ["name", "date", "size", "kind"].contains(&sort) {
                sort.into()
            } else {
                "name".into()
            },
            desc: v["desc"] == true,
            system: v["system"] == true,
        }
    }

    fn write(&self, home: &Path) {
        let (file, v) = (
            Self::file(home),
            json!({ "grid": self.grid, "sort": self.sort, "desc": self.desc, "system": self.system }),
        );
        let part = file.with_extension("part");
        let _ = fs::create_dir_all(file.parent().unwrap_or(home));
        let _ = fs::write(&part, format!("{v}\n")).and_then(|()| fs::rename(&part, &file));
    }
}
