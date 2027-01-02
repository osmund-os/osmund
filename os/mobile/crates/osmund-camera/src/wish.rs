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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Photo,
    Video,
}

/// Something to do, as opposed to a setting.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    Photo(Option<PathBuf>),
    Record,
    Stop,
    Lens(String),
    Quit,
}

#[derive(Clone, Debug)]
pub struct Wish {
    pub ev: f32,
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
            "zoom" => self.zoom = number()?.clamp(1.0, NEAREST),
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
                    other => return Err(format!("the flash can't be {other}")),
                }
            }
            "mode" => {
                self.mode = match word() {
                    "photo" => Mode::Photo,
                    "video" => Mode::Video,
                    other => return Err(format!("there is no mode {other}")),
                }
            }
            "film" => {
                (self.film, self.fps) = match word() {
                    "1080p30" => ((1080, 1920), 30),
                    "1080p24" => ((1080, 1920), 24),
                    "720p30" => ((720, 1280), 30),
                    "720p24" => ((720, 1280), 24),
                    other => return Err(format!("a video can't be {other}")),
                }
            }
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
            "stop" => Ask::Stop,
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
