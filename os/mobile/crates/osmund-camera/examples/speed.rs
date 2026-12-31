//! How long each step takes, and what the viewfinder costs: `cargo run --release --example speed`.
use osmund_camera::develop::{self, Look};
use osmund_camera::frame::FrameFile;
use osmund_camera::raw::{self, Bayer};
use osmund_camera::{cores, fit, jpeg, live};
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
    println!("on cores {:?}", cores::stay_on_fast());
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
    // The whole way of a live picture, at its real pace: raw bytes in, a finished picture in the file
    let folder = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, Into::into);
    let path = folder.join(format!("osmund-camera-speed-{}", std::process::id()));
    let mut file = FrameFile::open(&path).expect("a file in memory");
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
        live::develop(&frame, &look, &meter, &mut screen, 2)
    });
    let mut full = vec![0; fit::LARGEST.0 * fit::LARGEST.1 * 4];
    time("to full size", &mut || {
        fit::fill((w, h), &screen, fit::LARGEST, &mut full, 1);
    });
    time("file, full", &mut || {
        file.write(fit::LARGEST.0, fit::LARGEST.1, |_| {})
            .expect("room in memory");
    });
    time("careful live", &mut || {
        drop(develop::develop_small(&frame, &look, 1))
    });
    time("jpeg", &mut || drop(jpeg::encode(&small, 82)));
    time("full", &mut || drop(develop::develop(&frame, &look)));

    let mut whole = vec![0; w * h * 4];
    let mut old = Vec::new();
    println!(
        "the viewfinder, from raw bytes to the finished file, for each picture at 30 a second:"
    );
    println!("     size   threads  start to end  slowest  processor");
    for new in [(w, h), (720, 960), fit::LARGEST] {
        for threads in 1..=4 {
            let (count, since, before) = (90u64, Instant::now(), used());
            let mut busy = Vec::new();
            for n in 1..=count {
                let t = Instant::now();
                let raw = raw::unpack10_into(old, &packed, 2016, 1508, 2560, Bayer::Rggb)
                    .expect("the frame above");
                let m = develop::meter(&raw, 64);
                file.write(new.0, new.1, |out| {
                    if new == (w, h) {
                        live::develop(&raw, &look, &m, out, threads);
                    } else {
                        live::develop(&raw, &look, &m, &mut whole, threads);
                        fit::fill((w, h), &whole, new, out, threads);
                    }
                })
                .expect("room in memory");
                old = raw.data;
                busy.push(t.elapsed().as_secs_f64() * 1e3);
                let due = Duration::from_micros(33_333 * n);
                std::thread::sleep(due.saturating_sub(since.elapsed()));
            }
            let each = (used() - before) / count as f64;
            busy.sort_by(f64::total_cmp);
            println!(
                "{:>9}  {threads:>7}  {:>9.1} ms  {:>4.1} ms  {each:>6.1} ms",
                format!("{}x{}", new.0, new.1),
                busy.iter().sum::<f64>() / count as f64,
                busy[busy.len() - 1],
            );
        }
    }
    drop(file);
    let _ = std::fs::remove_file(path);
}
