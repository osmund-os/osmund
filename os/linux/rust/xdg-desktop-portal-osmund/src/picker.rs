//! Share-picker integration (`/usr/local/bin/obuntu-share-picker`) and selection parsing.

use std::fmt;

/// A screen-share target chosen by the user or restored from a saved token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShareTarget {
    Screen { output: String },
    Window { handle: String },
    Region { output: String, x: i32, y: i32, w: u32, h: u32 },
}

/// Parsed output of `obuntu-share-picker`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickerResult {
    pub allow_restore: bool,
    pub target: ShareTarget,
}

impl ShareTarget {
    /// Portal `source_type` bitmask value (1 = monitor, 2 = window, 4 = virtual).
    pub fn portal_source_type(&self) -> u32 {
        match self {
            Self::Screen { .. } => 1,
            Self::Window { .. } => 2,
            Self::Region { .. } => 1,
        }
    }

    pub fn token_string(&self) -> String {
        match self {
            Self::Screen { output } => format!("screen:{output}"),
            Self::Window { handle } => format!("window:{handle}"),
            Self::Region { output, x, y, w, h } => format!("region:{output}@{x},{y},{w},{h}"),
        }
    }
}

impl fmt::Display for ShareTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.token_string())
    }
}

/// Parse the `[SELECTION]<flags>/<target>` line emitted by `obuntu-share-picker` / `hyprland-share-picker`.
///
/// Examples:
/// - `[SELECTION]r/screen:eDP-1` -> allow_restore=true, Screen("eDP-1")
/// - `[SELECTION]/window:123456` -> allow_restore=false, Window("123456")
/// - `[SELECTION]/region:DP-1@10,20,800,600` -> Region("DP-1", 10, 20, 800, 600)
pub fn parse_picker_output(stdout: &str) -> Option<PickerResult> {
    let line = stdout
        .lines()
        .find_map(|l| l.trim().strip_prefix("[SELECTION]"))?;
    let (flags, body) = line.split_once('/')?;
    let allow_restore = flags.contains('r');
    let target = parse_target_spec(body.trim())?;
    Some(PickerResult { allow_restore, target })
}

pub fn parse_target_spec(spec: &str) -> Option<ShareTarget> {
    if let Some(output) = spec.strip_prefix("screen:") {
        let output = output.trim();
        if output.is_empty() {
            return None;
        }
        return Some(ShareTarget::Screen { output: output.to_string() });
    }
    if let Some(handle) = spec.strip_prefix("window:") {
        let handle = handle.trim();
        if handle.is_empty() {
            return None;
        }
        return Some(ShareTarget::Window { handle: handle.to_string() });
    }
    if let Some(rest) = spec.strip_prefix("region:") {
        let (output, coords) = rest.split_once('@')?;
        let parts: Vec<&str> = coords.split(',').collect();
        if output.trim().is_empty() || parts.len() != 4 {
            return None;
        }
        let x: i32 = parts[0].trim().parse().ok()?;
        let y: i32 = parts[1].trim().parse().ok()?;
        let w: u32 = parts[2].trim().parse().ok()?;
        let h: u32 = parts[3].trim().parse().ok()?;
        if w == 0 || h == 0 {
            return None;
        }
        return Some(ShareTarget::Region {
            output: output.trim().to_string(),
            x,
            y,
            w,
            h,
        });
    }
    None
}

/// Format `hyprctl clients -j` JSON into `XDPH_WINDOW_SHARING_LIST` format expected by `obuntu-share-picker`.
pub fn format_window_sharing_list(clients_json: &str) -> String {
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str(clients_json) else {
        return String::new();
    };
    let mut out = String::new();
    for item in items {
        let Some(addr) = item.get("address").and_then(|v| v.as_str()) else {
            continue;
        };
        let handle = u64::from_str_radix(addr.trim_start_matches("0x"), 16)
            .map(|n| n.to_string())
            .unwrap_or_else(|_| addr.to_string());
        let class = item.get("class").and_then(|v| v.as_str()).unwrap_or("");
        let title = item.get("title").and_then(|v| v.as_str()).unwrap_or("");
        out.push_str(&format!(
            "{handle}[HC>]{class}[HT>]{title}[HE>]"
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_screen_window_and_region_selections() {
        assert_eq!(
            parse_picker_output("[SELECTION]r/screen:eDP-1\n"),
            Some(PickerResult {
                allow_restore: true,
                target: ShareTarget::Screen { output: "eDP-1".into() },
            })
        );
        assert_eq!(
            parse_picker_output("debug line\n[SELECTION]/window:948271\n"),
            Some(PickerResult {
                allow_restore: false,
                target: ShareTarget::Window { handle: "948271".into() },
            })
        );
        assert_eq!(
            parse_picker_output("[SELECTION]/region:DP-2@10,20,1280,720\n"),
            Some(PickerResult {
                allow_restore: false,
                target: ShareTarget::Region {
                    output: "DP-2".into(),
                    x: 10,
                    y: 20,
                    w: 1280,
                    h: 720,
                },
            })
        );
        assert_eq!(parse_picker_output(""), None);
        assert_eq!(parse_picker_output("[SELECTION]/region:DP-2@0,0,0,100"), None);
    }

    #[test]
    fn formats_hyprctl_clients_to_xdph_list() {
        let json = r#"[{"address":"0x10","class":"firefox","title":"Docs"}]"#;
        assert_eq!(
            format_window_sharing_list(json),
            "16[HC>]firefox[HT>]Docs[HE>]"
        );
    }
}
