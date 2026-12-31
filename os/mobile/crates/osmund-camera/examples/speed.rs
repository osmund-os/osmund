//! How long each step takes, and what the viewfinder costs: `cargo run --release --example speed`.
use osmund_camera::develop::{self, Look};
use osmund_camera::frame::FrameFile;
use osmund_camera::raw::{self, Bayer};
use osmund_camera::{jpeg, live};
use std::time::{Duration, Instant};

/// Processor time this program has used, all threads, in milliseconds. The kernel counts it in hundredths of
/// a second, so it needs many pictures.
fn used() -> f64 {
    let s = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let mut f = s
        .rsplit(')')
        .next()
        .unwrap_or("")
        .split_whitespace()
        .skip(11);
    let mut ticks = || f.next().and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
    (ticks() + ticks()) * 10.0
}

fn main() {
    let scene = |x: usize, y: usize| {
        [
            (x % 97) as f32 / 300.0,
            (y % 61) as f32 / 200.0,
            ((x ^ y) % 31) as f32 / 90.0,
        ]
    };
    let frame = develop::pretend(2016, 1508, Bayer::Rggb, scene);
    let packed = raw::pack10(&frame, 2560);
    let look = Look {
        turns: 3,
        ..Look::default()
    };
    let small = develop::develop_small(&frame, &look, 1);
    let meter = develop::meter(&frame, 64);
    let (w, h) = live::size(&frame, look.turns);
    let mut screen = vec![0; w * h * 4];
    let time = |name: &str, work: &mut dyn FnMut()| {
        let best = (0..12)
            .map(|_| {
                let t = Instant::now();
                work();
                t.elapsed().as_secs_f64() * 1e3
            })
            .fold(f64::MAX, f64::min);
        println!("{name:>12} {best:6.1} ms");
    };
    time("unpack", &mut || {
        drop(raw::unpack10(&packed, 2016, 1508, 2560, Bayer::Rggb))
    });
    time("meter", &mut || {
        std::hint::black_box(develop::meter(&frame, 64));
    });
    time("live", &mut || {
        live::develop(&frame, &look, &meter, &mut screen)
    });
    time("careful live", &mut || {
        drop(develop::develop_small(&frame, &look, 1))
    });
    time("jpeg", &mut || drop(jpeg::encode(&small, 82)));
    time("full", &mut || drop(develop::develop(&frame, &look)));

    // The whole way of a live picture, at its real pace: raw bytes in, a finished picture in the file
    let folder = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, Into::into);
    let path = folder.join(format!("osmund-camera-speed-{}", std::process::id()));
    let mut file = FrameFile::open(&path).expect("a file in memory");
    for (name, pace) in [("at 30 a second", 33_333), ("flat out", 0)] {
        let (count, since, before) = (300, Instant::now(), used());
        let mut busy = Duration::ZERO;
        let mut old = Vec::new();
        for n in 1..=count {
            let t = Instant::now();
            let raw = raw::unpack10_into(old, &packed, 2016, 1508, 2560, Bayer::Rggb)
                .expect("the frame above");
            let m = develop::meter(&raw, 64);
            file.write(w, h, |out| live::develop(&raw, &look, &m, out))
                .expect("room in memory");
            old = raw.data;
            busy += t.elapsed();
            let due = Duration::from_micros(pace * n);
            std::thread::sleep(due.saturating_sub(since.elapsed()));
        }
        let each = |ms: f64| ms / count as f64;
        println!(
            "viewfinder {w}x{h} {name}: {:.1} a second, {:.1} ms of processor and {:.1} ms from start to end for each",
            count as f64 / since.elapsed().as_secs_f64(),
            each(used() - before),
            each(busy.as_secs_f64() * 1e3)
        );
    }
    drop(file);
    let _ = std::fs::remove_file(path);
}
