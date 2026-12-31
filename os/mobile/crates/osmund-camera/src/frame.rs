//! The live picture's way to the phone's shell: one file in memory that is written over and over, and that the
//! shell shows with `Image { source: "frame:///..." }`. The agreement is in os/mobile/camera/INTERFACE.md.
//!
//! Pictures go into four places in turn. The header then names the newest, so a finished picture stays whole
//! while the next two are made. A reader takes the header, the pixels and the header again, and throws the
//! picture away if the number has moved by two or more.
//!
//! Why four places when the agreement asks for three: the kernel does not promise that a reader gets the 64
//! bytes of a header all from one moment. A new number could come with the place of the picture before it. With
//! three places that one may be written over when the number has moved by only one; with four, by two.

use crate::sys;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{fence, Ordering};

pub const MAGIC: &[u8; 8] = b"OSFRAME1";
pub const HEADER: usize = 64;
/// The largest width and height the shell takes
pub const MOST: usize = 4096;
const PLACES: u64 = 4;
const PAGE: u64 = 4096;

/// What a header says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    /// 0: B, G, R and a spare byte. 1: R, G, B
    pub format: u32,
    /// 0: no picture yet
    pub number: u64,
    pub offset: u32,
}

impl Header {
    pub fn bytes(&self) -> [u8; HEADER] {
        let mut b = [0; HEADER];
        b[..8].copy_from_slice(MAGIC);
        for (at, v) in [
            (8, self.width),
            (12, self.height),
            (16, self.stride),
            (20, self.format),
            (32, self.offset),
        ] {
            b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        b[24..32].copy_from_slice(&self.number.to_le_bytes());
        b
    }

    pub fn parse(b: &[u8; HEADER]) -> Option<Self> {
        let word = |at: usize| u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
        (&b[..8] == MAGIC).then(|| Self {
            width: word(8),
            height: word(12),
            stride: word(16),
            format: word(20),
            number: u64::from(word(24)) | u64::from(word(28)) << 32,
            offset: word(32),
        })
    }
}

/// The writer's side. One camera at a time holds it.
pub struct FrameFile {
    file: File,
    path: PathBuf,
    now: Header,
    /// The number the next picture gets
    next: u64,
    /// Where the four places begin, and how large each is
    start: u64,
    place: u64,
    /// Smaller places in front of `start` that a reader may still be at, until this number
    leaving: Option<u64>,
    pixels: Vec<u8>,
}

impl FrameFile {
    /// Opens the file, or makes it. One left by an earlier camera is kept, as the shell may still have it open,
    /// but its picture is wiped first. Anything else of that name is put aside for a file of our own.
    pub fn open(path: &Path) -> Result<Self, String> {
        let bad = |e: io::Error| format!("{}: {e}", path.display());
        let file = match keep(path) {
            Some(f) => f,
            None => {
                match std::fs::remove_file(path) {
                    Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(bad(e)),
                    _ => {}
                }
                options().create_new(true).open(path).map_err(bad)?
            }
        };
        file.try_lock()
            .map_err(|_| "The camera is already open".to_owned())?;
        // Every run starts at another number, so a reader can never take two runs for one
        let next = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1, |d| d.as_millis().max(1) as u64);
        let mut f = Self {
            file,
            path: path.to_owned(),
            now: Header {
                width: 0,
                height: 0,
                stride: 0,
                format: 0,
                number: 0,
                offset: HEADER as u32,
            },
            next,
            start: PAGE,
            place: 0,
            leaving: None,
            pixels: Vec::new(),
        };
        f.clear().map_err(bad)?;
        Ok(f)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The number the next picture will have.
    pub fn next(&self) -> u64 {
        self.next
    }

    /// Writes one picture: `fill` gets width * height * 4 bytes, B, G, R and a spare one for each pixel.
    pub fn write(
        &mut self,
        width: usize,
        height: usize,
        fill: impl FnOnce(&mut [u8]),
    ) -> Result<(), String> {
        if !(1..=MOST).contains(&width) || !(1..=MOST).contains(&height) {
            return Err(format!("a live picture can't be {width}x{height}"));
        }
        self.pixels.resize(width * height * 4, 0);
        fill(&mut self.pixels);
        self.publish(width as u32, height as u32)
            .map_err(|e| format!("{}: {e}", self.path.display()))
    }

    fn publish(&mut self, width: u32, height: u32) -> io::Result<()> {
        let new_size = (width, height) != (self.now.width, self.now.height);
        let need = (self.pixels.len() as u64).next_multiple_of(PAGE);
        if need > self.place {
            // Larger places go behind the old ones: a reader may still be at those
            self.start += self.place * PLACES;
            self.place = need;
            self.leaving = (self.start > PAGE).then_some(self.next + PLACES);
            let len = self.file.metadata()?.len();
            self.file.set_len(len.max(self.start + need * PLACES))?;
        }
        let at = self.start + self.next % PLACES * self.place;
        self.now.offset = u32::try_from(at).map_err(io::Error::other)?;
        if new_size {
            // "None yet" in between, with all but the number right already: so nobody can take a picture of
            // one size for one of the other
            self.now = Header {
                width,
                height,
                stride: width * 4,
                number: 0,
                ..self.now
            };
            self.put_header()?;
        }
        self.file.write_all_at(&self.pixels, at)?;
        self.now.number = self.next;
        self.next += 1;
        self.put_header()?;
        // By now the rule throws away whatever is still being read there
        if self.leaving.is_some_and(|n| self.next > n) {
            self.leaving = None;
            sys::blank(&self.file, PAGE, self.start)?;
        }
        Ok(())
    }

    /// The whole header in one go, after everything written so far and before everything to come.
    fn put_header(&self) -> io::Result<()> {
        fence(Ordering::SeqCst);
        let n = self.file.write_at(&self.now.bytes(), 0)?;
        fence(Ordering::SeqCst);
        if n == HEADER {
            Ok(())
        } else {
            Err(io::ErrorKind::WriteZero.into())
        }
    }

    /// "None yet", and nothing of the last picture left in memory.
    fn clear(&mut self) -> io::Result<()> {
        self.now.number = 0;
        self.put_header()?;
        sys::blank(&self.file, 0, self.file.metadata()?.len())?;
        self.put_header()
    }
}

impl Drop for FrameFile {
    fn drop(&mut self) {
        let _ = self.clear();
    }
}

fn options() -> OpenOptions {
    let mut o = OpenOptions::new();
    // Not through a link, and not waiting for the other end of a pipe
    o.read(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    o
}

/// The file that is there, if it is a plain one only we can reach.
fn keep(path: &Path) -> Option<File> {
    let f = options().open(path).ok()?;
    let m = f.metadata().ok()?;
    let ours = std::fs::metadata("/proc/self").ok()?.uid();
    (m.is_file() && m.nlink() == 1 && m.uid() == ours && m.mode() & 0o7777 == 0o600).then_some(f)
}

/// What came of trying to read a picture.
#[derive(Debug, PartialEq, Eq)]
pub enum Seen {
    /// In the reader's memory, whole
    Picture(Header),
    /// No picture yet, or none since the last one
    Nothing,
    /// The camera was two or more pictures further when it was read: not to be shown
    Late(Header),
}

/// A reader with the shell's rule, for the tests and for looking at a running camera.
pub struct Reader {
    file: File,
    last: u64,
    pub pixels: Vec<u8>,
}

impl Reader {
    pub fn open(path: &Path) -> io::Result<Self> {
        Ok(Self {
            file: File::open(path)?,
            last: 0,
            pixels: Vec::new(),
        })
    }

    fn header(&self) -> io::Result<Header> {
        let mut b = [0; HEADER];
        self.file.read_exact_at(&mut b, 0)?;
        Header::parse(&b).ok_or_else(|| io::Error::other("not a picture file"))
    }

    /// `between` is called again and again while the pixels are read, `lines` rows at a time.
    pub fn read(&mut self, lines: usize, mut between: impl FnMut()) -> io::Result<Seen> {
        let h = self.header()?;
        if h.number == 0 || h.number == self.last {
            return Ok(Seen::Nothing);
        }
        let (width, height, stride) = (h.width as usize, h.height as usize, h.stride as usize);
        let each = [4, 3].get(h.format as usize).copied().unwrap_or(0);
        if each == 0
            || !(1..=MOST).contains(&width)
            || !(1..=MOST).contains(&height)
            || !(width * each..=MOST * 8).contains(&stride)
            || (h.offset as usize) < HEADER
        {
            return Err(io::Error::other("a header that can't be right"));
        }
        self.pixels.resize(stride * height, 0);
        let mut at = u64::from(h.offset);
        for part in self.pixels.chunks_mut(stride * lines.max(1)) {
            self.file.read_exact_at(part, at)?;
            at += part.len() as u64;
            between();
        }
        // The pixels first, then the number: not the other way round
        fence(Ordering::SeqCst);
        if self.header()?.number.wrapping_sub(h.number) >= 2 {
            return Ok(Seen::Late(h));
        }
        self.last = h.number;
        Ok(Seen::Picture(h))
    }
}
