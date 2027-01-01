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
    line.and_then(|l| l.split_whitespace().next()?.parse::<f64>().ok())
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
    let work = e.work();
    println!(
        "work                 {:.0} million products for a second of sound, {:.0} more for each guess, {:.1} for a piece of a word",
        work.sound / 1e6,
        work.guess / 1e6,
        work.piece / 1e6
    );
    let stop = Stop::default();
    let none = Names::none();

    // The best of three: something else may be running
    let best = |f: &dyn Fn()| {
        let once = |_| {
            let t = Instant::now();
            f();
            ms(t)
        };
        (0..3).map(once).fold(f64::MAX, f64::min)
    };
    let hear = best(&|| {
        e.hear(&sound);
    });
    println!(
        "hearing it whole     {hear:6.0} ms for {long:.1} s of sound, {:.1} thousand million products a second",
        work.sound * long / hear / 1e6
    );
    let frames = e.hear(&sound);
    for lean in [1, crate::LEAN] {
        let t = best(&|| {
            e.put(&frames, &none, lean, &stop);
        });
        println!("words, {lean} guesses     {t:6.0} ms");
    }
    // As it is done live, 320 ms at a time
    let mut s = Saying::default();
    let (mut worst, mut all) = (0.0_f64, 0.0);
    for b in sound.chunks(RATE / 50 * 16) {
        let t = Instant::now();
        s.hear(b);
        let _ = s.so_far(&e, &stop);
        worst = worst.max(ms(t));
        all += ms(t);
    }
    println!("live                 {:.1}% of one core, {worst:.0} ms for the slowest step (320 is the limit to keep up)", all / long / 10.0);
    let t = Instant::now();
    let text = s.words(&e, &none, crate::LEAN, &stop).unwrap_or_default();
    println!(
        "the final words      {:6.0} ms, begun 300 ms after the last word",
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
