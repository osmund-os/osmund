//! A video being made: pictures go in at the pace they come, two threads pack them, one writes them in order. The
//! live picture never waits for any of it.

use crate::avi::Avi;
use crate::jpeg;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, sync_channel, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Instant;

const PACKERS: usize = 2;
const QUALITY: u8 = 82;

/// A picture's place in the video and its pixels, or its JPEG. None: the one before it stays a moment longer.
type Numbered<T> = (u64, Option<T>);
type Pixels = Vec<[u8; 4]>;

pub struct Film {
    pub path: PathBuf,
    pub size: (usize, usize),
    since: Instant,
    paused_at: Option<Instant>,
    rate: f64,
    given: u64,
    missed: u64,
    to: Option<SyncSender<Numbered<Pixels>>>,
    /// Memory to use again
    empty: Receiver<Pixels>,
    bytes: Arc<AtomicU64>,
    writer: Option<JoinHandle<Result<usize, String>>>,
}

/// What a finished video holds.
#[derive(Debug)]
pub struct Made {
    pub seconds: f64,
    pub frames: usize,
    pub missed: u64,
}

impl Film {
    pub fn start(path: &Path, size: (usize, usize), rate: f64) -> Result<Self, String> {
        let bad = |e: std::io::Error| format!("the video: {e}");
        let mut avi = Avi::create(path, size.0, size.1).map_err(bad)?;
        let (to, pictures) = sync_channel::<Numbered<Pixels>>(PACKERS + 1);
        let (give, empty) = channel();
        let (done, packed) = channel::<Numbered<Result<Vec<u8>, String>>>();
        let pictures = Arc::new(Mutex::new(pictures));
        for _ in 0..PACKERS {
            let (pictures, done, give) = (pictures.clone(), done.clone(), give.clone());
            std::thread::spawn(move || loop {
                let next = pictures.lock().ok().and_then(|p| p.recv().ok());
                let Some((n, picture)) = next else { break };
                let jpeg = picture.map(|p| {
                    let j = jpeg::encode_screen(size, &p, QUALITY, 1);
                    let _ = give.send(p);
                    j
                });
                if done.send((n, jpeg)).is_err() {
                    break;
                }
            });
        }
        drop((done, give));
        let bytes = Arc::new(AtomicU64::new(0));
        let count = bytes.clone();
        let writer = std::thread::spawn(move || {
            let (mut early, mut due) = (BTreeMap::new(), 0);
            for (n, jpeg) in packed {
                early.insert(n, jpeg);
                while let Some(jpeg) = early.remove(&due) {
                    due += 1;
                    avi.add(&jpeg.transpose()?.unwrap_or_default())
                        .map_err(bad)?;
                    count.store(avi.bytes(), Ordering::Relaxed);
                }
            }
            let frames = avi.frames();
            avi.finish(frames as f64 / rate).map_err(bad)?;
            Ok(frames)
        });
        Ok(Self {
            path: path.to_owned(),
            size,
            since: Instant::now(),
            paused_at: None,
            rate,
            given: 0,
            missed: 0,
            to: Some(to),
            empty,
            bytes,
            writer: Some(writer),
        })
    }

    /// Memory for the next picture.
    pub fn room(&self) -> Pixels {
        let mut room = self.empty.try_recv().unwrap_or_default();
        room.resize(self.size.0 * self.size.1, [0; 4]);
        room
    }

    pub fn is_paused(&self) -> bool {
        self.paused_at.is_some()
    }

    pub fn pause(&mut self) {
        if self.paused_at.is_none() {
            self.paused_at = Some(Instant::now());
        }
    }

    pub fn resume(&mut self) {
        if let Some(at) = self.paused_at.take() {
            self.since += at.elapsed();
        }
    }

    /// The next picture, now. One that comes late leaves a gap, which the one before it fills, so the video never
    /// runs fast.
    pub fn add(&mut self, picture: Pixels) -> Result<(), String> {
        if self.paused_at.is_some() {
            return Ok(());
        }
        let at = (self.since.elapsed().as_secs_f64() * self.rate) as u64;
        if self.given == 0 {
            self.since = Instant::now();
        }
        while self.given > 0 && self.given < at {
            if !self.give(None)? {
                break;
            }
            self.missed += 1;
        }
        self.give(Some(picture)).map(drop)
    }

    /// False when there is too much to do already. Nothing waits for it: the next one fills its place.
    fn give(&mut self, picture: Option<Pixels>) -> Result<bool, String> {
        let gone = || "the video can't be written".to_owned();
        let to = self.to.as_ref().ok_or_else(gone)?;
        match to.try_send((self.given, picture)) {
            Ok(()) => {
                self.given += 1;
                Ok(true)
            }
            Err(TrySendError::Full(_)) => Ok(false),
            Err(TrySendError::Disconnected(_)) => Err(gone()),
        }
    }

    /// Almost as large as such a file may be.
    pub fn is_full(&self) -> bool {
        self.bytes.load(Ordering::Relaxed) >= crate::avi::FULL
    }

    pub fn finish(mut self) -> Result<Made, String> {
        self.to = None;
        let frames = self
            .writer
            .take()
            .and_then(|w| w.join().ok())
            .ok_or("the video can't be written")??;
        Ok(Made {
            seconds: frames as f64 / self.rate,
            frames,
            missed: self.missed,
        })
    }
}
