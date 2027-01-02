//! The live picture's file: what the shell's side finds in it, and that no reader ever gets a torn picture.

use osmund_camera::develop::{self, Look};
use osmund_camera::frame::{FrameFile, Header, Reader, Seen, HEADER};
use osmund_camera::live;
use osmund_camera::raw::{Bayer, Raw};
use std::os::unix::fs::{symlink, FileExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// In memory, as on the phone.
fn file(name: &str) -> PathBuf {
    let dir = if Path::new("/dev/shm").is_dir() {
        PathBuf::from("/dev/shm")
    } else {
        std::env::temp_dir()
    };
    let p = dir.join(format!("osmund-frame-{}-{name}", std::process::id()));
    let _ = std::fs::remove_file(&p);
    p
}

fn scene(bayer: Bayer, w: usize, h: usize) -> Raw {
    develop::pretend(w, h, bayer, |x, y| {
        [
            x as f32 / w as f32,
            y as f32 / h as f32,
            ((x / 9 + y / 7) % 5) as f32 / 5.0,
        ]
    })
}

#[test]
fn the_fast_picture_is_the_careful_one_in_every_layout_and_turn() {
    for bayer in [Bayer::Rggb, Bayer::Grbg, Bayer::Gbrg, Bayer::Bggr] {
        // Sizes that leave rests everywhere: runs of 64, sixteen rows, four threads
        for (w, h) in [(280, 146), (8, 4), (132, 60)] {
            let raw = scene(bayer, w, h);
            for turns in 0..4 {
                for corners in [0.0, 0.4] {
                    let look = Look {
                        turns,
                        corners,
                        ..Look::default()
                    };
                    let want = develop::develop_small(&raw, &look, 1);
                    let (w, h) = live::size(&raw, turns);
                    assert_eq!((w, h), (want.width, want.height));
                    let mut got = vec![9; w * h * 4];
                    live::develop(&raw, &look, &develop::meter(&raw, look.black), &mut got, 3);
                    assert!(got.chunks(4).all(|p| p[3] == 255));
                    let rgb = live::picture(w, h, &got).rgb;
                    let off = rgb.iter().zip(&want.rgb).map(|(a, b)| a.abs_diff(*b)).max();
                    assert!(
                        off <= Some(1),
                        "{bayer:?} {w}x{h} turned {turns}, corners {corners}: {off:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_mirror_swaps_left_and_right_only() {
    let mut p: Vec<u8> = (0..24).collect();
    live::mirror(3, &mut p);
    let first: Vec<u8> = p.chunks(4).map(|c| c[0]).collect();
    assert_eq!(first, [8, 4, 0, 20, 16, 12]);
    assert_eq!(p[..4], [8, 9, 10, 11]);
}

#[test]
fn the_file_is_what_was_agreed() {
    let p = file("agreed");
    let mut f = FrameFile::open(&p).unwrap();
    let bytes = |at: usize, n: usize| std::fs::read(&p).unwrap()[at..at + n].to_vec();
    let number = |at: usize| u32::from_le_bytes(bytes(at, 4).try_into().unwrap()) as usize;
    let count = || u64::from_le_bytes(bytes(24, 8).try_into().unwrap());

    let m = std::fs::symlink_metadata(&p).unwrap();
    assert!(m.is_file() && m.permissions().mode() & 0o7777 == 0o600);
    assert_eq!((bytes(0, 8), count()), (b"OSFRAME1".to_vec(), 0));
    let mut r = Reader::open(&p).unwrap();
    assert_eq!(r.read(9, || {}).unwrap(), Seen::Nothing);

    let (mut last, mut size, mut places) = (0, 0, std::collections::BTreeSet::new());
    for n in 0..8u8 {
        f.write(6, 5, |b| b.fill(n)).unwrap();
        assert_eq!(
            (number(8), number(12), number(16), number(20)),
            (6, 5, 24, 0)
        );
        assert_eq!(bytes(36, 28), [0; 28]);
        assert!(last == 0 || count() == last + 1);
        last = count();
        let at = number(32);
        assert!(at >= HEADER);
        assert_eq!(bytes(at, 120), [n; 120]);
        places.insert(at);
        assert!(matches!(r.read(1, || {}).unwrap(), Seen::Picture(h) if h.number == last));
        assert_eq!(r.pixels, [n; 120]);
        assert_eq!(r.read(1, || {}).unwrap(), Seen::Nothing);
        let now = std::fs::metadata(&p).unwrap().len();
        assert!(size == 0 || now == size);
        size = now;
    }
    // Four in turn, none on top of another
    let places: Vec<usize> = places.into_iter().collect();
    assert_eq!(places.len(), 4);
    assert!(places.windows(2).all(|w| w[1] - w[0] >= 120));

    // Another size: larger, then smaller. The same file all along, and it never shrinks
    let which = m.ino();
    for (w, h) in [(90, 70), (4, 4), (4096, 1)] {
        f.write(w, h, |b| b.fill(7)).unwrap();
        assert!(matches!(r.read(9, || {}).unwrap(), Seen::Picture(h) if h.width as usize == w));
        assert_eq!(r.pixels, vec![7; w * h * 4]);
        let m = std::fs::metadata(&p).unwrap();
        assert!(m.len() >= size && m.ino() == which);
        size = m.len();
    }
    for (w, h) in [(0, 4), (4, 0), (4097, 4), (4, 4097)] {
        assert!(f.write(w, h, |_| {}).is_err());
    }
    // One camera at a time
    assert!(FrameFile::open(&p).is_err_and(|e| e.contains("already open")));

    // Closed: the same file and size, "none yet", and nothing of the pictures left
    let end = count();
    drop(f);
    let m = std::fs::metadata(&p).unwrap();
    assert_eq!((m.ino(), m.len(), count()), (which, size, 0));
    assert!(std::fs::read(&p).unwrap()[HEADER..].iter().all(|b| *b == 0));
    assert!(m.blocks() * 512 <= 4096, "only the header takes memory");
    assert_eq!(r.read(9, || {}).unwrap(), Seen::Nothing);

    // The next camera uses it again, with numbers that were never there before
    std::thread::sleep(Duration::from_millis(30));
    let mut f = FrameFile::open(&p).unwrap();
    f.write(4, 4, |b| b.fill(1)).unwrap();
    assert_eq!(std::fs::metadata(&p).unwrap().ino(), which);
    assert!(count() > end);
    drop(f);
    std::fs::remove_file(p).unwrap();
}

#[test]
fn a_link_or_a_file_of_others_is_replaced_and_never_written_through() {
    let (p, other) = (file("link"), file("other"));
    std::fs::write(&other, "precious").unwrap();
    let hurdles: [&dyn Fn(); 4] = [
        &|| symlink(&other, &p).unwrap(),
        &|| std::fs::hard_link(&other, &p).unwrap(),
        &|| {
            std::fs::write(&p, "open to all").unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o666)).unwrap();
        },
        &|| drop(std::os::unix::net::UnixListener::bind(&p).unwrap()),
    ];
    for hurdle in hurdles {
        hurdle();
        let mut f = FrameFile::open(&p).unwrap();
        f.write(4, 4, |b| b.fill(1)).unwrap();
        let m = std::fs::symlink_metadata(&p).unwrap();
        assert!(m.is_file() && m.nlink() == 1 && m.permissions().mode() & 0o7777 == 0o600);
        drop(f);
        std::fs::remove_file(&p).unwrap();
        assert_eq!(std::fs::read(&other).unwrap(), b"precious");
    }
    std::fs::remove_file(other).unwrap();
}

#[test]
fn a_picture_left_by_a_camera_that_was_cut_off_is_wiped() {
    let p = file("left");
    let h = Header {
        width: 4,
        height: 4,
        stride: 16,
        format: 0,
        number: 77,
        offset: 64,
    };
    let f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&p)
        .unwrap();
    f.set_permissions(std::fs::Permissions::from_mode(0o600))
        .unwrap();
    f.write_all_at(&h.bytes(), 0).unwrap();
    f.write_all_at(&[200; 64], 64).unwrap();
    let mut r = Reader::open(&p).unwrap();
    assert_eq!(r.read(1, || {}).unwrap(), Seen::Picture(h));
    let held = FrameFile::open(&p).unwrap();
    assert!(std::fs::read(&p).unwrap()[64..].iter().all(|b| *b == 0));
    let mut r = Reader::open(&p).unwrap();
    assert_eq!(r.read(1, || {}).unwrap(), Seen::Nothing);
    drop(held);
    std::fs::remove_file(p).unwrap();
}

/// Each picture is filled with one value, another for each of 251 in a row, so two mixed can't be missed.
fn colour(number: u64) -> u8 {
    (number % 251) as u8
}

/// A writer as fast as it can go, with sizes that change, against readers of several speeds.
/// OSMUND_TORN_SECONDS makes it longer.
#[test]
fn no_reader_ever_gets_a_torn_picture() {
    let seconds = std::env::var("OSMUND_TORN_SECONDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(3);
    let p = file("torn");
    let mut f = FrameFile::open(&p).unwrap();
    let stop = AtomicBool::new(false);
    let (written, results) = std::thread::scope(|s| {
        let (p, stop) = (&p, &stop);
        // How many rows between pauses, and how long a pause: from flat out to about 25 ms a picture
        let readers: Vec<_> = [(4096, 0), (64, 0), (64, 20), (32, 300), (16, 400)]
            .into_iter()
            .map(|(lines, pause)| {
                s.spawn(move || {
                    let mut r = Reader::open(p).unwrap();
                    let (mut whole, mut torn, mut late, mut late_torn) = (0u32, 0u32, 0u32, 0u32);
                    while !stop.load(Ordering::Relaxed) {
                        let seen = r
                            .read(lines, || {
                                if pause > 0 {
                                    std::thread::sleep(Duration::from_micros(pause));
                                }
                            })
                            .unwrap();
                        // Every byte like the one before it, and the first one right
                        let mixed = |h: &Header, p: &[u8]| {
                            p[0] != colour(h.number) || p[1..] != p[..p.len() - 1]
                        };
                        match seen {
                            Seen::Nothing => std::thread::yield_now(),
                            Seen::Picture(h) if mixed(&h, &r.pixels) => torn += 1,
                            Seen::Picture(_) => whole += 1,
                            Seen::Late(h) => {
                                late += 1;
                                late_torn += u32::from(mixed(&h, &r.pixels));
                            }
                        }
                    }
                    (lines, pause, whole, torn, late, late_torn)
                })
            })
            .collect();
        let (since, mut n) = (Instant::now(), 0u64);
        while since.elapsed() < Duration::from_secs(seconds) {
            // Larger twice: the file grows, and the old places are given back, under the readers' hands
            let (w, h) = [(504, 377), (754, 1008), (900, 1200)][n as usize / 300 % 3];
            let c = colour(f.next());
            f.write(w, h, |b| b.fill(c)).unwrap();
            n += 1;
            // Bursts and rests: slow readers get a chance too, as they do at 30 a second
            if n.is_multiple_of(40) {
                std::thread::sleep(Duration::from_millis(60));
            }
        }
        stop.store(true, Ordering::Relaxed);
        let all: Vec<_> = readers.into_iter().map(|r| r.join().unwrap()).collect();
        (n, all)
    });
    println!("{written} pictures written");
    let mut would_be_torn = 0;
    for (lines, pause, whole, torn, late, late_torn) in &results {
        println!(
            "reader {lines:>4} rows, {pause:>3} us rest: {whole:>6} whole, {torn} torn, {late:>5} thrown away ({late_torn} of them torn)"
        );
        would_be_torn += late_torn;
    }
    for (_, _, whole, torn, ..) in &results {
        assert_eq!(*torn, 0, "a torn picture got through");
        assert!(
            *whole > 0,
            "a reader that never got a picture proves nothing"
        );
    }
    assert!(
        would_be_torn > 0,
        "without the rule there were no torn pictures either: the test can't see them"
    );
    drop(f);
    std::fs::remove_file(p).unwrap();
}

/// Shows one frame `left` times, then the camera is closed.
struct Few {
    raw: Raw,
    left: u32,
    send: std::sync::mpsc::Sender<String>,
    look: Look,
    mirror: bool,
}

struct FewSource<'a> {
    raw: &'a Raw,
    left: u32,
    send: std::sync::mpsc::Sender<String>,
}

impl osmund_camera::source::Source for FewSource<'_> {
    fn frame(&mut self) -> Result<Raw, String> {
        self.left -= 1;
        if self.left == 0 {
            self.send.send(r#"{"do":"quit"}"#.to_owned()).unwrap();
        }
        Ok(self.raw.clone())
    }
    fn now(&self) -> (f32, f32) {
        (0.01, 1.0)
    }
}

impl osmund_camera::source::Eye for Few {
    fn name(&self) -> &str {
        if self.mirror {
            "front"
        } else {
            "0.7x"
        }
    }
    fn look(&self) -> Look {
        self.look
    }
    fn mirror(&self) -> bool {
        self.mirror
    }
    fn start(
        &self,
        _: osmund_camera::source::Kind,
        _: Option<(f32, f32)>,
        _: f32,
    ) -> Result<Box<dyn osmund_camera::source::Source + '_>, String> {
        Ok(Box::new(FewSource {
            raw: &self.raw,
            left: self.left,
            send: self.send.clone(),
        }))
    }
}

#[test]
fn a_camera_that_faces_you_is_mirrored_on_screen_but_not_in_the_video() {
    use osmund_camera::fine;
    use osmund_camera::serve::{Next, Serve};
    let (p, d) = (file("front"), file("front-saved"));
    let _ = std::fs::remove_dir_all(&d);
    let (send, commands) = std::sync::mpsc::channel();
    send.send(r#"{"do":"record"}"#.to_owned()).unwrap();
    let raw = scene(Bayer::Rggb, 160, 120);
    let look = Look {
        turns: 3,
        ..Look::default()
    };
    let mut out = Vec::new();
    let mut s = Serve::new(&mut out, d.clone(), d.clone(), None, || Ok(()));
    s.frame = Some(FrameFile::open(&p).unwrap());
    s.wish.film = (120, 160);
    let eye = Few {
        raw: raw.clone(),
        left: 12,
        send,
        look,
        mirror: true,
    };
    let end = s.run(&eye, &commands);
    assert_eq!(end, Ok(Next::Quit));
    let mut seen = Reader::open(&p).unwrap();
    assert!(matches!(seen.read(9, || {}).unwrap(), Seen::Picture(_)));
    drop(s);

    let m = develop::meter(&raw, look.black);
    let look = Look {
        balance: Some((m.red_gain, m.blue_gain)),
        gain: Some(develop::lift(&m, 0.0, false)),
        ..look
    };
    let sharp = fine::size(&raw, look.turns);
    assert_eq!(sharp, (120, 160));
    let (mut room, mut full) = (Vec::new(), vec![[0; 4]; sharp.0 * sharp.1]);
    fine::develop(&raw, &look, &m, &mut room, &mut full, 1);
    let saved = osmund_camera::jpeg::encode_screen(sharp, &full, 82, 1).unwrap();
    let (w, h) = live::size(&raw, look.turns);
    assert_eq!((w, h), (60, 80));
    let mut want = vec![0; w * h * 4];
    osmund_camera::fit::fill(sharp, full.as_flattened(), (w, h), &mut want, 1);
    let unmirrored = want.clone();
    live::mirror(w, &mut want);
    assert_ne!(want, unmirrored);
    assert!(seen.pixels == want, "the viewfinder isn't mirrored");

    let text = String::from_utf8(out).unwrap();
    let count = |kind: &str| text.matches(&format!("\"event\":\"{kind}\"")).count();
    assert_eq!(
        (count("live"), count("frame"), count("video")),
        (1, 0, 1),
        "{text}"
    );
    let film = std::fs::read_dir(&d)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let film = std::fs::read(film).unwrap();
    assert!(
        film.windows(saved.len()).filter(|w| *w == saved).count() >= 5,
        "the video isn't the picture as the camera saw it"
    );
    std::fs::remove_dir_all(d).unwrap();
    std::fs::remove_file(p).unwrap();
}

#[test]
fn a_picture_fits_the_size_asked_for_exactly() {
    use osmund_camera::fit;
    // Red says how far right, green how far down, blue is always the same
    let ramp = |w: usize, h: usize| -> Vec<u8> {
        (0..w * h)
            .flat_map(|i| {
                let part = |n: usize, of: usize| ((n as f32 + 0.5) / of as f32 * 255.0) as u8;
                [77, part(i / w, h), part(i % w, w), 255]
            })
            .collect()
    };
    let old = (150, 200);
    let from = ramp(old.0, old.1);
    for threads in [1, 3] {
        for new in [
            (150, 200),
            (300, 400),
            (283, 377),
            (90, 120),
            (40, 50),
            (16, 16),
            (400, 100),
            (60, 390),
        ] {
            let (w, h) = new;
            let mut out = vec![1; w * h * 4];
            fit::fill(old, &from, new, &mut out, threads);
            // Nothing stretched: the same number of old pixels to a new one both ways, around the middle
            let scale = (w as f32 / 150.0).max(h as f32 / 200.0);
            let want = |n: usize, new: usize, old: f32| {
                (((n as f32 + 0.5 - new as f32 / 2.0) / scale + old / 2.0) / old * 255.0)
                    .clamp(0.0, 255.0)
            };
            for (i, p) in out.chunks(4).enumerate() {
                let (r, g) = (want(i % w, w, 150.0), want(i / w, h, 200.0));
                assert_eq!((p[0], p[3]), (77, 255));
                assert!(
                    (f32::from(p[2]) - r).abs() < 3.0 && (f32::from(p[1]) - g).abs() < 3.0,
                    "{new:?} at {},{}: {p:?}, not {r} {g}",
                    i % w,
                    i / w
                );
            }
        }
    }
    let mut same = vec![0; from.len()];
    fit::fill(old, &from, old, &mut same, 2);
    assert!(same == from);
    // The smallest there can be
    let mut out = vec![0; 16 * 16 * 4];
    fit::fill((1, 1), &[1, 2, 3, 4], (16, 16), &mut out, 2);
    assert!(out.chunks(4).all(|p| p == [1, 2, 3, 4]));

    assert_eq!(fit::parse("1440x1920"), Ok((1440, 1920)));
    for bad in [
        "",
        "x",
        "0x0",
        "15x900",
        "1441x1920",
        "1920x1920",
        "-4x99",
        "99999999999999999999x20",
        "100",
    ] {
        assert!(fit::parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn the_size_changes_while_it_runs_and_old_places_are_given_back() {
    use osmund_camera::serve::{Next, Serve};
    let (p, d) = (file("size"), file("size-saved"));
    let (send, commands) = std::sync::mpsc::channel();
    let mut out = Vec::new();
    let mut s = Serve::new(&mut out, d.clone(), d, None, || Ok(()));
    s.frame = Some(FrameFile::open(&p).unwrap());
    s.fit = Some((100, 100));
    let raw = scene(Bayer::Rggb, 160, 96);
    let mut r = Reader::open(&p).unwrap();
    let mut run = |s: &mut Serve<Vec<u8>>, size: Option<&str>| {
        if let Some(size) = size {
            send.send(format!(r#"{{"do":"size","size":"{size}"}}"#))
                .unwrap();
        }
        let eye = Few {
            raw: raw.clone(),
            left: 9,
            send: send.clone(),
            look: Look::default(),
            mirror: false,
        };
        let end = s.run(&eye, &commands);
        assert_eq!(end, Ok(Next::Quit));
        match r.read(64, || {}).unwrap() {
            Seen::Picture(h) => (h.width, h.height, h.stride),
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(run(&mut s, None), (100, 100, 400));
    assert_eq!(run(&mut s, Some("1440x1920")), (1440, 1920, 5760));
    let used = |p: &Path| std::fs::metadata(p).unwrap().blocks() * 512;
    let four = 4 * (1440 * 1920 * 4 + 4096);
    assert!(used(&p) <= four + 4096, "{} bytes are kept", used(&p));
    assert_eq!(run(&mut s, Some("720x960")), (720, 960, 2880));
    // A size that can't be: it says so and goes on as it was
    assert_eq!(run(&mut s, Some("9000x9000")), (720, 960, 2880));
    drop(s);
    assert!(String::from_utf8(out)
        .unwrap()
        .contains("can't be 9000x9000"));
    assert!(used(&p) <= 4096);
    std::fs::remove_file(p).unwrap();
}

#[test]
fn only_the_slowest_kind_of_core_is_left_out() {
    use osmund_camera::cores;
    let d = file("cpus");
    let fast = |file: &str, speeds: &[u32]| {
        let _ = std::fs::remove_dir_all(&d);
        for (n, s) in speeds.iter().enumerate() {
            let f = d.join(format!("cpu{n}")).join(file);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, format!("{s}\n")).unwrap();
        }
        // Things that are there too and aren't cores
        std::fs::create_dir_all(d.join("cpufreq")).unwrap();
        std::fs::create_dir_all(d.join("cpuidle")).unwrap();
        cores::fast(&d)
    };
    // The phone: four small, two middle, two large
    let phone = [250, 250, 250, 250, 620, 620, 1024, 1024];
    assert_eq!(fast("cpu_capacity", &phone), [4, 5, 6, 7]);
    let clock = [
        1_803_000, 1_803_000, 1_803_000, 1_803_000, 2_253_000, 2_253_000, 2_802_000, 2_802_000,
    ];
    assert_eq!(fast("cpufreq/cpuinfo_max_freq", &clock), [4, 5, 6, 7]);
    // All alike, or nearly
    assert!(fast("cpu_capacity", &[1024; 4]).is_empty());
    assert!(fast("cpufreq/cpuinfo_max_freq", &[5_000, 5_100, 5_300]).is_empty());
    assert!(fast("cpu_capacity", &[]).is_empty());
    std::fs::remove_dir_all(&d).unwrap();

    // Each thing is done once, with more threads than things and with one
    for threads in [1, 4, 9] {
        let sum = std::sync::atomic::AtomicU32::new(0);
        cores::share(1..=7u32, threads, |n| {
            sum.fetch_add(n, Ordering::Relaxed);
        });
        assert_eq!(sum.into_inner(), 28);
    }
    // It never takes cores it wasn't given
    std::thread::spawn(|| {
        let all = osmund_camera::sys::cores().unwrap();
        osmund_camera::sys::stay_on(&all[..1]).unwrap();
        assert_eq!(cores::stay_on_fast(), all[..1]);
        assert_eq!(osmund_camera::sys::cores().unwrap(), all[..1]);
        assert_eq!(cores::threads(4), 1);
    })
    .join()
    .unwrap();
}
