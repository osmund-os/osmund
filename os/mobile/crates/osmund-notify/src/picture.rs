//! Pictures that come with a notification. Each is read in memory-safe code with tight limits, made small, and
//! written again by us: the shell never opens a file an app named. Nothing is fetched from a network.

use std::fs::File;
use std::io::{BufReader, Cursor, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{DynamicImage, ImageReader, Limits, RgbImage, RgbaImage};
use rustix::fs::{openat, Mode, OFlags, CWD};

/// As wide and high as it is drawn, three points to one
pub const SIDE: u32 = 168;
const FILE: u64 = 8_000_000;
const WIDEST: u32 = 4096;

/// The picture a program sent as bare points: width, height, bytes in a row, alpha, bits, channels, points.
pub struct Points<'a> {
    pub width: i32,
    pub height: i32,
    pub stride: i32,
    pub alpha: bool,
    pub bits: i32,
    pub channels: i32,
    pub data: &'a [u8],
}

impl Points<'_> {
    fn picture(&self) -> Option<DynamicImage> {
        let side = |n: i32| u32::try_from(n).ok().filter(|n| (1..=WIDEST).contains(n));
        let (w, h) = (side(self.width)?, side(self.height)?);
        let each = if self.alpha { 4 } else { 3 };
        let (row, stride) = (w as usize * each, usize::try_from(self.stride).ok()?);
        if self.bits != 8 || self.channels != each as i32 || stride < row {
            return None;
        }
        let mut all = Vec::with_capacity(row * h as usize);
        for y in 0..h as usize {
            let at = y.checked_mul(stride)?;
            all.extend_from_slice(self.data.get(at..at.checked_add(row)?)?);
        }
        if self.alpha {
            RgbaImage::from_raw(w, h, all).map(Into::into)
        } else {
            RgbImage::from_raw(w, h, all).map(Into::into)
        }
    }
}

/// The path in `file:///...` or a bare one. Anything else, a web address above all, is nothing.
pub fn local(from: &str) -> Option<String> {
    let path = from.strip_prefix("file://").unwrap_or(from);
    if !path.starts_with('/') {
        return None;
    }
    if !from.starts_with("file:") {
        return Some(path.into());
    }
    let mut out = Vec::new();
    let mut b = path.bytes();
    while let Some(c) = b.next() {
        if c == b'%' {
            let two = [b.next()?, b.next()?];
            out.push(u8::from_str_radix(std::str::from_utf8(&two).ok()?, 16).ok()?);
        } else {
            out.push(c);
        }
    }
    String::from_utf8(out).ok()
}

fn read(path: &str) -> Option<DynamicImage> {
    // Without waiting: it may be a pipe, or a device
    let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC | OFlags::NOCTTY;
    let f = File::from(openat(CWD, path, flags, Mode::empty()).ok()?);
    let m = f.metadata().ok()?;
    if !m.is_file() || m.len() > FILE {
        return None;
    }
    let mut bytes = Vec::new();
    BufReader::new(f).take(FILE).read_to_end(&mut bytes).ok()?;
    decode(&bytes)
}

fn decode(bytes: &[u8]) -> Option<DynamicImage> {
    let mut r = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(WIDEST);
    limits.max_image_height = Some(WIDEST);
    limits.max_alloc = Some(80_000_000);
    r.limits(limits);
    r.decode().ok()
}

fn write(picture: &DynamicImage, to: &Path) -> Option<()> {
    let small = if picture.width() > SIDE || picture.height() > SIDE {
        picture.thumbnail(SIDE, SIDE)
    } else {
        picture.clone()
    };
    let mut png = Vec::new();
    let how = PngEncoder::new_with_quality(&mut png, CompressionType::Fast, FilterType::NoFilter);
    small.to_rgba8().write_with_encoder(how).ok()?;
    let mut f = File::options()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(to)
        .ok()?;
    f.write_all(&png).ok()
}

/// True if `to` is now a small picture.
pub fn keep_points(points: &Points, to: &Path) -> bool {
    points.picture().and_then(|p| write(&p, to)).is_some()
}

pub fn keep_file(from: &str, to: &Path) -> bool {
    local(from)
        .and_then(|p| read(&p))
        .and_then(|p| write(&p, to))
        .is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_that_lie_are_refused() {
        let d = tempfile::tempdir().unwrap();
        let to = d.path().join("a.png");
        let data = vec![200; 400 * 300 * 4];
        let good = || Points {
            width: 400,
            height: 300,
            stride: 1600,
            alpha: true,
            bits: 8,
            channels: 4,
            data: &data,
        };
        assert!(keep_points(&good(), &to));
        let p = image::open(&to).unwrap();
        assert_eq!((p.width(), p.height()), (168, 126));
        for bad in [
            Points {
                width: -1,
                ..good()
            },
            Points {
                height: 301,
                ..good()
            },
            Points {
                width: i32::MAX,
                stride: i32::MAX,
                ..good()
            },
            Points {
                stride: 10,
                ..good()
            },
            Points { bits: 16, ..good() },
            Points {
                channels: 3,
                ..good()
            },
            Points {
                data: &[],
                ..good()
            },
        ] {
            assert!(!keep_points(&bad, &to));
        }
    }

    #[test]
    fn only_files_here() {
        let d = tempfile::tempdir().unwrap();
        let (a, to) = (d.path().join("a b.png"), d.path().join("out.png"));
        RgbImage::new(20, 20).save(&a).unwrap();
        let a = a.to_str().unwrap();
        assert!(keep_file(a, &to) && keep_file(&format!("file://{}", a.replace(' ', "%20")), &to));
        for bad in [
            "https://x.example/a.png",
            "//x/a.png",
            "a.png",
            "/dev/zero",
            "/etc/passwd",
            "file://host/a.png",
            "",
            "/",
        ] {
            assert!(!keep_file(bad, &to), "{bad}");
        }
    }
}
