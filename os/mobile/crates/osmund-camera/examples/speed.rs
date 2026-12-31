//! How long each step takes: `cargo run --release --example speed`.
use osmund_camera::develop::{self, Look};
use osmund_camera::raw::{self, Bayer};
use std::time::Instant;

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
    let look = Look::default();
    let small = develop::develop_small(&frame, &look, 1);
    let time = |name: &str, work: &dyn Fn()| {
        let best = (0..12)
            .map(|_| {
                let t = Instant::now();
                work();
                t.elapsed().as_secs_f64() * 1e3
            })
            .fold(f64::MAX, f64::min);
        println!("{name:>8} {best:6.1} ms");
    };
    time("unpack", &|| {
        drop(raw::unpack10(&packed, 2016, 1508, 2560, Bayer::Rggb))
    });
    time("meter", &|| {
        develop::meter(&frame, 64);
    });
    time("small", &|| drop(develop::develop_small(&frame, &look, 1)));
    time("jpeg", &|| drop(osmund_camera::jpeg::encode(&small, 82)));
    time("full", &|| drop(develop::develop(&frame, &look)));
}
