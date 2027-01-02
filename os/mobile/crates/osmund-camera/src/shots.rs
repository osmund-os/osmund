//! Photos that were taken and aren't finished: the next one can be taken meanwhile. One thread develops them, one
//! after the other, and says when each is saved.

use crate::avi::Avi;
use crate::computational;
use crate::develop::{self, Look, Meter, Picture};
use crate::dng;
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

/// Extra processing requested for a captured photo.
pub struct Extras {
    pub mode: &'static str,
    /// Additional raw frames for multi-frame burst stacking (HDR+ or Night)
    pub burst: Vec<Raw>,
    /// Portrait bokeh: `((focus_x, focus_y), f_stop)`
    pub portrait: Option<((f32, f32), f32)>,
    /// Save an uncompressed 16-bit Adobe DNG alongside the JPEG
    pub save_dng: bool,
    /// Recent upright BGRX live frames for a Motion / Live Photo clip
    pub motion: Vec<(usize, usize, Vec<[u8; 4]>)>,
}

impl Default for Extras {
    fn default() -> Self {
        Self {
            mode: "photo",
            burst: Vec::new(),
            portrait: None,
            save_dng: false,
            motion: Vec::new(),
        }
    }
}

/// A photo as it was caught, or a pre-stitched panorama waiting to be encoded.
pub enum Job {
    Raw(Shot),
    Panorama {
        id: u64,
        width: usize,
        height: usize,
        pixels: Vec<[u8; 4]>,
        when: SystemTime,
        since: Instant,
    },
}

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
    pub extras: Extras,
}

pub struct Darkroom {
    to: Option<Sender<Job>>,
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
        let (to, jobs) = channel::<Job>();
        let (say, said) = channel();
        let worker = std::thread::spawn(move || {
            for job in jobs {
                let id = match &job {
                    Job::Raw(s) => s.id,
                    Job::Panorama { id, .. } => *id,
                };
                let end = match job {
                    Job::Raw(shot) => develop_one(&places, shot, &say),
                    Job::Panorama {
                        id,
                        width,
                        height,
                        pixels,
                        when,
                        since,
                    } => save_panorama(&places, id, width, height, pixels, when, since, &say),
                };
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
        self.add_job(Job::Raw(shot))
    }

    pub fn add_panorama(
        &mut self,
        id: u64,
        width: usize,
        height: usize,
        pixels: Vec<[u8; 4]>,
        when: SystemTime,
        since: Instant,
    ) -> Result<(), String> {
        self.add_job(Job::Panorama {
            id,
            width,
            height,
            pixels,
            when,
            since,
        })
    }

    fn add_job(&mut self, job: Job) -> Result<(), String> {
        self.waiting += 1;
        self.to
            .as_ref()
            .and_then(|t| t.send(job).ok())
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
        mut extras,
    } = shot;
    let ms = || since.elapsed().as_millis() as u64;

    // Multi-frame burst alignment & robust stacking when HDR+ or Night provided extra frames
    let raw = if !extras.burst.is_empty() {
        let mut all = Vec::with_capacity(1 + extras.burst.len());
        all.push(raw);
        all.append(&mut extras.burst);
        computational::stack_burst(&all, look.black)
    } else {
        raw
    };

    // A small one first: it is what people see fly to the corner
    let step = (raw.width.min(raw.height) / 2 / 480).max(1);
    let small = png::encode(&develop::develop_metered(&raw, &look, &meter, step));
    let name = |id: u64| places.live.join(format!("shot-{id}.png"));
    write_whole(&name(id), &small)?;
    if id >= KEEP {
        let _ = std::fs::remove_file(name(id - KEEP));
    }
    let _ = say.send(json!({"event": "caught", "photo": id, "small": name(id), "took_ms": ms()}));

    let path = path.map_or_else(|| fresh_name(&places.photos, "IMG", "jpg", when), Ok)?;

    // Optional Adobe DNG saved alongside JPEG
    let dng_path = if extras.save_dng {
        let dp = path.with_extension("dng");
        let balance = look.balance.unwrap_or((meter.red_gain, meter.blue_gain));
        let dng_bytes = dng::encode(&raw, look.black, look.turns, balance);
        write_whole(&dp, &dng_bytes)?;
        Some(dp)
    } else {
        None
    };

    let size = fine::size(&raw, look.turns);
    let threads = cores::threads(4);
    let (mut room, mut pixels) = (Vec::new(), vec![[0u8; 4]; size.0 * size.1]);
    fine::develop(&raw, &look, &meter, &mut room, &mut pixels, threads);
    drop((raw, room));

    // Real software Portrait bokeh blur around subject focus point
    if let Some((focus, f_stop)) = extras.portrait {
        computational::apply_portrait_bokeh(size.0, size.1, &mut pixels, focus, f_stop);
    }

    let bytes = jpeg::encode_screen(size, &pixels, QUALITY, threads)?;
    write_whole(&path, &bytes)?;

    // Optional Motion / Live Photo sidecar AVI clip
    let motion_path = if !extras.motion.is_empty() {
        save_motion_clip(&path, &extras.motion).ok()
    } else {
        None
    };

    if let Some(last) = &places.last {
        remember(last, &path, &small);
    }
    let mut ev = json!({
        "event": "photo",
        "photo": id,
        "mode": extras.mode,
        "path": path,
        "small": name(id),
        "width": size.0,
        "height": size.1,
        "took_ms": ms()
    });
    if let Some(dp) = dng_path {
        ev["dng"] = json!(dp);
    }
    if let Some(mp) = motion_path {
        ev["motion"] = json!(mp);
    }
    Ok(ev)
}

#[allow(clippy::too_many_arguments)]
fn save_panorama(
    places: &Places,
    id: u64,
    width: usize,
    height: usize,
    pixels: Vec<[u8; 4]>,
    when: SystemTime,
    since: Instant,
    say: &Sender<Value>,
) -> Result<Value, String> {
    let ms = || since.elapsed().as_millis() as u64;
    let small_pic = downsample_bgrx(&pixels, width, height, 480);
    let small = png::encode(&small_pic);
    let name = |id: u64| places.live.join(format!("shot-{id}.png"));
    write_whole(&name(id), &small)?;
    if id >= KEEP {
        let _ = std::fs::remove_file(name(id - KEEP));
    }
    let _ = say.send(json!({"event": "caught", "photo": id, "small": name(id), "took_ms": ms()}));

    let threads = cores::threads(4);
    let bytes = jpeg::encode_screen((width, height), &pixels, QUALITY, threads)?;
    let path = fresh_name(&places.photos, "PANO", "jpg", when)?;
    write_whole(&path, &bytes)?;
    if let Some(last) = &places.last {
        remember(last, &path, &small);
    }
    Ok(json!({
        "event": "photo",
        "photo": id,
        "mode": "panorama",
        "path": path,
        "small": name(id),
        "width": width,
        "height": height,
        "took_ms": ms()
    }))
}

fn save_motion_clip(
    photo_path: &Path,
    frames: &[(usize, usize, Vec<[u8; 4]>)],
) -> Result<PathBuf, String> {
    let (w, h, _) = frames.first().ok_or("no motion frames")?;
    let stem = photo_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("IMG");
    let mp = photo_path.with_file_name(format!("{stem}_motion.avi"));
    let mut avi = Avi::create(&mp, *w, *h).map_err(|e| format!("motion avi: {e}"))?;
    let mut written = 0usize;
    for (fw, fh, pix) in frames {
        if *fw != *w || *fh != *h {
            continue;
        }
        let jpg = jpeg::encode_screen((*fw, *fh), pix, 80, 1)?;
        avi.add(&jpg).map_err(|e| format!("motion frame: {e}"))?;
        written += 1;
    }
    avi.finish(written as f64 / 15.0)
        .map_err(|e| format!("motion finish: {e}"))?;
    Ok(mp)
}

fn downsample_bgrx(pixels: &[[u8; 4]], width: usize, height: usize, max_side: usize) -> Picture {
    let step = (width.max(height) / max_side).max(1);
    let sw = (width / step).max(1);
    let sh = (height / step).max(1);
    let mut rgb = Vec::with_capacity(sw * sh * 3);
    for y in 0..sh {
        let sy = (y * step).min(height - 1);
        for x in 0..sw {
            let sx = (x * step).min(width - 1);
            let p = pixels[sy * width + sx];
            rgb.extend_from_slice(&[p[2], p[1], p[0]]);
        }
    }
    Picture {
        width: sw,
        height: sh,
        rgb,
    }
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
