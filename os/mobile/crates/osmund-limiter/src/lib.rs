//! Makes quiet sound louder and leaves the peaks where they were.
//!
//! The sound is held back for five milliseconds. In that time the limiter sees every peak coming and turns
//! the gain down for it, gently and never too late.

mod loud;
mod plugin;
pub mod tune;

pub use loud::{Loud, Settings};

pub const LOOK_AHEAD: f32 = 0.005;
const RELEASE: f32 = 0.15;

pub(crate) fn factor(decibels: f32) -> f32 {
    10.0_f32.powf(decibels / 20.0)
}

pub struct Limiter {
    /// The sound on its way through, both sides together
    held: Vec<[f32; 2]>,
    /// The lowest gain any sample still in `held` needs is at the front. A ring of (gain, when it leaves),
    /// both rising from front to back.
    needs: Vec<(f32, u64)>,
    front: usize,
    waiting: usize,
    /// The last gains, whose average is used
    gains: Vec<f32>,
    sum: f64,
    gain: f32,
    release: f32,
    make_up: f32,
    make_up_step: f32,
    ceiling: f32,
    at: usize,
    slot: usize,
    now: u64,
}

/// `i` is at most once around too far.
fn wrap(i: usize, room: usize) -> usize {
    if i >= room {
        i - room
    } else {
        i
    }
}

impl Limiter {
    pub fn new(rate: u32) -> Self {
        let rate = (rate.clamp(8_000, 192_000)) as f32;
        let n = (rate * LOOK_AHEAD) as usize;
        Self {
            held: vec![[0.0; 2]; n],
            needs: vec![(1.0, 0); n + 1],
            front: 0,
            waiting: 0,
            gains: vec![1.0; n + 1],
            sum: (n + 1) as f64,
            gain: 1.0,
            release: 1.0 - (-1.0 / (rate * RELEASE)).exp(),
            make_up: 1.0,
            make_up_step: 1.0 / (rate * 0.05),
            ceiling: factor(-0.5),
            at: 0,
            slot: 0,
            now: 0,
        }
    }

    /// How many samples the sound is held back.
    pub fn latency(&self) -> usize {
        self.held.len()
    }

    /// `make_up` is how much louder quiet sound gets and `ceiling` what no peak goes over, in decibels.
    pub fn process(&mut self, sound: &mut [[f32; 2]], make_up: f32, ceiling: f32) {
        let good = |v: f32, low: f32, high: f32, usual: f32| {
            if v.is_finite() {
                v.clamp(low, high)
            } else {
                usual
            }
        };
        let want = factor(good(make_up, 0.0, 18.0, 0.0));
        self.ceiling = factor(good(ceiling, -20.0, 0.0, -0.5));
        for s in sound {
            // A new setting comes in over a twentieth of a second, so it doesn't click
            let step = (want - self.make_up).clamp(-self.make_up_step, self.make_up_step);
            self.make_up += step;
            *s = self.one(*s);
        }
    }

    fn one(&mut self, sound: [f32; 2]) -> [f32; 2] {
        let louder = sound.map(|v| if v.is_finite() { v * self.make_up } else { 0.0 });
        let peak = louder[0].abs().max(louder[1].abs());
        let need = if peak > self.ceiling {
            self.ceiling / peak
        } else {
            1.0
        };
        let lowest = self.lowest(need);
        // Down at once, up slowly: the average below turns the steps down into slopes
        self.gain += (lowest - self.gain) * self.release;
        self.gain = self.gain.min(lowest);
        self.sum += f64::from(self.gain) - f64::from(self.gains[self.slot]);
        self.gains[self.slot] = self.gain;
        self.slot = wrap(self.slot + 1, self.gains.len());
        let gain = (self.sum / self.gains.len() as f64) as f32;
        self.now += 1;

        let out = std::mem::replace(&mut self.held[self.at], louder);
        self.at = wrap(self.at + 1, self.held.len());
        // Every gain in the average was low enough for this sample. The clamp is for rounding only
        out.map(|v| (v * gain).clamp(-self.ceiling, self.ceiling))
    }

    /// The lowest gain that this sample or any before it that is still held needs.
    fn lowest(&mut self, need: f32) -> f32 {
        let room = self.needs.len();
        // Those that need more gain than the new one and leave earlier don't matter any more
        while self.waiting > 0 && self.needs[wrap(self.front + self.waiting - 1, room)].0 >= need {
            self.waiting -= 1;
        }
        self.needs[wrap(self.front + self.waiting, room)] = (need, self.now + room as u64);
        self.waiting += 1;
        while self.needs[self.front].1 <= self.now {
            self.front = wrap(self.front + 1, room);
            self.waiting -= 1;
        }
        self.needs[self.front].0
    }
}
