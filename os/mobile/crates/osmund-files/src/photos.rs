//! The phone's pictures and videos, newest first and by month, and turning and cropping one into a copy. Only names,
//! dates and the first few bytes of a file are looked at here; pictures are decoded when they are on the screen.

use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use osmund_clock::commands::local_zone;
use osmund_clock::zone::{day_of, Zone};
use rustix::fs::{renameat_with, RenameFlags, CWD};

use crate::{picture, words};

/// Nobody has more, and a folder that goes round in circles ends somewhere.
const MOST: usize = 100_000;
const DEEPEST: usize = 8;
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Photo {
    pub path: PathBuf,
    /// As the clock showed when it was taken, in seconds
    pub at: i64,
    pub film: bool,
}

/// Where pictures are: the camera's folder is in Pictures.
pub fn folders(home: &Path) -> Vec<PathBuf> {
    ["Pictures", "Videos", "DCIM", "Downloads"]
        .iter()
        .map(|f| home.join(f))
        .collect()
}

pub fn all(folders: &[PathBuf]) -> Vec<Photo> {
    let zone = local_zone();
    let mut out = vec![];
    for f in folders {
        look(f, 0, &zone, &mut out);
    }
    out.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| b.path.cmp(&a.path)));
    out
}

fn look(folder: &Path, deep: usize, zone: &Zone, out: &mut Vec<Photo>) {
    for e in fs::read_dir(folder).into_iter().flatten().flatten() {
        if out.len() >= MOST {
            return;
        }
        let name = e.file_name();
        let name = name.to_string_lossy();
        // What a link leads to is found where it is
        let Ok(kind) = e.file_type() else { continue };
        if name.starts_with('.') {
            continue;
        }
        if kind.is_dir() {
            if deep < DEEPEST {
                look(&e.path(), deep + 1, zone, out);
            }
            continue;
        }
        let film = match words::kind(&name) {
            _ if !kind.is_file() => continue,
            "picture" | "photo" => false,
            "video" | "film" if !is_sound(&name) => true,
            _ => continue,
        };
        let path = e.path();
        let at = date_in(&name)
            .or_else(|| (!film).then(|| taken(&path)).flatten())
            .or_else(|| {
                let t = e.metadata().ok()?.modified().ok()?;
                let s = i64::try_from(t.duration_since(UNIX_EPOCH).ok()?.as_secs()).ok()?;
                Some(s + zone.offset(s))
            })
            .unwrap_or(0);
        out.push(Photo { path, at, film });
    }
}

fn is_sound(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    low.ends_with(".m4a") || low.ends_with(".aac")
}

fn moment(n: [i64; 6]) -> Option<i64> {
    let [y, mo, d, h, mi, s] = n;
    let fits = (1970..2100).contains(&y)
        && (1..=12).contains(&mo)
        && (1..=31).contains(&d)
        && (0..24).contains(&h)
        && (0..60).contains(&mi)
        && (0..=60).contains(&s);
    fits.then(|| day_of(y, mo, d) * 86_400 + h * 3600 + mi * 60 + s)
}

/// The date that cameras put in names: IMG_20270131_140500.jpg, 2027-01-31 14.05.00.png
fn date_in(name: &str) -> Option<i64> {
    let runs: Vec<&str> = name
        .split(|c: char| !c.is_ascii_digit())
        .filter(|r| !r.is_empty())
        .collect();
    let n = |t: &str| t.parse::<i64>().ok();
    for (i, r) in runs.iter().enumerate() {
        let (date, next) = if r.len() == 8 || r.len() == 14 {
            ([n(&r[..4])?, n(&r[4..6])?, n(&r[6..8])?], i + 1)
        } else if r.len() == 4 && runs.len() > i + 2 && runs[i + 1].len() == 2 {
            ([n(r)?, n(runs[i + 1])?, n(runs[i + 2])?], i + 3)
        } else {
            continue;
        };
        let time = if r.len() == 14 {
            [n(&r[8..10])?, n(&r[10..12])?, n(&r[12..])?]
        } else {
            match runs.get(next) {
                Some(t) if t.len() == 6 || t.len() == 9 => {
                    [n(&t[..2])?, n(&t[2..4])?, n(&t[4..6])?]
                }
                Some(h) if h.len() == 2 && runs.get(next + 1).is_some_and(|m| m.len() == 2) => {
                    let s = runs.get(next + 2).filter(|s| s.len() == 2);
                    [n(h)?, n(runs[next + 1])?, s.map_or(Some(0), |s| n(s))?]
                }
                _ => [12, 0, 0],
            }
        };
        if let Some(at) = moment([date[0], date[1], date[2], time[0], time[1], time[2]]) {
            return Some(at);
        }
    }
    None
}

/// When a JPEG says it was taken. Only its first 64 kB are read, and nothing in it is believed to be where it says.
fn taken(path: &Path) -> Option<i64> {
    let low = path.extension()?.to_string_lossy().to_ascii_lowercase();
    if low != "jpg" && low != "jpeg" {
        return None;
    }
    let mut b = vec![];
    File::open(path)
        .ok()?
        .take(65_536)
        .read_to_end(&mut b)
        .ok()?;
    let at = b.windows(6).take(4096).position(|w| w == b"Exif\0\0")? + 6;
    exif_date(b.get(at..)?)
}

fn exif_date(t: &[u8]) -> Option<i64> {
    let big = match t.get(..2)? {
        b"MM" => true,
        b"II" => false,
        _ => return None,
    };
    let two = |at: usize| -> Option<usize> {
        let b: [u8; 2] = t.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(usize::from(if big {
            u16::from_be_bytes(b)
        } else {
            u16::from_le_bytes(b)
        }))
    };
    let four = |at: usize| -> Option<usize> {
        let b: [u8; 4] = t.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(if big {
            u32::from_be_bytes(b)
        } else {
            u32::from_le_bytes(b)
        } as usize)
    };
    let find = |list: usize, tag: usize| -> Option<usize> {
        let n = two(list)?.min(200);
        (0..n)
            .map(|i| list + 2 + i * 12)
            .find(|at| two(*at) == Some(tag))
            .and_then(|at| four(at + 8))
    };
    let first = four(4)?;
    // When it was taken, or else when it was written
    let at = find(first, 0x8769)
        .and_then(|sub| find(sub, 0x9003))
        .or_else(|| find(first, 0x0132))?;
    let text = std::str::from_utf8(t.get(at..at.checked_add(19)?)?).ok()?;
    let mut n = [0; 6];
    for (i, part) in text.split([':', ' ']).enumerate().take(6) {
        n[i] = part.parse().ok()?;
    }
    moment(n)
}

/// The months there are and how many each has, in the order of the list.
pub fn months(list: &[Photo]) -> Vec<(String, usize)> {
    let mut out: Vec<(String, usize)> = vec![];
    let mut last = (0, 0);
    for p in list {
        let month = month_of(p.at.div_euclid(86_400));
        match out.last_mut() {
            Some(m) if last == month => m.1 += 1,
            _ => out.push((format!("{} {}", MONTHS[month.1 as usize - 1], month.0), 1)),
        }
        last = month;
    }
    out
}

fn month_of(day: i64) -> (i64, i64) {
    let mut y = 1970 + day.div_euclid(366);
    while day_of(y + 1, 1, 1) <= day {
        y += 1;
    }
    let mut m = 1;
    while m < 12 && day_of(y, m + 1, 1) <= day {
        m += 1;
    }
    (y, m)
}

/// "31 January 2027, 14:05"
pub fn when(at: i64) -> String {
    let (day, s) = (at.div_euclid(86_400), at.rem_euclid(86_400));
    let (y, m) = month_of(day);
    format!(
        "{} {} {y}, {:02}:{:02}",
        day - day_of(y, m, 1) + 1,
        MONTHS[m as usize - 1],
        s / 3600,
        s / 60 % 60
    )
}

/// Turned by quarters to the right and cut to a part of it (shares from 0 to 1, of the picture as it is then), into
/// a file of its own beside it. The first one is never touched. Says what the new one is called.
pub fn edited(path: &Path, quarters: u64, part: [f64; 4]) -> Result<PathBuf, String> {
    let full = || "There isn’t room to save the picture".to_string();
    let open = picture::Open::read(path)?;
    let new = open.turned(quarters, part);
    let png = path
        .extension()
        .is_some_and(|e| e.to_string_lossy().eq_ignore_ascii_case("png"));
    let end = if png { "png" } else { "jpg" };
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let stem = stem.split(" edited").next().unwrap_or_default();
    let folder = path.parent().ok_or_else(full)?;
    let temp = folder.join(format!(".osmund-{}.part", std::process::id()));
    let made = (|| -> Option<()> {
        let f = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&temp)
            .ok()?;
        let mut out = BufWriter::new(f);
        if png {
            new.write_with_encoder(PngEncoder::new(&mut out)).ok()?;
        } else {
            new.write_with_encoder(JpegEncoder::new_with_quality(&mut out, 93))
                .ok()?;
        }
        out.flush().ok()?;
        let f = out.into_inner().ok()?;
        // Beside the first one in the list, a second later
        if let Some(t) = fs::metadata(path).ok().and_then(|m| m.modified().ok()) {
            let _ = f.set_modified(t + Duration::from_secs(1));
        }
        f.sync_all().ok()
    })();
    if made.is_none() {
        let _ = fs::remove_file(&temp);
        return Err(full());
    }
    for n in 1..1000 {
        let to = folder.join(if n == 1 {
            format!("{stem} edited.{end}")
        } else {
            format!("{stem} edited {n}.{end}")
        });
        match renameat_with(CWD, &temp, CWD, &to, RenameFlags::NOREPLACE) {
            Ok(()) => return Ok(to),
            Err(rustix::io::Errno::EXIST) => {}
            Err(_) => break,
        }
    }
    let _ = fs::remove_file(&temp);
    Err(full())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::RgbImage;

    #[test]
    fn dates_in_names() {
        for (n, w) in [
            ("IMG_20270131_140500.jpg", "31 January 2027, 14:05"),
            ("PXL_20261225_081530123.jpg", "25 December 2026, 08:15"),
            ("VID-20261231-WA0001.mp4", "31 December 2026, 12:00"),
            ("2026-12-31 14.02.11.png", "31 December 2026, 14:02"),
            ("osmund-20270101-093000.png", "1 January 2027, 09:30"),
            ("20270101093000.png", "1 January 2027, 09:30"),
        ] {
            assert_eq!(date_in(n).map(when).as_deref(), Some(w), "{n}");
        }
        for n in [
            "IMG_0001.jpg",
            "99999999.jpg",
            "20271399_1.jpg",
            "é.jpg",
            "12345678901234.jpg",
            "",
        ] {
            assert_eq!(date_in(n), None, "{n}");
        }
    }

    #[test]
    fn dates_in_pictures() {
        let mut t = b"II*\0\x08\0\0\0\x01\0\x69\x87\x04\0\x01\0\0\0\x1a\0\0\0\0\0\0\0".to_vec();
        t.extend(b"\x01\0\x03\x90\x02\0\x14\0\0\0\x2c\0\0\0\0\0\0\0");
        t.extend(b"2026:07:04 10:20:30\0");
        assert_eq!(
            exif_date(&t).map(when).as_deref(),
            Some("4 July 2026, 10:20")
        );
        // Any of it broken is no date, and nothing worse
        for i in 0..t.len() {
            exif_date(&t[..i]);
            for v in [0, 1, 0x7f, 0xff] {
                let mut b = t.clone();
                b[i] = v;
                exif_date(&b);
            }
        }
    }

    #[test]
    fn by_month_newest_first() {
        let d = tempfile::tempdir().unwrap();
        let sub = d.path().join("Pictures/OSmund");
        fs::create_dir_all(&sub).unwrap();
        for n in [
            "IMG_20270102_100000.jpg",
            "IMG_20270101_100000.jpg",
            "IMG_20261230_100000.jpg",
            "VID_20261231_100000.avi",
            "song.mp3",
            ".hidden.jpg",
            "voice.m4a",
        ] {
            fs::write(sub.join(n), "x").unwrap();
        }
        std::os::unix::fs::symlink(d.path(), sub.join("round")).unwrap();
        let all = all(&folders(d.path()));
        assert_eq!(
            months(&all),
            [("January 2027".into(), 2), ("December 2026".into(), 2)]
        );
        assert!(all[2].film && !all[0].film);
    }

    #[test]
    fn a_copy_turned_and_cut() {
        let d = tempfile::tempdir().unwrap();
        let from = d.path().join("a.png");
        // Red on the left, black on the right
        RgbImage::from_fn(80, 40, |x, _| {
            image::Rgb([if x < 40 { 200 } else { 0 }, 0, 0])
        })
        .save(&from)
        .unwrap();
        let was = fs::read(&from).unwrap();
        let one = edited(&from, 1, [0.0, 0.0, 1.0, 0.5]).unwrap();
        assert_eq!(one.file_name().unwrap(), "a edited.png");
        let p = image::open(&one).unwrap().to_rgb8();
        assert_eq!((p.dimensions(), p.get_pixel(20, 20)[0]), ((40, 40), 200));
        let two = edited(&one, 0, [0.0, 0.0, 1.0, 1.0]).unwrap();
        assert_eq!(two.file_name().unwrap(), "a edited 2.png");
        assert_eq!(fs::read(&from).unwrap(), was);
        fs::write(&from, "no").unwrap();
        assert!(edited(&from, 1, [0.0; 4]).is_err());
        assert_eq!(fs::read_dir(d.path()).unwrap().count(), 3);
    }
}
