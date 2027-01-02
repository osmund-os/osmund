//! Photos that were taken and aren't finished: the next one can be taken meanwhile. One thread develops them, one
//! after the other, and says when each is saved.

use crate::develop::{self, Look, Meter};
use crate::raw::Raw;
use crate::serve::{fresh_name, write_whole};
use crate::{cores, fine, jpeg, png};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::{Instant, SystemTime};

/// More than this many waiting would fill the phone's memory: each holds some 24 MB
pub const MOST: usize = 4;
/// Small pictures of photos that stay in memory for the shell
const KEEP: u64 = 4;
const QUALITY: u8 = 93;

/// A photo as it was caught.
pub struct Shot {
    pub id: u64,
    pub raw: Raw,
    pub look: Look,
    pub meter: Meter,
    /// Where it goes, or None for a new name
    pub path: Option<PathBuf>,
    pub when: SystemTime,
    pub since: Instant,
}

pub struct Darkroom {
    to: Option<Sender<Shot>>,
    said: Receiver<Value>,
    waiting: usize,
    worker: Option<JoinHandle<()>>,
}

/// Where a small picture of the last photo is kept, for when the camera opens the next time.
#[derive(Clone, Debug)]
pub struct Places {
    pub live: PathBuf,
    pub photos: PathBuf,
    /// None: it isn't kept
    pub last: Option<PathBuf>,
}

impl Darkroom {
    pub fn open(places: Places) -> Self {
        let (to, shots) = channel::<Shot>();
        let (say, said) = channel();
        let worker = std::thread::spawn(move || {
            for shot in shots {
                let id = shot.id;
                let end = develop_one(&places, shot, &say);
                let _ = say.send(end.unwrap_or_else(
                    |e| json!({"event": "error", "photo": id, "message": format!("The photo wasn't saved: {e}")}),
                ));
            }
        });
        Self {
            to: Some(to),
            said,
            waiting: 0,
            worker: Some(worker),
        }
    }

    pub fn is_full(&self) -> bool {
        self.waiting >= MOST
    }

    pub fn is_empty(&self) -> bool {
        self.waiting == 0
    }

    pub fn add(&mut self, shot: Shot) -> Result<(), String> {
        self.waiting += 1;
        self.to
            .as_ref()
            .and_then(|t| t.send(shot).ok())
            .ok_or_else(|| "photos can't be saved any more".to_owned())
    }

    /// What there is to say by now.
    pub fn news(&mut self) -> Option<Value> {
        let v = self.said.try_recv().ok()?;
        self.heard(&v);
        Some(v)
    }

    /// The next thing it says, however long that takes. None when there is nothing more to come.
    pub fn wait(&mut self) -> Option<Value> {
        if self.waiting == 0 {
            return None;
        }
        let v = self.said.recv().ok()?;
        self.heard(&v);
        Some(v)
    }

    fn heard(&mut self, v: &Value) {
        if v["event"] != "caught" {
            self.waiting = self.waiting.saturating_sub(1);
        }
    }
}

impl Drop for Darkroom {
    fn drop(&mut self) {
        // What was taken is saved, even if nobody waits for the news
        self.to = None;
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}

fn develop_one(places: &Places, shot: Shot, say: &Sender<Value>) -> Result<Value, String> {
    let Shot {
        id,
        raw,
        look,
        meter,
        path,
        when,
        since,
    } = shot;
    let ms = || since.elapsed().as_millis() as u64;
    // A small one first: it is what people see fly to the corner
    let step = (raw.width.min(raw.height) / 2 / 480).max(1);
    let small = png::encode(&develop::develop_metered(&raw, &look, &meter, step));
    let name = |id: u64| places.live.join(format!("shot-{id}.png"));
    write_whole(&name(id), &small)?;
    if id >= KEEP {
        let _ = std::fs::remove_file(name(id - KEEP));
    }
    let _ = say.send(json!({"event": "caught", "photo": id, "small": name(id), "took_ms": ms()}));

    let size = fine::size(&raw, look.turns);
    let threads = cores::threads(4);
    let (mut room, mut pixels) = (Vec::new(), vec![[0u8; 4]; size.0 * size.1]);
    fine::develop(&raw, &look, &meter, &mut room, &mut pixels, threads);
    drop((raw, room));
    let bytes = jpeg::encode_screen(size, &pixels, QUALITY, threads)?;
    let path = path.map_or_else(|| fresh_name(&places.photos, "IMG", "jpg", when), Ok)?;
    write_whole(&path, &bytes)?;
    if let Some(last) = &places.last {
        remember(last, &path, &small);
    }
    Ok(
        json!({"event": "photo", "photo": id, "path": path, "small": name(id),
              "width": size.0, "height": size.1, "took_ms": ms()}),
    )
}

/// Keeps the small picture beside the name of the photo it is of. Only for this user's eyes, like the photo.
fn remember(last: &Path, path: &Path, small: &[u8]) {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let _ = std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(last);
    let _ = std::fs::set_permissions(last, std::fs::Permissions::from_mode(0o700));
    let _ = write_whole(&last.join("last.png"), small);
    let _ = write_whole(
        &last.join("last.json"),
        json!({"path": path}).to_string().as_bytes(),
    );
}

/// The last photo and its small picture, if it is still there.
pub fn last(folder: &Path) -> Option<(PathBuf, PathBuf)> {
    let text = std::fs::read_to_string(folder.join("last.json")).ok()?;
    let path = PathBuf::from(serde_json::from_str::<Value>(&text).ok()?["path"].as_str()?);
    let small = folder.join("last.png");
    if path.is_file() && small.is_file() {
        return Some((path, small));
    }
    // Deleted, so nothing of it stays here either
    let _ = std::fs::remove_file(small);
    let _ = std::fs::remove_file(folder.join("last.json"));
    None
}
