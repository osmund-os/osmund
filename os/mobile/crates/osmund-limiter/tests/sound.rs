//! What comes out: never over the ceiling, louder where it was quiet, and soon enough.

use std::f32::consts::TAU;
use std::time::Instant;

use osmund_limiter::Limiter;

const RATE: u32 = 48_000;
const CEILING: f32 = -0.5;

fn top() -> f32 {
    10.0_f32.powf(CEILING / 20.0)
}

fn decibels(v: f32) -> f32 {
    20.0 * v.log10()
}

fn rms(s: &[[f32; 2]]) -> f32 {
    let sum: f64 = s.iter().flatten().map(|v| f64::from(*v).powi(2)).sum();
    (sum / (2 * s.len()) as f64).sqrt() as f32
}

fn peak(s: &[[f32; 2]]) -> f32 {
    s.iter().flatten().fold(0.0, |m, v| m.max(v.abs()))
}

fn run(sound: &[[f32; 2]], make_up: f32, block: usize) -> Vec<[f32; 2]> {
    let mut l = Limiter::new(RATE);
    // Let the setting come in first
    l.process(&mut vec![[0.0; 2]; RATE as usize / 10], make_up, CEILING);
    let mut out = sound.to_vec();
    for b in out.chunks_mut(block) {
        l.process(b, make_up, CEILING);
    }
    out
}

struct Noise(u32);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32 * 2.0 - 1.0
    }
}

/// Something like music: tones under a beat, noise, and drum hits up to full scale.
fn music(seconds: usize) -> Vec<[f32; 2]> {
    let mut noise = Noise(7);
    (0..seconds * RATE as usize)
        .map(|i| {
            let t = i as f32 / RATE as f32;
            let beat = (-(t % 0.5) * 12.0).exp();
            let tone = [220.0, 331.0, 442.0, 1250.0, 3300.0]
                .iter()
                .map(|f| (TAU * f * t).sin() * 0.05)
                .sum::<f32>();
            let hit = beat * (TAU * 90.0 * t).sin() * 0.7 + beat.powi(4) * noise.next() * 0.3;
            let side = noise.next() * 0.01;
            [
                (tone + hit + side).clamp(-1.0, 1.0),
                (tone + hit - side).clamp(-1.0, 1.0),
            ]
        })
        .collect()
}

#[test]
fn nothing_goes_over_the_ceiling() {
    let mut noise = Noise(1);
    let loud: Vec<[f32; 2]> = (0..RATE)
        .map(|_| [noise.next(), noise.next() * 2.0])
        .collect();
    let mut clicks = vec![[0.0; 2]; RATE as usize];
    for i in (0..clicks.len()).step_by(997) {
        clicks[i] = [1.0, -1.0];
    }
    let square: Vec<[f32; 2]> = (0..RATE)
        .map(|i| [if i / 50 % 2 == 0 { 1.0 } else { -1.0 }; 2])
        .collect();
    for sound in [music(3), loud, clicks, square] {
        for make_up in [0.0, 6.0, 12.0, 18.0] {
            let out = run(&sound, make_up, 256);
            assert!(peak(&out) <= top(), "{} at {make_up}", peak(&out));
        }
    }
}

#[test]
fn quiet_sound_gets_exactly_louder_and_arrives_late_by_the_latency() {
    let quiet: Vec<[f32; 2]> = music(1).iter().map(|s| s.map(|v| v * 0.3)).collect();
    let out = run(&quiet, 6.0, 256);
    let late = Limiter::new(RATE).latency();
    assert!(late as f32 / RATE as f32 <= 0.005);
    let gain = 10.0_f32.powf(6.0 / 20.0);
    for (i, s) in quiet.iter().enumerate().take(quiet.len() - late) {
        for (got, was) in out[i + late].iter().zip(s) {
            assert!((got - was * gain).abs() < 1e-4, "sample {i}");
        }
    }
}

#[test]
fn music_gets_louder_and_its_peaks_do_not() {
    let music = music(8);
    let out = run(&music, 6.0, 256);
    let gained = decibels(rms(&out)) - decibels(rms(&music));
    // In every twentieth of a second, and then the one in the middle
    let late = Limiter::new(RATE).latency();
    let mut each: Vec<f32> = music
        .chunks(2400)
        .zip(out[late..].chunks(2400))
        .map(|(a, b)| decibels(rms(b)) - decibels(rms(a)))
        .collect();
    each.sort_by(f32::total_cmp);
    let usual = each[each.len() / 2];
    println!(
        "music full of drum hits: {gained:.1} dB louder in all, {usual:.1} dB most of the time, peak {:.2} to {:.2} dBFS",
        decibels(peak(&music)),
        decibels(peak(&out))
    );
    assert!(gained > 1.5 && usual > 4.0 && peak(&out) <= peak(&music));
}

#[test]
fn the_gain_moves_gently() {
    // A steady tone with one loud burst: beside the burst the tone must not jump
    let mut s: Vec<[f32; 2]> = (0..RATE)
        .map(|i| [0.25 * (TAU * 1000.0 * i as f32 / RATE as f32).sin(); 2])
        .collect();
    for v in &mut s[20_000..20_010] {
        *v = [1.0; 2];
    }
    let out = run(&s, 6.0, 256);
    let steepest = |s: &[[f32; 2]]| {
        s.windows(2)
            .map(|w| (w[1][0] - w[0][0]).abs())
            .fold(0.0, f32::max)
    };
    let quiet_part = &out[1000..20_000];
    let before_burst = &out[20_000..20_238];
    assert!(steepest(before_burst) <= steepest(quiet_part) * 1.05);
}

#[test]
fn rubbish_and_the_size_of_blocks_do_not_matter() {
    let mut s = music(1);
    let want = run(&s, 6.0, 1024);
    assert_eq!(run(&s, 6.0, 1), want);
    assert_eq!(run(&s, 6.0, 777), want);
    s[100] = [f32::NAN, f32::INFINITY];
    let out = run(&s, 6.0, 256);
    assert!(out
        .iter()
        .flatten()
        .all(|v| v.is_finite() && v.abs() <= top()));
    let mut l = Limiter::new(RATE);
    l.process(&mut s, f32::NAN, f32::NAN);
    assert!(s.iter().flatten().all(|v| v.is_finite()));
}

#[test]
fn two_minutes_do_not_wear_it_out() {
    let mut l = Limiter::new(8_000);
    let mut noise = Noise(3);
    let mut b = vec![[0.0; 2]; 8_000];
    for _ in 0..120 {
        for s in &mut b {
            *s = [noise.next(), noise.next()];
        }
        l.process(&mut b, 12.0, CEILING);
        assert!(peak(&b) <= top());
    }
    // Silence, then a quiet tone comes through at its full gain again
    l.process(&mut vec![[0.0; 2]; 16_000], 12.0, CEILING);
    let mut tone = vec![[0.1; 2]; 100];
    l.process(&mut tone, 12.0, CEILING);
    assert!((tone[99][0] - 0.1 * 10.0_f32.powf(0.6)).abs() < 1e-3);
}

/// A measurement, not a test: it depends on what else the computer does.
/// `cargo test --release -p osmund-limiter -- --ignored --nocapture`
#[test]
#[ignore = "a measurement"]
fn how_much_of_a_processor_it_takes() {
    let mut s = music(20);
    let mut l = Limiter::new(RATE);
    let start = Instant::now();
    for b in s.chunks_mut(960) {
        l.process(b, 6.0, CEILING);
    }
    let share = start.elapsed().as_secs_f64() / 20.0 * 100.0;
    println!("limiter: {share:.2} % of one core");
}
