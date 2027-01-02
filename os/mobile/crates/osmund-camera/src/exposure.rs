//! How long the sensor looks, and how much it amplifies.

use crate::develop::Meter;

/// A shutter time in lines and an amplification.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Exposure {
    pub lines: f32,
    pub gain: f32,
}

impl Exposure {
    pub fn total(self) -> f32 {
        self.lines * self.gain
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub max_lines: f32,
    pub max_gain: f32,
    /// Lines in one flicker of a lamp on the mains (1/100 s at 50 Hz). 0: don't mind it
    pub flicker: f32,
}

/// The green level a frame should average. Low, so windows and lamps keep their detail; the
/// picture is brightened afterwards.
const AIM: f32 = 0.16;
/// Nearer than this, in stops, and it is left alone, or the picture would flicker
const NEAR: f32 = 0.12;

pub fn aim(ev: f32) -> f32 {
    AIM * 2f32.powf(ev.clamp(-3.0, 3.0))
}

/// Time and amplification for so much light. Time first, amplification only when time runs out: less noise.
/// Whole flickers of a lamp where it can, or stripes move through the picture.
pub fn split(total: f32, limits: Limits) -> Exposure {
    let longest = total.min(limits.max_lines).max(1.0);
    let mut lines = longest;
    if limits.flicker > 0.0 && longest >= limits.flicker {
        lines = (longest / limits.flicker).floor() * limits.flicker;
        // Not when the amplifier can't make up for it
        if total / lines > limits.max_gain {
            lines = longest;
        }
    }
    Exposure {
        lines,
        gain: (total / lines).clamp(1.0, limits.max_gain),
    }
}

/// The next exposure from what the last frame looked like. `ev` is the user's own brighter or darker.
pub fn next(now: Exposure, m: &Meter, ev: f32, limits: Limits) -> Exposure {
    let mut change = (aim(ev) / m.mean.max(0.002)).clamp(0.125, 8.0);
    if m.clipped > 0.05 {
        // How much too bright can't be seen any more: a good step down, and look again
        change = change.min(if m.clipped > 0.4 { 0.35 } else { 0.8 });
    }
    if change.log2().abs() < NEAR {
        return now;
    }
    split((now.total() * change).max(1.0), limits)
}

/// Keeps a moving picture well lit: quick when the light really changes, still when it doesn't.
///
/// A new setting shows some frames later, and how many depends on the sensor and on who is waiting for it. Nobody
/// has to know: the picture itself tells when it has arrived.
#[derive(Clone, Debug, Default)]
pub struct Auto {
    waiting: Option<Waiting>,
    /// Frames in a row that were not as they should be
    off: u32,
    steady: u32,
}

#[derive(Clone, Copy, Debug)]
struct Waiting {
    before: f32,
    expect: f32,
    left: u8,
}

/// The longest a new setting is waited for, in frames
const PATIENCE: u8 = 7;

/// What one frame meant.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    /// As it should be, or not for long enough
    Stay,
    /// A new setting isn't in the picture yet
    Wait,
    /// It is now: the picture is this many times as bright as before, and that's not the room's doing
    Arrived(f32),
    Set(Exposure),
}

impl Auto {
    pub fn step(&mut self, now: Exposure, m: &Meter, ev: f32, limits: Limits) -> Step {
        let mean = m.mean.max(0.002);
        if let Some(w) = &mut self.waiting {
            let way = (w.expect / w.before).log2();
            let gone = (mean / w.before).log2();
            w.left -= 1;
            // Most of the way. Time and amplification may arrive one after the other
            if gone / way < 0.7 && w.left > 0 {
                return Step::Wait;
            }
            let by = mean / w.before;
            self.waiting = None;
            self.off = 1;
            return Step::Arrived(by);
        }
        let new = next(now, m, ev, limits);
        if new == now {
            (self.off, self.steady) = (0, self.steady.saturating_add(1));
            return Step::Stay;
        }
        // Somebody walking past isn't the light changing; a lamp switched on is
        self.off += 1;
        let far = (aim(ev) / mean).log2().abs();
        if self.steady > 10 && far < 0.35 && self.off < 12 || self.off < 2 && far < 1.0 {
            return Step::Stay;
        }
        self.steady = 0;
        self.waiting = Some(Waiting {
            before: mean,
            expect: (mean * new.total() / now.total()).min(0.9),
            left: PATIENCE,
        });
        Step::Set(new)
    }

    /// It has looked and found nothing to change.
    pub fn settled(&self) -> bool {
        self.waiting.is_none() && self.steady > 0
    }

    /// The light is about to change, by our own lamp for one.
    pub fn look_again(&mut self) {
        *self = Self::default();
    }
}

/// Seconds of light and amplification for a photo of a scene that needs `total` (seconds times amplification), by
/// someone who holds the phone in their hand.
pub fn by_hand(total: f32) -> (f32, f32) {
    let quick = 1.0 / 30.0;
    let time = if total <= quick * 4.0 {
        total.min(quick)
    } else {
        // Noise is worse than a little blur, up to a point
        (total / 4.0).min(1.0 / 12.0)
    };
    (time, (total / time).max(1.0))
}

/// How a sensor maps analogue gain codes to linear amplification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GainCurve {
    /// Sony SMIA++/CCS: amplification = 512 / (512 - code) (codes 0..480 -> 1x..16x).
    Sony512,
    /// Samsung ISOCELL (e.g. S5KGN1): amplification = code / 32 (codes 32..512 -> 1x..16x).
    Linear32,
}

impl GainCurve {
    pub fn code(self, gain: f32) -> i32 {
        match self {
            Self::Sony512 => sony_code(gain),
            Self::Linear32 => (gain.max(1.0) * 32.0).round() as i32,
        }
    }

    pub fn gain(self, code: i32) -> f32 {
        match self {
            Self::Sony512 => sony_gain(code),
            Self::Linear32 => (code.max(32) as f32) / 32.0,
        }
    }
}

/// Sony's gain numbers: amplification = 512 / (512 - code).
pub fn sony_code(gain: f32) -> i32 {
    (512.0 - 512.0 / gain.max(1.0)).round() as i32
}

pub fn sony_gain(code: i32) -> f32 {
    512.0 / (512 - code.clamp(0, 511)) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gain_curves_round_trip() {
        assert_eq!(GainCurve::Sony512.code(1.0), 0);
        assert_eq!(GainCurve::Sony512.code(2.0), 256);
        assert_eq!(GainCurve::Sony512.code(16.0), 480);
        assert!((GainCurve::Sony512.gain(480) - 16.0).abs() < 1e-5);

        assert_eq!(GainCurve::Linear32.code(1.0), 32);
        assert_eq!(GainCurve::Linear32.code(2.0), 64);
        assert_eq!(GainCurve::Linear32.code(16.0), 512);
        assert!((GainCurve::Linear32.gain(512) - 16.0).abs() < 1e-5);
        assert!((GainCurve::Linear32.gain(0) - 1.0).abs() < 1e-5);
    }
}
