//! `org.freedesktop.impl.portal.Screenshot` (v2) backed by `grim` (`zwlr_screencopy_manager_v1`) and `slurp`.

use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use tokio::process::Command;
use zbus::interface;
use zbus::zvariant::{ObjectPath, OwnedValue, Value};

/// Portal response codes per xdg-desktop-portal spec.
pub const RESPONSE_SUCCESS: u32 = 0;
pub const RESPONSE_CANCELLED: u32 = 1;
pub const RESPONSE_OTHER: u32 = 2;

/// Parse a binary P6 PPM image containing a 1x1 pixel into normalised `(r, g, b)` floats in `[0.0, 1.0]`.
pub fn parse_ppm_pixel(ppm: &[u8]) -> Option<(f64, f64, f64)> {
    if !ppm.starts_with(b"P6") || ppm.len() < 3 {
        return None;
    }
    let len = ppm.len();
    let r = ppm[len - 3] as f64 / 255.0;
    let g = ppm[len - 2] as f64 / 255.0;
    let b = ppm[len - 1] as f64 / 255.0;
    Some((r, g, b))
}

fn screenshot_dir() -> PathBuf {
    if let Ok(rt) = std::env::var("XDG_RUNTIME_DIR")
        && !rt.is_empty()
    {
        return PathBuf::from(rt).join("osmund-portal");
    }
    std::env::temp_dir().join(format!("osmund-portal-{}", std::process::id()))
}

fn next_screenshot_path() -> Result<PathBuf, std::io::Error> {
    let dir = screenshot_dir();
    std::fs::create_dir_all(&dir)?;
    let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    Ok(dir.join(format!("screenshot-{}-{ts}.png", std::process::id())))
}

pub struct ScreenshotPortal;

#[interface(name = "org.freedesktop.impl.portal.Screenshot")]
impl ScreenshotPortal {
    #[zbus(property)]
    fn version(&self) -> u32 {
        2
    }

    async fn screenshot(
        &self,
        _handle: ObjectPath<'_>,
        _app_id: &str,
        _parent_window: &str,
        options: HashMap<String, Value<'_>>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        let interactive = options
            .get("interactive")
            .and_then(|v| bool::try_from(v).ok())
            .unwrap_or(false);

        let geom = if interactive {
            match Command::new("slurp").output().await {
                Ok(out) if out.status.success() => {
                    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    if s.is_empty() {
                        return (RESPONSE_CANCELLED, HashMap::new());
                    }
                    Some(s)
                }
                _ => return (RESPONSE_CANCELLED, HashMap::new()),
            }
        } else {
            None
        };

        let Ok(path) = next_screenshot_path() else {
            return (RESPONSE_OTHER, HashMap::new());
        };

        let mut cmd = Command::new("grim");
        if let Some(g) = geom {
            cmd.arg("-g").arg(g);
        }
        cmd.arg(&path);

        match cmd.status().await {
            Ok(st) if st.success() => {
                let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
                let mut res = HashMap::new();
                let uri = format!("file://{}", path.display());
                if let Ok(val) = OwnedValue::try_from(Value::from(uri)) {
                    res.insert("uri".to_string(), val);
                }
                (RESPONSE_SUCCESS, res)
            }
            _ => (RESPONSE_OTHER, HashMap::new()),
        }
    }

    async fn pick_color(
        &self,
        _handle: ObjectPath<'_>,
        _app_id: &str,
        _parent_window: &str,
        _options: HashMap<String, Value<'_>>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        let pos = match Command::new("slurp").arg("-p").output().await {
            Ok(out) if out.status.success() => {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if s.is_empty() {
                    return (RESPONSE_CANCELLED, HashMap::new());
                }
                s
            }
            _ => return (RESPONSE_CANCELLED, HashMap::new()),
        };

        let ppm = match Command::new("grim")
            .args(["-g", &pos, "-t", "ppm", "-"])
            .output()
            .await
        {
            Ok(out) if out.status.success() => out.stdout,
            _ => return (RESPONSE_OTHER, HashMap::new()),
        };

        let Some((r, g, b)) = parse_ppm_pixel(&ppm) else {
            return (RESPONSE_OTHER, HashMap::new());
        };

        let mut res = HashMap::new();
        if let Ok(val) = OwnedValue::try_from(Value::from((r, g, b))) {
            res.insert("color".to_string(), val);
        }
        (RESPONSE_SUCCESS, res)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_ppm_pixel() {
        let ppm = b"P6\n1 1\n255\n\xff\x80\x00";
        let (r, g, b) = parse_ppm_pixel(ppm).expect("pixel");
        assert!((r - 1.0).abs() < 1e-6);
        assert!((g - (128.0 / 255.0)).abs() < 1e-6);
        assert!(b.abs() < 1e-6);
        assert_eq!(parse_ppm_pixel(b"P3\n1 1\n255\n"), None);
    }
}
