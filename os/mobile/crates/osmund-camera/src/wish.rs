//! What the user has chosen, and how the app says so. Everything here can be given at the start and changed while
//! the camera runs.

use serde_json::Value;
use std::path::PathBuf;

/// How near digital zoom goes: beyond it there is nothing left to see
pub const NEAREST: f32 = 4.3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flash {
    Off,
    On,
    Auto,
    Torch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Photo,
    Portrait,
    Night,
    Video,
    Panorama,
    Pro,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Metering {
    Matrix,
    Centre,
    Spot,
}

/// Something to do, as opposed to a setting.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    Photo(Option<PathBuf>),
    Record,
    Pause,
    Resume,
    Stop,
    PanoStart,
    PanoStop,
    Lens(String),
    Quit,
}

#[derive(Clone, Debug)]
pub struct Wish {
    pub ev: f32,
    /// Shadow lift/crush (-1.0 ..= 1.0)
    pub shadow: f32,
    /// Warmth tint (-1.0 ..= 1.0)
    pub warmth: f32,
    /// Manual white-balance temperature in Kelvin (2500..=10000), None = Auto
    pub wb: Option<f32>,
    /// Manual ISO (100..=3200), None = Auto
    pub iso: Option<u32>,
    /// Manual shutter time in seconds (0.00025..=0.5), None = Auto
    pub shutter: Option<f32>,
    /// Manual focus preference (0.0 near ..= 1.0 infinity), None = Auto
    pub focus: Option<f32>,
    pub metering: Metering,
    /// Portrait aperture f-stop (1.4 ..= 16.0)
    pub aperture: f32,
    /// HDR+ multi-frame & tone mapping in Photo mode
    pub hdr: bool,
    /// Save uncompressed 16-bit Adobe DNG alongside JPEG
    pub raw_dng: bool,
    /// Save short Motion/Live Photo clip alongside JPEG
    pub motion: bool,
    /// Electronic Image Stabilisation in Video mode
    pub eis: bool,
    /// Live QR/document scanning
    pub scan: bool,
    /// Live horizon level telemetry
    pub level: bool,
    /// Times the lens's own picture
    pub zoom: f32,
    /// A photo's shape, across to down, held upright
    pub shape: (usize, usize),
    /// A spot to meter, on the sensor's whole picture, and one just touched, on the picture as it is shown
    pub spot: Option<(f32, f32)>,
    pub touched: Option<(f32, f32)>,
    /// Light and colour stay as they are
    pub locked: bool,
    pub flash: Flash,
    pub torch: bool,
    pub mode: Mode,
    /// A video's size, held upright, and pictures a second
    pub film: (usize, usize),
    pub fps: u32,
    /// Asked at a moment when it couldn't be done
    pub later: Vec<Ask>,
}

impl Default for Wish {
    fn default() -> Self {
        Self {
            ev: 0.0,
            shadow: 0.0,
            warmth: 0.0,
            wb: None,
            iso: None,
            shutter: None,
            focus: None,
            metering: Metering::Matrix,
            aperture: 2.0,
            hdr: true,
            raw_dng: false,
            motion: false,
            eis: true,
            scan: true,
            level: true,
            zoom: 1.0,
            shape: (3, 4),
            spot: None,
            touched: None,
            locked: false,
            flash: Flash::Off,
            torch: false,
            mode: Mode::Photo,
            film: (1080, 1920),
            fps: 30,
            later: Vec::new(),
        }
    }
}

impl Wish {
    /// Pictures a second the sensor gives now. Photos always have thirty.
    pub fn rate(&self) -> f64 {
        if self.mode == Mode::Video {
            f64::from(self.fps)
        } else {
            30.0
        }
    }

    pub fn wants_flash(&self, dark: Option<bool>) -> bool {
        self.flash == Flash::On || self.flash == Flash::Auto && dark == Some(true)
    }

    pub fn wants_torch(&self) -> bool {
        self.flash == Flash::Torch || (self.torch && self.mode == Mode::Video)
    }

    /// Several settings at once: {"ratio":"16:9","flash":"auto"}. What it doesn't know is left out, so an older
    /// program can read a newer app's settings.
    pub fn all(&mut self, v: &Value) {
        for (key, value) in v.as_object().into_iter().flatten() {
            let _ = self.set(key, value);
        }
    }

    fn set(&mut self, key: &str, v: &Value) -> Result<(), String> {
        let number = || {
            v.as_f64()
                .map(|n| n as f32)
                .filter(|n| n.is_finite())
                .ok_or_else(|| format!("{key} needs a number"))
        };
        let word = || v.as_str().unwrap_or_default();
        let on = || {
            v.as_bool()
                .ok_or_else(|| format!("{key} is either on or off"))
        };
        match key {
            "ev" => self.ev = number()?.clamp(-3.0, 3.0),
            "shadow" => self.shadow = number()?.clamp(-1.0, 1.0),
            "warmth" => self.warmth = number()?.clamp(-1.0, 1.0),
            "aperture" => self.aperture = number()?.clamp(1.4, 16.0),
            "zoom" => self.zoom = number()?.clamp(1.0, NEAREST),
            "wb" => {
                if v.is_null() || word() == "auto" {
                    self.wb = None;
                } else if let Some(n) = v.as_f64().filter(|n| n.is_finite()) {
                    self.wb = Some((n as f32).clamp(2500.0, 10000.0));
                } else {
                    self.wb = Some(match word() {
                        "tungsten" => 3200.0,
                        "fluorescent" => 4000.0,
                        "daylight" => 5500.0,
                        "cloudy" => 6500.0,
                        "shade" => 7500.0,
                        other => {
                            let trimmed = other.trim_end_matches(['k', 'K']);
                            trimmed
                                .parse::<f32>()
                                .map(|n| n.clamp(2500.0, 10000.0))
                                .map_err(|_| format!("white balance can't be {other}"))?
                        }
                    });
                }
            }
            "iso" => {
                if v.is_null() || word() == "auto" {
                    self.iso = None;
                } else if let Some(n) = v.as_f64().filter(|n| n.is_finite()) {
                    self.iso = Some((n.round() as u32).clamp(100, 3200));
                } else if let Ok(n) = word().parse::<u32>() {
                    self.iso = Some(n.clamp(100, 3200));
                } else {
                    return Err("iso needs a number or auto".to_owned());
                }
            }
            "shutter" => {
                if v.is_null() || word() == "auto" {
                    self.shutter = None;
                } else if let Some(n) = v.as_f64().filter(|n| n.is_finite()) {
                    self.shutter = Some((n as f32).clamp(0.00025, 0.5));
                } else {
                    let s = word();
                    let secs = if let Some((a, b)) = s.split_once('/') {
                        let num: f32 = a.parse().map_err(|_| format!("shutter can't be {s}"))?;
                        let den: f32 = b.parse().map_err(|_| format!("shutter can't be {s}"))?;
                        if den <= 0.0 {
                            return Err(format!("shutter can't be {s}"));
                        }
                        num / den
                    } else {
                        s.parse::<f32>()
                            .map_err(|_| format!("shutter can't be {s}"))?
                    };
                    self.shutter = Some(secs.clamp(0.00025, 0.5));
                }
            }
            "focus" => {
                if v.is_null() || word() == "auto" {
                    self.focus = None;
                } else if let Some(n) = v.as_f64().filter(|n| n.is_finite()) {
                    self.focus = Some((n as f32).clamp(0.0, 1.0));
                } else {
                    self.focus = Some(match word() {
                        "near" => 0.15,
                        "mid" => 0.5,
                        "far" => 0.95,
                        other => other
                            .parse::<f32>()
                            .map(|n| n.clamp(0.0, 1.0))
                            .map_err(|_| format!("focus can't be {other}"))?,
                    });
                }
            }
            "metering" => {
                self.metering = match word() {
                    "matrix" => Metering::Matrix,
                    "centre" | "center" => Metering::Centre,
                    "spot" => Metering::Spot,
                    other => return Err(format!("metering can't be {other}")),
                }
            }
            "ratio" => {
                self.shape = match word() {
                    "4:3" => (3, 4),
                    "16:9" => (9, 16),
                    "1:1" => (1, 1),
                    other => return Err(format!("a photo can't be {other}")),
                }
            }
            "flash" => {
                self.flash = match word() {
                    "off" => Flash::Off,
                    "on" => Flash::On,
                    "auto" => Flash::Auto,
                    "torch" => Flash::Torch,
                    other => return Err(format!("the flash can't be {other}")),
                }
            }
            "mode" => {
                self.mode = match word() {
                    "photo" => Mode::Photo,
                    "portrait" => Mode::Portrait,
                    "night" => Mode::Night,
                    "video" => Mode::Video,
                    "panorama" | "pano" => Mode::Panorama,
                    "pro" => Mode::Pro,
                    other => return Err(format!("there is no mode {other}")),
                }
            }
            "film" => {
                (self.film, self.fps) = match word() {
                    "1080p60" => ((1080, 1920), 60),
                    "1080p30" => ((1080, 1920), 30),
                    "1080p24" => ((1080, 1920), 24),
                    "720p60" => ((720, 1280), 60),
                    "720p30" => ((720, 1280), 30),
                    "720p24" => ((720, 1280), 24),
                    other => return Err(format!("a video can't be {other}")),
                }
            }
            "hdr" => self.hdr = on()?,
            "raw" | "dng" => self.raw_dng = on()?,
            "motion" => self.motion = on()?,
            "eis" => self.eis = on()?,
            "scan" => self.scan = on()?,
            "level" => self.level = on()?,
            "torch" => self.torch = on()?,
            "lock" => self.locked = on()?,
            _ => return Err("I don't know that command".to_owned()),
        }
        Ok(())
    }

    /// One command. What is to be done comes back; a setting is set here.
    pub fn hear(&mut self, v: &Value) -> Result<Option<Ask>, String> {
        Ok(Some(match v["do"].as_str().unwrap_or_default() {
            "photo" => Ask::Photo(v["path"].as_str().map(PathBuf::from)),
            "record" => Ask::Record,
            "pause" => Ask::Pause,
            "resume" => Ask::Resume,
            "stop" => Ask::Stop,
            "pano_start" => Ask::PanoStart,
            "pano_stop" => Ask::PanoStop,
            "quit" => Ask::Quit,
            "lens" => Ask::Lens(v["lens"].as_str().unwrap_or_default().to_owned()),
            "meter" => {
                let at = |k: &str| v[k].as_f64().filter(|n| (0.0..=1.0).contains(n));
                match (at("x"), at("y")) {
                    (Some(x), Some(y)) => self.touched = Some((x as f32, y as f32)),
                    _ => (self.spot, self.touched) = (None, None),
                }
                // Another spot is another light
                self.locked = false;
                return Ok(None);
            }
            key => {
                self.set(key, &v["value"])?;
                return Ok(None);
            }
        }))
    }
}
