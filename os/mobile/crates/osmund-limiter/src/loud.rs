//! Louder for the same heat. A small speaker turns nearly all power below its resonance into warmth and next to
//! none into sound, while ears are keenest from 1 to 5 kHz. So:
//!
//! 1. what the speaker can't play is taken out, and the band ears hear best is lifted;
//! 2. three bands are each evened out by themselves, so a drum doesn't push the singer down;
//! 3. a heat governor keeps the power into the coils under a budget, slowly and by the same amount on both sides;
//! 4. the look-ahead limiter keeps every peak under the ceiling.
//!
//! Only the last step holds the sound back, by five milliseconds.

use std::f32::consts::TAU;

use crate::{factor, Limiter};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// Added to everything, in decibels, before the bands are evened out
    pub make_up: f32,
    /// What no peak goes over
    pub ceiling: f32,
    /// Below this many hertz there is nothing to gain from these speakers
    pub low_cut: f32,
    /// Lift around 2.6 kHz, in decibels
    pub presence: f32,
    /// The most power that lasts, as the RMS level in dBFS (a full-scale sine is -3)
    pub budget: f32,
}

impl Settings {
    /// Whatever a host hands over becomes something sensible.
    fn tame(self) -> Self {
        let good = |v: f32, low: f32, high: f32, usual: f32| {
            if v.is_finite() {
                v.clamp(low, high)
            } else {
                usual
            }
        };
        Self {
            make_up: good(self.make_up, 0.0, 18.0, 0.0),
            ceiling: good(self.ceiling, -20.0, 0.0, -3.0),
            low_cut: good(self.low_cut, 60.0, 500.0, 200.0),
            presence: good(self.presence, 0.0, 9.0, 0.0),
            budget: good(self.budget, -40.0, 0.0, -20.0),
        }
    }
}

/// A second-order filter for both sides.
#[derive(Clone, Copy)]
struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    z: [[f32; 2]; 2],
}

impl Biquad {
    fn new(b: [f32; 3], a: [f32; 3]) -> Self {
        Self {
            b: b.map(|v| v / a[0]),
            a: [a[1] / a[0], a[2] / a[0]],
            z: [[0.0; 2]; 2],
        }
    }
    fn angle(rate: f32, hertz: f32, q: f32) -> (f32, f32) {
        let w = TAU * hertz.min(rate * 0.45) / rate;
        (w.cos(), w.sin() / (2.0 * q))
    }
    fn high_pass(rate: f32, hertz: f32, q: f32) -> Self {
        let (c, al) = Self::angle(rate, hertz, q);
        let half = f32::midpoint(1.0, c);
        Self::new([half, -2.0 * half, half], [1.0 + al, -2.0 * c, 1.0 - al])
    }
    fn low_pass(rate: f32, hertz: f32, q: f32) -> Self {
        let (c, al) = Self::angle(rate, hertz, q);
        let half = (1.0 - c) / 2.0;
        Self::new([half, 2.0 * half, half], [1.0 + al, -2.0 * c, 1.0 - al])
    }
    fn all_pass(rate: f32, hertz: f32, q: f32) -> Self {
        let (c, al) = Self::angle(rate, hertz, q);
        Self::new(
            [1.0 - al, -2.0 * c, 1.0 + al],
            [1.0 + al, -2.0 * c, 1.0 - al],
        )
    }
    fn bell(rate: f32, hertz: f32, q: f32, decibels: f32) -> Self {
        let (c, al) = Self::angle(rate, hertz, q);
        let g = factor(decibels / 2.0);
        Self::new(
            [1.0 + al * g, -2.0 * c, 1.0 - al * g],
            [1.0 + al / g, -2.0 * c, 1.0 - al / g],
        )
    }
    /// Takes over another's shape and keeps its own memory, so a change of settings doesn't click.
    fn shape(&mut self, other: &Self) {
        (self.b, self.a) = (other.b, other.a);
    }
    fn run(&mut self, x: [f32; 2]) -> [f32; 2] {
        let mut out = [0.0; 2];
        for side in 0..2 {
            let z = &mut self.z[side];
            let y = self.b[0] * x[side] + z[0];
            // The tiny offset keeps the memory out of the numbers that processors are slow with
            z[0] = self.b[1] * x[side] - self.a[0] * y + z[1] + 1e-20;
            z[1] = self.b[2] * x[side] - self.a[1] * y;
            out[side] = y;
        }
        out
    }
}

const FLAT: f32 = std::f32::consts::FRAC_1_SQRT_2;
/// Where the three bands meet
const SPLIT: [f32; 2] = [700.0, 4000.0];
/// From this RMS level in dBFS on, each band is evened out: two thirds of what is over goes away
const EVEN: [f32; 3] = [-20.0, -16.0, -22.0];
const RATIO: f32 = 2.0 / 3.0;
/// Every so many samples the slow gains are worked out again
const STEP: u32 = 16;

struct Band {
    power: f32,
    gain: f32,
    target: f32,
}

pub struct Loud {
    rate: f32,
    set: Settings,
    cut: [Biquad; 2],
    presence: Biquad,
    /// Low and high of the first split, each twice; then the same for the second
    split: [[Biquad; 2]; 4],
    /// The low band goes through what the second split does to the others' timing
    level_up: Biquad,
    bands: [Band; 3],
    make_up: f32,
    /// The protection firmware takes out what is below 100 Hz itself, so it doesn't heat
    heating: Biquad,
    /// Power into the coils, over a short while and a longer one
    warmth: [f32; 2],
    governor: f32,
    governor_target: f32,
    limiter: Limiter,
    count: u32,
}

impl Loud {
    pub fn new(rate: u32, set: Settings) -> Self {
        let r = rate.clamp(8_000, 192_000) as f32;
        let set = set.tame();
        let twice = |b: Biquad| [b, b];
        Self {
            rate: r,
            set,
            cut: Self::cut(r, set),
            presence: Biquad::bell(r, 2600.0, 0.6, set.presence),
            split: [
                twice(Biquad::low_pass(r, SPLIT[0], FLAT)),
                twice(Biquad::high_pass(r, SPLIT[0], FLAT)),
                twice(Biquad::low_pass(r, SPLIT[1], FLAT)),
                twice(Biquad::high_pass(r, SPLIT[1], FLAT)),
            ],
            level_up: Biquad::all_pass(r, SPLIT[1], FLAT),
            bands: [(); 3].map(|()| Band {
                power: 0.0,
                gain: 1.0,
                target: 1.0,
            }),
            make_up: factor(set.make_up),
            heating: Biquad::high_pass(r, 100.0, FLAT),
            warmth: [0.0; 2],
            governor: 1.0,
            governor_target: 1.0,
            limiter: Limiter::new(rate),
            count: 0,
        }
    }

    /// Fourth order, flat above.
    fn cut(rate: f32, set: Settings) -> [Biquad; 2] {
        [0.541_196_1, 1.306_563].map(|q| Biquad::high_pass(rate, set.low_cut, q))
    }

    pub fn latency(&self) -> usize {
        self.limiter.latency()
    }

    pub fn process(&mut self, sound: &mut [[f32; 2]], set: Settings) {
        let set = set.tame();
        if set != self.set {
            self.set = set;
            for (old, new) in self.cut.iter_mut().zip(Self::cut(self.rate, set)) {
                old.shape(&new);
            }
            self.presence
                .shape(&Biquad::bell(self.rate, 2600.0, 0.6, set.presence));
        }
        for s in sound.iter_mut() {
            *s = self.one(*s);
        }
        self.limiter.process(sound, 0.0, set.ceiling);
    }

    fn one(&mut self, x: [f32; 2]) -> [f32; 2] {
        let mut x = x.map(|v| {
            if v.is_finite() {
                v.clamp(-8.0, 8.0)
            } else {
                0.0
            }
        });
        for f in &mut self.cut {
            x = f.run(x);
        }
        x = self.presence.run(x);
        let through = |f: &mut [Biquad; 2], x| {
            let half = f[0].run(x);
            f[1].run(half)
        };
        let [low1, high1, low2, high2] = &mut self.split;
        let low = self.level_up.run(through(low1, x));
        let rest = through(high1, x);
        let parts = [low, through(low2, rest), through(high2, rest)];

        // The bands' gains follow their power: within 5 ms up, a tenth of a second down
        let fast = 1.0 / (self.rate * 0.005);
        let slow = 1.0 / (self.rate * 0.1);
        let mut sum = [0.0; 2];
        for (band, part) in self.bands.iter_mut().zip(parts) {
            let p = part.map(|v| v * self.make_up);
            let now = (p[0] * p[0]).max(p[1] * p[1]);
            band.power += (now - band.power) * if now > band.power { fast } else { slow };
            band.gain += (band.target - band.gain) * fast;
            for (s, v) in sum.iter_mut().zip(p) {
                *s += v * band.gain;
            }
        }
        self.governor += (self.governor_target - self.governor) / (self.rate * 0.2);
        let out = sum.map(|v| v * self.governor);

        // What would go into the coils without the governor. What the limiter will cut off doesn't warm anything
        let most = factor(self.set.ceiling) / self.governor;
        let heat = self.heating.run(sum);
        let heat = heat.map(|v| v.clamp(-most, most).powi(2));
        let heat = heat[0].max(heat[1]);
        for (warmth, seconds) in self.warmth.iter_mut().zip([0.7, 5.0]) {
            *warmth += (heat - *warmth) / (self.rate * seconds);
        }
        if self.count == 0 {
            self.count = STEP;
            self.think();
        }
        self.count -= 1;
        out
    }

    /// The slow decisions, with the costly arithmetic.
    fn think(&mut self) {
        let every = STEP as f32 / self.rate;
        self.make_up += (factor(self.set.make_up) - self.make_up) * (every / 0.05).min(1.0);
        for (band, even) in self.bands.iter_mut().zip(EVEN) {
            let level = 10.0 * band.power.max(1e-12).log10();
            // Two thirds of what is over, coming in softly over 6 dB
            let over = level - even;
            let over = if over > 3.0 {
                over
            } else if over > -3.0 {
                (over + 3.0).powi(2) / 12.0
            } else {
                0.0
            };
            band.target = factor(-over * RATIO);
        }
        // A short while may be 2 dB over the budget, a longer one may not. From the power before the governor,
        // so it settles at once and never hunts
        let power = (self.warmth[0] / 1.58).max(self.warmth[1]);
        self.governor_target = (factor(self.set.budget) / power.max(1e-12).sqrt()).clamp(0.05, 1.0);
    }
}
