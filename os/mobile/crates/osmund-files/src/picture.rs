//! Pictures, made ready for the shell, which reads PNG only and shows them in software. Everything is
//! decoded in memory-safe code, with a limit on how much memory a file may ask for.

use std::collections::hash_map::DefaultHasher;
use std::fs::{self, File};
use std::hash::{Hash, Hasher};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{DynamicImage, ImageDecoder, ImageReader, Limits, RgbImage};

/// Small pictures kept from last time may take this much of the disk.
const KEEP: u64 = 100_000_000;

/// The first picture of a video that is a run of JPEGs, as our camera's are.
fn first_of(path: &Path) -> Option<DynamicImage> {
    let mut b = vec![];
    File::open(path)
        .ok()?
        .take(4_000_000)
        .read_to_end(&mut b)
        .ok()?;
    if !b.starts_with(b"RIFF") {
        return None;
    }
    let at = b.windows(3).position(|w| w == [0xff, 0xd8, 0xff])?;
    let mut r = ImageReader::with_format(io::Cursor::new(&b[at..]), image::ImageFormat::Jpeg);
    let mut limits = Limits::default();
    limits.max_image_width = Some(8000);
    limits.max_image_height = Some(8000);
    limits.max_alloc = Some(300_000_000);
    r.limits(limits);
    r.decode().ok()
}

fn read(path: &Path) -> Result<DynamicImage, String> {
    let no = |_| "This picture can't be read. It may be damaged".to_string();
    let mut file = ImageReader::open(path)
        .map_err(|_| "This picture can't be opened".to_string())?
        .with_guessed_format()
        .map_err(|_| "This picture can't be opened".to_string())?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(20_000);
    limits.max_image_height = Some(20_000);
    limits.max_alloc = Some(600_000_000);
    file.limits(limits);
    let mut decoder = file.into_decoder().map_err(no)?;
    let turn = decoder.orientation().map_err(no)?;
    let mut picture = DynamicImage::from_decoder(decoder).map_err(no)?;
    picture.apply_orientation(turn);
    Ok(picture)
}

/// Onto white, as paper is, where a picture lets things through.
fn flat(picture: &DynamicImage) -> RgbImage {
    if !picture.color().has_alpha() {
        return picture.to_rgb8();
    }
    let from = picture.to_rgba8();
    RgbImage::from_fn(from.width(), from.height(), |x, y| {
        let [r, g, b, a] = from.get_pixel(x, y).0;
        let a = u32::from(a);
        let mix = |c: u8| ((u32::from(c) * a + 255 * (255 - a)) / 255) as u8;
        image::Rgb([mix(r), mix(g), mix(b)])
    })
}

fn sized(picture: &DynamicImage, wide: u32, high: u32) -> RgbImage {
    let (pw, ph) = (f64::from(picture.width()), f64::from(picture.height()));
    let k = (f64::from(wide) / pw).min(f64::from(high) / ph);
    let side = |n: f64| ((n * k).round() as u32).max(1);
    // Shrinking takes the average, which is quick; growing goes smoothly
    if k <= 1.0 {
        flat(&picture.thumbnail_exact(side(pw), side(ph)))
    } else {
        flat(&picture.resize_exact(side(pw), side(ph), image::imageops::FilterType::Triangle))
    }
}

/// The picture someone is looking at.
pub struct Open(DynamicImage);

impl Open {
    pub fn read(path: &Path) -> Result<Self, String> {
        read(path).map(Self)
    }

    /// Turned by quarters to the right, then cut to a part of it.
    pub fn turned(&self, quarters: u64, [x, y, w, h]: [f64; 4]) -> RgbImage {
        let p = match quarters % 4 {
            1 => self.0.rotate90(),
            2 => self.0.rotate180(),
            3 => self.0.rotate270(),
            _ => self.0.clone(),
        };
        let (pw, ph) = (p.width(), p.height());
        let at = |share: f64, all: u32| {
            let share = if share.is_finite() {
                share.clamp(0.0, 1.0)
            } else {
                0.0
            };
            (share * f64::from(all)).round() as u32
        };
        let (left, top) = (at(x, pw).min(pw - 1), at(y, ph).min(ph - 1));
        let (wide, high) = (at(w, pw).clamp(1, pw - left), at(h, ph).clamp(1, ph - top));
        flat(&p.crop_imm(left, top, wide, high))
    }

    /// All of it, as big as fits.
    pub fn whole(&self, wide: u32, high: u32) -> RgbImage {
        sized(&self.0, wide, high)
    }

    /// The part in view while zoomed in: `x`, `y`, `w` and `h` are shares of the picture, from 0 to 1.
    pub fn part(&self, [x, y, w, h]: [f64; 4], wide: u32, high: u32) -> RgbImage {
        let (pw, ph) = (f64::from(self.0.width()), f64::from(self.0.height()));
        let at = |share: f64, all: f64| (share.clamp(0.0, 1.0) * all) as u32;
        let (left, top) = (at(x, pw - 1.0), at(y, ph - 1.0));
        sized(
            &self
                .0
                .crop_imm(left, top, at(w, pw).max(1), at(h, ph).max(1)),
            wide,
            high,
        )
    }
}

/// A small square one for a list. It is kept, and made again when the file changes.
pub fn small(path: &Path, side: u32, kept: &Path) -> Option<PathBuf> {
    let m = fs::metadata(path).ok()?;
    let film = crate::words::kind(&path.to_string_lossy()) == "film";
    if !m.is_file() || (m.len() > 200_000_000 && !film) {
        return None;
    }
    let mut h = DefaultHasher::new();
    (path, m.len(), m.modified().ok()?, side).hash(&mut h);
    let file = kept.join(format!("{:016x}.png", h.finish()));
    if file.exists() {
        return Some(file);
    }
    let picture = if film {
        first_of(path)?
    } else {
        read(path).ok()?
    };
    let (w, h) = (picture.width(), picture.height());
    let edge = w.min(h);
    let square = sized(
        &picture.crop_imm((w - edge) / 2, (h - edge) / 2, edge, edge),
        side,
        side,
    );
    fs::create_dir_all(kept).ok()?;
    let part = file.with_extension("part");
    let out = BufWriter::new(File::create(&part).ok()?);
    let png = PngEncoder::new_with_quality(out, CompressionType::Fast, FilterType::NoFilter);
    if square.write_with_encoder(png).is_err() || fs::rename(&part, &file).is_err() {
        let _ = fs::remove_file(&part);
        return None;
    }
    Some(file)
}

/// Lets go of the oldest small pictures when there are too many.
pub fn tidy(kept: &Path) {
    let Ok(all) = fs::read_dir(kept) else { return };
    let mut all: Vec<_> = all
        .flatten()
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            Some((m.modified().ok()?, m.len(), e.path()))
        })
        .collect();
    let mut total: u64 = all.iter().map(|a| a.1).sum();
    if total <= KEEP {
        return;
    }
    all.sort();
    for (_, size, path) in all {
        if total <= KEEP / 2 {
            break;
        }
        if fs::remove_file(path).is_ok() {
            total -= size;
        }
    }
}

/// Writes a PNG without squeezing it: the file is big and lives in memory, and the shell shows it more
/// than twice as soon.
pub fn write_plain(picture: &RgbImage, to: &Path) -> io::Result<()> {
    let row = picture.width() as usize * 3;
    let mut raw = Vec::with_capacity((row + 1) * picture.height() as usize);
    for line in picture.as_raw().chunks_exact(row) {
        raw.push(0);
        raw.extend_from_slice(line);
    }
    let mut data = Vec::with_capacity(raw.len() + raw.len() / 65_535 * 5 + 16);
    data.extend([0x78, 0x01]);
    let mut pieces = raw.chunks(65_535).peekable();
    while let Some(p) = pieces.next() {
        let n = p.len() as u16;
        data.push(u8::from(pieces.peek().is_none()));
        data.extend(n.to_le_bytes());
        data.extend((!n).to_le_bytes());
        data.extend_from_slice(p);
    }
    let (mut a, mut b) = (1_u32, 0_u32);
    for p in raw.chunks(5552) {
        for byte in p {
            a += u32::from(*byte);
            b += a;
        }
        a %= 65_521;
        b %= 65_521;
    }
    data.extend((b << 16 | a).to_be_bytes());

    let part = to.with_extension("part");
    let mut f = BufWriter::new(File::create(&part)?);
    f.write_all(b"\x89PNG\r\n\x1a\n")?;
    let mut head = picture.width().to_be_bytes().to_vec();
    head.extend(picture.height().to_be_bytes());
    head.extend([8, 2, 0, 0, 0]);
    let table: [u32; 256] = std::array::from_fn(|i| {
        (0..8).fold(i as u32, |c, _| {
            if c & 1 == 1 {
                0xedb8_8320 ^ (c >> 1)
            } else {
                c >> 1
            }
        })
    });
    for (name, body) in [(b"IHDR", &head), (b"IDAT", &data), (b"IEND", &Vec::new())] {
        f.write_all(&(body.len() as u32).to_be_bytes())?;
        f.write_all(name)?;
        f.write_all(body)?;
        let crc = name
            .iter()
            .chain(body)
            .fold(!0_u32, |c, b| table[usize::from(c as u8 ^ b)] ^ (c >> 8));
        f.write_all(&(!crc).to_be_bytes())?;
    }
    f.flush()?;
    fs::rename(part, to)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_png_reads_back_the_same() {
        let d = tempfile::tempdir().unwrap();
        let p = RgbImage::from_fn(301, 211, |x, y| {
            image::Rgb([x as u8, y as u8, (x * y) as u8])
        });
        write_plain(&p, &d.path().join("a.png")).unwrap();
        assert_eq!(image::open(d.path().join("a.png")).unwrap().to_rgb8(), p);
    }

    #[test]
    fn small_ones_are_square_kept_and_made_again() {
        let d = tempfile::tempdir().unwrap();
        let from = d.path().join("a.png");
        RgbImage::new(80, 40).save(&from).unwrap();
        let kept = d.path().join("kept");
        let one = small(&from, 30, &kept).unwrap();
        assert_eq!(image::image_dimensions(&one).unwrap(), (30, 30));
        assert_eq!(small(&from, 30, &kept).unwrap(), one);
        RgbImage::new(90, 40).save(&from).unwrap();
        assert_ne!(small(&from, 30, &kept).unwrap(), one);
        fs::write(&from, "no picture").unwrap();
        assert!(small(&from, 30, &kept).is_none());
        assert!(Open::read(&from).is_err());
    }

    #[test]
    fn the_part_in_view_is_the_right_one() {
        let p = RgbImage::from_fn(100, 100, |x, _| {
            image::Rgb([if x < 50 { 0 } else { 200 }, 0, 0])
        });
        let open = Open(p.into());
        let right = open.part([0.6, 0.2, 0.3, 0.3], 60, 60);
        assert_eq!(
            (right.width(), right.height(), right.get_pixel(0, 0)[0]),
            (60, 60, 200)
        );
        assert_eq!(open.whole(50, 200).dimensions(), (50, 50));
    }
}
