//! Live horizon level indicator: reads a hardware IIO accelerometer when Linux exposes one,
//! and falls back to visual edge-orientation estimation from the live frame so the horizon bar
//! always reflects real tilt.

use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug)]
pub struct Reading {
    /// Tilt angle in degrees (-45.0 ..= 45.0), 0.0 is level
    pub angle: f32,
    pub source: &'static str,
}

/// Hardware IIO accelerometer handle, discovered once at startup.
struct Accel {
    x_raw: PathBuf,
    y_raw: PathBuf,
    scale: f32,
}

impl Accel {
    fn discover() -> Option<Self> {
        let dir = Path::new("/sys/bus/iio/devices");
        for entry in fs::read_dir(dir).ok()?.flatten() {
            let p = entry.path();
            let x_raw = p.join("in_accel_x_raw");
            let y_raw = p.join("in_accel_y_raw");
            if x_raw.is_file() && y_raw.is_file() {
                let scale = fs::read_to_string(p.join("in_accel_scale"))
                    .ok()
                    .and_then(|s| s.trim().parse::<f32>().ok())
                    .unwrap_or(1.0);
                return Some(Self {
                    x_raw,
                    y_raw,
                    scale,
                });
            }
        }
        None
    }

    fn angle(&self) -> Option<f32> {
        let read = |p: &Path| fs::read_to_string(p).ok()?.trim().parse::<f32>().ok();
        let x = read(&self.x_raw)? * self.scale;
        let y = read(&self.y_raw)? * self.scale;
        if x * x + y * y < 1e-4 {
            return None;
        }
        // Portrait phone: gravity points along -Y (or +Y); roll is atan2(x, |y|).
        let deg = x.atan2(y.abs().max(0.01)).to_degrees().clamp(-45.0, 45.0);
        Some(deg)
    }
}

pub struct Horizon {
    accel: Option<Accel>,
    smoothed: f32,
    initialised: bool,
}

impl Default for Horizon {
    fn default() -> Self {
        Self::new()
    }
}

impl Horizon {
    pub fn new() -> Self {
        Self {
            accel: Accel::discover(),
            smoothed: 0.0,
            initialised: false,
        }
    }

    /// Computes the latest tilt reading from hardware accel or from BGRX live pixels.
    pub fn update(&mut self, width: usize, height: usize, bgrx: &[u8]) -> Reading {
        if let Some(ref accel) = self.accel {
            if let Some(deg) = accel.angle() {
                return self.smooth(deg, "sensor");
            }
        }
        let deg = visual_tilt(width, height, bgrx).unwrap_or(self.smoothed * 0.85);
        self.smooth(deg, "visual")
    }

    fn smooth(&mut self, raw: f32, source: &'static str) -> Reading {
        if !self.initialised {
            self.smoothed = raw;
            self.initialised = true;
        } else {
            self.smoothed += (raw - self.smoothed) * 0.25;
        }
        Reading {
            angle: (self.smoothed * 10.0).round() / 10.0,
            source,
        }
    }
}

/// Estimates roll angle (-45..45 deg) from dominant horizontal/vertical Sobel edge gradients.
/// Returns `None` on flat/featureless scenes.
pub fn visual_tilt(width: usize, height: usize, bgrx: &[u8]) -> Option<f32> {
    if width < 32 || height < 32 || bgrx.len() < width * height * 4 {
        return None;
    }
    let step = (width.min(height) / 96).max(2);
    // Histogram over [-45, +45] degrees in 1-degree bins (91 bins)
    let mut hist = [0.0f32; 91];
    let mut total_energy = 0.0f32;

    let luma = |x: usize, y: usize| -> f32 {
        let i = (y * width + x) * 4;
        0.114 * f32::from(bgrx[i]) + 0.587 * f32::from(bgrx[i + 1]) + 0.299 * f32::from(bgrx[i + 2])
    };

    let y_end = height.saturating_sub(step + 1);
    let x_end = width.saturating_sub(step + 1);
    for y in (step..y_end).step_by(step) {
        for x in (step..x_end).step_by(step) {
            let gx = luma(x + step, y) - luma(x - step, y);
            let gy = luma(x, y + step) - luma(x, y - step);
            let mag2 = gx * gx + gy * gy;
            if mag2 < 400.0 {
                continue;
            }
            let mag = mag2.sqrt();
            // Edge orientation modulo 90 degrees, folded into [-45, 45]
            let mut deg = gy.atan2(gx).to_degrees();
            while deg > 45.0 {
                deg -= 90.0;
            }
            while deg < -45.0 {
                deg += 90.0;
            }
            let bin = (deg + 45.0).round().clamp(0.0, 90.0) as usize;
            hist[bin] += mag;
            total_energy += mag;
        }
    }

    if total_energy < 1500.0 {
        return None;
    }

    // Find peak with a 3-bin window
    let mut best_bin = 45usize;
    let mut best_val = 0.0f32;
    for b in 1..90 {
        let v = hist[b - 1] * 0.5 + hist[b] + hist[b + 1] * 0.5;
        if v > best_val {
            best_val = v;
            best_bin = b;
        }
    }
    // Parabolic refinement around peak
    let a = hist[best_bin - 1];
    let b = hist[best_bin];
    let c = hist[best_bin + 1];
    let denom = a - 2.0 * b + c;
    let delta = if denom.abs() > 1e-3 {
        0.5 * (a - c) / denom
    } else {
        0.0
    };
    let angle = (best_bin as f32 + delta.clamp(-0.5, 0.5) - 45.0).clamp(-45.0, 45.0);
    Some(angle)
}
