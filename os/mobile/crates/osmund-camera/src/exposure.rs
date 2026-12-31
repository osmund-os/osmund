//! How long the sensor looks, and how much it amplifies.

use crate::develop::Meter;

/// A shutter time in lines and an amplification.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Exposure {
    pub lines: f32,
    pub gain: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub max_lines: f32,
    pub max_gain: f32,
}

/// The green level a frame should average. Low, so windows and lamps keep their detail; the
/// picture is brightened afterwards.
const AIM: f32 = 0.16;

/// The next exposure from what the last frame looked like. `ev` is the user's own brighter or darker.
pub fn next(now: Exposure, m: &Meter, ev: f32, limits: Limits) -> Exposure {
    let aim = AIM * 2f32.powf(ev.clamp(-3.0, 3.0));
    let mut change = (aim / m.mean.max(0.002)).clamp(0.25, 4.0);
    if m.clipped > 0.05 {
        change = change.min(0.8);
    }
    // Close enough: leave it, or the picture would flicker
    if (0.92..1.09).contains(&change) {
        return now;
    }
    let total = (now.lines * now.gain * change).max(1.0);
    // Time first, amplification only when time runs out: less noise
    let lines = total.min(limits.max_lines).max(1.0);
    let gain = (total / lines).clamp(1.0, limits.max_gain);
    Exposure { lines, gain }
}

/// Sony's gain numbers: amplification = 512 / (512 - code).
pub fn sony_code(gain: f32) -> i32 {
    (512.0 - 512.0 / gain.max(1.0)).round() as i32
}

pub fn sony_gain(code: i32) -> f32 {
    512.0 / (512 - code.clamp(0, 511)) as f32
}
