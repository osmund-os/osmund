//! A short tune of our own: drums, bass, chords and a melody, about as dense as today's music. For checking the
//! speakers, and for the tests here.

use std::f64::consts::TAU;

pub const RATE: usize = 48_000;
const BEAT: f64 = 0.25;

struct Noise(u32);

impl Noise {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        f64::from(self.0) / f64::from(u32::MAX) * 2.0 - 1.0
    }
}

fn pitch(key: i32) -> f64 {
    440.0 * 2.0_f64.powf(f64::from(key - 69) / 12.0)
}

/// Adds what `voice` says for the time since `beat`, for as long as `length` seconds.
fn add(to: &mut [f64], beat: usize, length: f64, mut voice: impl FnMut(f64) -> f64) {
    let start = (beat as f64 * BEAT * RATE as f64) as usize;
    let n = (length * RATE as f64) as usize;
    for (i, out) in to.iter_mut().skip(start).take(n).enumerate() {
        let t = i as f64 / RATE as f64;
        let edge = (t * 300.0).min(1.0) * ((length - t) * 100.0).min(1.0);
        *out += voice(t) * edge;
    }
}

/// `seconds` of it at this RMS level in dBFS, the same on both sides. Peaks are left as they fall, so a high
/// level needs a limiter behind it.
pub fn tune(seconds: usize, level: f64) -> Vec<[f32; 2]> {
    // Four bars that go round: root of the chord, its keys, and the melody on every other beat
    const BARS: [(i32, [i32; 3], [i32; 4]); 4] = [
        (36, [60, 64, 67], [76, 79, 84, 79]),
        (43, [59, 62, 67], [74, 79, 83, 86]),
        (45, [57, 60, 64], [76, 72, 81, 84]),
        (41, [57, 60, 65], [77, 81, 84, 88]),
    ];
    let mut wave = vec![0.0; seconds * RATE];
    let mut noise = Noise(9);
    for bar in 0..(seconds as f64 / BEAT / 8.0).ceil() as usize {
        let (root, chord, melody) = BARS[bar % 4];
        let at = bar * 8;
        for b in 0..8 {
            let soft = |n: f64, over: f64| {
                (1..=n as i32)
                    .map(f64::from)
                    .map(|k| k.powf(-over))
                    .sum::<f64>()
            };
            let overtones = move |hertz: f64, n: i32, over: f64, t: f64| {
                (1..=n)
                    .map(f64::from)
                    .map(|k| (TAU * hertz * k * t).sin() * k.powf(-over))
                    .sum::<f64>()
                    / soft(f64::from(n), over)
            };
            add(&mut wave, at + b, BEAT, |t| {
                0.75 * overtones(pitch(root), 6, 1.2, t)
            });
            for key in chord {
                add(&mut wave, at + b, BEAT, |t| {
                    0.16 * overtones(pitch(key), 8, 1.0, t)
                });
            }
            if b % 2 == 0 {
                add(&mut wave, at + b, 0.6, |t| {
                    let sway = 1.0 + 0.004 * (TAU * 5.5 * t).sin();
                    0.4 * (-t * 1.5).exp() * overtones(pitch(melody[b / 2]) * sway, 10, 0.9, t)
                });
            }
            add(&mut wave, at + b, 0.05, |t| {
                0.12 * (-t * 90.0).exp() * noise.next()
            });
            if b % 4 == 0 {
                add(&mut wave, at + b, 0.3, |t| {
                    // A drum: a falling tone
                    1.1 * (-t * 14.0).exp()
                        * (TAU * (52.0 * t + 1.6 * (1.0 - (-t * 40.0).exp()))).sin()
                });
            } else if b % 4 == 2 {
                add(&mut wave, at + b, 0.2, |t| {
                    (-t * 22.0).exp() * (0.5 * noise.next() + 0.4 * (TAU * 190.0 * t).sin())
                });
            }
        }
    }
    let power = wave.iter().map(|v| v * v).sum::<f64>() / wave.len().max(1) as f64;
    let gain = 10.0_f64.powf(level / 20.0) / power.sqrt().max(1e-9);
    wave.iter().map(|v| [(v * gain) as f32; 2]).collect()
}
