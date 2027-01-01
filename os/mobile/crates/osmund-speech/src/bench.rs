//! How fast it is on the computer it runs on, and how much work there is to do.

use std::fs;
use std::io;
use std::time::Instant;

use crate::names::Names;
use crate::wav::{self, RATE};
use crate::{cores, serve, Engine, Saying, Stop};

fn memory(what: &str) -> f64 {
    let text = fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = text.lines().find_map(|l| l.strip_prefix(what));
    line.and_then(|l| l.split_whitespace().nth(1)?.parse::<f64>().ok())
        .unwrap_or(0.0)
        / 1024.0
}

/// Something like speech: what is in it makes no difference to the sums.
#[allow(clippy::cast_precision_loss)]
fn made_up(seconds: usize) -> Vec<f32> {
    let mut seed = 1_u32;
    (0..seconds * RATE)
        .map(|i| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let t = i as f32 / RATE as f32;
            let voice = (t * 140.0 * std::f32::consts::TAU).sin()
                * (t * 4.0 * std::f32::consts::TAU).sin().max(0.0);
            voice * 0.2 + (seed >> 16) as f32 / 65536.0 * 0.01
        })
        .collect()
}

#[allow(clippy::cast_precision_loss)]
pub fn run(file: Option<&str>) -> io::Result<()> {
    let sound = match file {
        Some(f) => wav::read(&fs::read(f)?).map_err(io::Error::other)?,
        None => made_up(10),
    };
    let long = sound.len() as f64 / RATE as f64;
    cores::stay_on_fast();
    let cpus = rustix::thread::sched_getaffinity(None).map_or(0, |c| c.count());
    let began = Instant::now();
    let e = Engine::open(&serve::model())?;
    println!(
        "model read in        {:6.0} ms, {:.0} MB of memory, {cpus} cores allowed",
        ms(began),
        memory("VmRSS:")
    );
    let (ear, mouth) = e.work();
    println!("work                 {:.2} thousand million products for a second of sound, {:.0} million for a piece of a word", ear / 1e9, mouth / 1e6);
    let stop = Stop::default();

    // The best of three: something else may be running
    let best = |f: &dyn Fn()| {
        (0..3)
            .map(|_| {
                let t = Instant::now();
                f();
                ms(t)
            })
            .fold(f64::MAX, f64::min)
    };
    let one = best(&|| Saying::default().hear(&e, &sound));
    println!("hearing, one core    {:6.0} ms for {long:.1} s of sound: {:.1}% of the time it lasts, {:.1} thousand million a second", one, one / long / 10.0, ear * long / one / 1e6);
    let two = best(&|| {
        e.hear_only(&sound);
    });
    println!("hearing, two cores   {two:6.0} ms");
    for lean in [1, crate::LEAN] {
        let n = 30;
        let t = best(&|| {
            e.pieces_only(&sound, lean, n);
        });
        println!(
            "{n} pieces, {lean} at once {t:6.0} ms: {:.1} ms each",
            t / n as f64
        );
    }
    // What the owner waits for: as it is done live, 80 ms at a time
    let mut s = Saying::default();
    let (mut worst, mut all) = (0.0_f64, 0.0);
    for (i, b) in sound.chunks(RATE / 50 * 4).enumerate() {
        let t = Instant::now();
        s.hear(&e, b);
        if i % 5 == 4 {
            let _ = s.so_far(&e, &stop);
        }
        worst = worst.max(ms(t));
        all += ms(t);
    }
    let t = Instant::now();
    let text = s
        .end(&e, &Names::none(), crate::LEAN, &stop)
        .unwrap_or_default();
    println!("live                 {:.1}% of one core, {worst:.0} ms for the slowest step (80 ms is the limit to keep up)", all / long / 10.0);
    println!(
        "after the last word  {:6.0} ms until the final words",
        ms(t)
    );
    if file.is_some() {
        println!("words                {text}");
    }
    println!("most memory          {:6.0} MB", memory("VmHWM:"));
    Ok(())
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}
