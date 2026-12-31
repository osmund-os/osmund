#![forbid(unsafe_code)]
//! Linux / Hyprland MorphGlass adapter (`#![forbid(unsafe_code)]`, zero `dyn`).
//!
//! Bridges `osmund_core::morphglass::MorphGlassEngine` to:
//! - Hyprland's AF_UNIX command socket (`$XDG_RUNTIME_DIR/hypr/$HYPRLAND_INSTANCE_SIGNATURE/.socket.sock`),
//!   using single-round-trip `[[BATCH]]` commands for window placement & cluster minimize/restore.
//! - Shared `MorphGlassOverlay.qml` IPC (`qs -p /usr/share/obuntu/quickshell/shell.qml ipc call morphglass setState|clear`).
//! - Persistent `~/.config/osmund/morphglass.json` config.

use std::env;
use std::fs;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use osmund_core::morphglass::{
    FusionOutcome, MetaballBridge, MorphGlassConfig, MorphGlassEngine, MorphGlassWmAdapter,
    MorphWindow, MIN_MORPH_WINDOW_H, MIN_MORPH_WINDOW_W,
};
use osmund_core::ScreenRect;

pub const DEFAULT_SHELL_QML: &str = "/usr/share/obuntu/quickshell/shell.qml";
pub const MINIMIZED_WORKSPACE: &str = "special:minimized";

/// Resolves `~/.config/osmund/morphglass.json` respecting `XDG_CONFIG_HOME` and `HOME`.
pub fn config_path() -> PathBuf {
    if let Ok(xdg) = env::var("XDG_CONFIG_HOME") {
        if !xdg.trim().is_empty() {
            return PathBuf::from(xdg).join("osmund/morphglass.json");
        }
    }
    let home = env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    PathBuf::from(home).join(".config/osmund/morphglass.json")
}

/// Loads `~/.config/osmund/morphglass.json`, falling back to `MorphGlassConfig::default()`.
pub fn load_config(path: &Path) -> MorphGlassConfig {
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| MorphGlassConfig::from_json(&raw).ok())
        .unwrap_or_default()
}

/// Atomically persists `MorphGlassConfig` to `path` (e.g. `~/.config/osmund/morphglass.json`).
pub fn save_config(path: &Path, cfg: MorphGlassConfig) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
    }
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    let body = format!("{}\n", cfg.clamped().to_json());
    fs::write(&tmp, body).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    fs::rename(&tmp, path).map_err(|e| format!("rename {}: {e}", path.display()))
}

/// Resolves the active Hyprland / Bloodlang `osmund-wm` AF_UNIX command socket.
pub fn resolve_hyprland_socket() -> Option<PathBuf> {
    let rt = env::var("XDG_RUNTIME_DIR").ok()?;
    let sig = env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
    if sig.is_empty() || sig.contains('/') || sig.contains("..") {
        return None;
    }
    let cand = PathBuf::from(rt).join("hypr").join(sig).join(".socket.sock");
    cand.exists().then_some(cand)
}

/// Static-dispatch Hyprland / Quickshell adapter implementing `MorphGlassWmAdapter`.
#[derive(Debug, Clone)]
pub struct HyprlandMorphGlassAdapter {
    hypr_socket: Option<PathBuf>,
    shell_qml: PathBuf,
    dry_run: bool,
    recorded_commands: Vec<String>,
    last_overlay_json: Option<String>,
}

impl HyprlandMorphGlassAdapter {
    pub fn from_env() -> Self {
        Self {
            hypr_socket: resolve_hyprland_socket(),
            shell_qml: PathBuf::from(
                env::var("OSMUND_SHELL_QML").unwrap_or_else(|_| DEFAULT_SHELL_QML.to_string()),
            ),
            dry_run: env::var("OBUNTU_TESTING").as_deref() == Ok("1"),
            recorded_commands: Vec::new(),
            last_overlay_json: None,
        }
    }

    pub fn with_socket(hypr_socket: Option<PathBuf>, shell_qml: impl Into<PathBuf>, dry_run: bool) -> Self {
        Self {
            hypr_socket,
            shell_qml: shell_qml.into(),
            dry_run,
            recorded_commands: Vec::new(),
            last_overlay_json: None,
        }
    }

    pub fn recorded_commands(&self) -> &[String] {
        &self.recorded_commands
    }

    pub fn last_overlay_json(&self) -> Option<&str> {
        self.last_overlay_json.as_deref()
    }

    fn send_hypr_raw(&mut self, payload: &str) -> Result<(), String> {
        self.recorded_commands.push(payload.to_string());
        if self.dry_run {
            return Ok(());
        }
        let Some(ref sock) = self.hypr_socket else {
            return Ok(());
        };
        let mut stream =
            UnixStream::connect(sock).map_err(|e| format!("connect {}: {e}", sock.display()))?;
        let _ = stream.set_read_timeout(Some(Duration::from_millis(250)));
        let _ = stream.set_write_timeout(Some(Duration::from_millis(250)));
        stream
            .write_all(payload.as_bytes())
            .map_err(|e| format!("write {}: {e}", sock.display()))?;
        let mut resp = [0u8; 256];
        let _ = stream.read(&mut resp);
        Ok(())
    }

    /// Clears the MorphGlass overlay cleanly (`morphglass clear`).
    pub fn clear_overlay(&mut self) -> Result<(), String> {
        self.last_overlay_json = None;
        self.recorded_commands.push("ipc:morphglass:clear".to_string());
        if self.dry_run {
            return Ok(());
        }
        let bin = if command_exists("qs") {
            "qs"
        } else if command_exists("quickshell") {
            "quickshell"
        } else if command_exists("osmund-shell") {
            "osmund-shell"
        } else {
            return Ok(());
        };
        let _ = Command::new(bin)
            .args(["-p", &self.shell_qml.to_string_lossy(), "ipc", "call", "morphglass", "clear"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        Ok(())
    }
}

fn command_exists(name: &str) -> bool {
    if let Ok(path) = env::var("PATH") {
        for dir in env::split_paths(&path) {
            let p = dir.join(name);
            if p.is_file() {
                return true;
            }
        }
    }
    false
}

impl MorphGlassWmAdapter for HyprlandMorphGlassAdapter {
    type Error = String;

    fn apply_window_rect(&mut self, window_id: u64, rect: ScreenRect) -> Result<(), Self::Error> {
        let addr = format!("address:0x{window_id:x}");
        let batch = format!(
            "[[BATCH]]dispatch movewindowpixel exact {} {},{addr};dispatch resizewindowpixel exact {} {},{addr}",
            rect.x, rect.y, rect.w, rect.h
        );
        self.send_hypr_raw(&batch)
    }

    fn set_window_minimized(
        &mut self,
        window_id: u64,
        minimized: bool,
    ) -> Result<(), Self::Error> {
        let addr = format!("address:0x{window_id:x}");
        let ws = if minimized { MINIMIZED_WORKSPACE } else { "+0" };
        let cmd = format!("dispatch movetoworkspacesilent {ws},{addr}");
        self.send_hypr_raw(&cmd)
    }

    fn publish_overlay_json(&mut self, overlay_json: &str) -> Result<(), Self::Error> {
        self.last_overlay_json = Some(overlay_json.to_string());
        self.recorded_commands
            .push(format!("ipc:morphglass:setState:{overlay_json}"));
        if self.dry_run {
            return Ok(());
        }
        let bin = if command_exists("qs") {
            "qs"
        } else if command_exists("quickshell") {
            "quickshell"
        } else if command_exists("osmund-shell") {
            "osmund-shell"
        } else {
            return Ok(());
        };
        let _ = Command::new(bin)
            .args([
                "-p",
                &self.shell_qml.to_string_lossy(),
                "ipc",
                "call",
                "morphglass",
                "setState",
                overlay_json,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        Ok(())
    }
}

/// Parses a `x,y,w,h` screen rectangle string.
pub fn parse_rect(spec: &str) -> Result<ScreenRect, String> {
    let parts: Vec<&str> = spec.split(',').collect();
    if parts.len() != 4 {
        return Err(format!("expected rect x,y,w,h (got '{spec}')"));
    }
    let x: i32 = parts[0].trim().parse().map_err(|_| format!("invalid x in '{spec}'"))?;
    let y: i32 = parts[1].trim().parse().map_err(|_| format!("invalid y in '{spec}'"))?;
    let w: u32 = parts[2].trim().parse().map_err(|_| format!("invalid w in '{spec}'"))?;
    let h: u32 = parts[3].trim().parse().map_err(|_| format!("invalid h in '{spec}'"))?;
    Ok(ScreenRect { x, y, w, h })
}

/// Parses a Hyprland hex (`0x55a1...`) or decimal window ID.
pub fn parse_window_id(raw: &str) -> Result<u64, String> {
    let s = raw.trim();
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16).map_err(|_| format!("invalid hex window id '{raw}'"))
    } else {
        s.parse::<u64>().map_err(|_| format!("invalid window id '{raw}'"))
    }
}

/// Parses a semicolon-separated window list (`id:x,y,w,h;id2:x,y,w,h`) into `MorphWindow`s.
pub fn parse_windows_spec(raw: &str) -> Result<Vec<MorphWindow>, String> {
    let mut out = Vec::new();
    for entry in raw.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        let (id_part, rect_part) = entry
            .split_once(':')
            .ok_or_else(|| format!("expected id:x,y,w,h (got '{entry}')"))?;
        let id = parse_window_id(id_part)?;
        let rect = parse_rect(rect_part)?;
        out.push(MorphWindow {
            id,
            rect,
            cluster_id: None,
            min_w: MIN_MORPH_WINDOW_W,
            min_h: MIN_MORPH_WINDOW_H,
            minimized: false,
        });
    }
    Ok(out)
}

/// Evaluates `preview_drag` over a snapshot of workspace windows and publishes the live bridge overlay.
pub fn run_preview_drag(
    cfg: MorphGlassConfig,
    windows: &[MorphWindow],
    dragged_id: u64,
    candidate_rect: ScreenRect,
    safe_bounds: ScreenRect,
    adapter: &mut HyprlandMorphGlassAdapter,
) -> Result<(Option<MetaballBridge>, String), String> {
    let mut engine = MorphGlassEngine::new(cfg);
    for w in windows {
        engine.register_window(*w);
    }
    let bridge = engine.preview_drag(dragged_id, candidate_rect, safe_bounds);
    let overlay_json = engine.to_overlay_json();
    adapter.publish_overlay_json(&overlay_json)?;
    Ok((bridge, overlay_json))
}

/// Evaluates `commit_drop` over a snapshot of workspace windows and syncs window rects + overlay to Hyprland.
pub fn run_commit_drop(
    cfg: MorphGlassConfig,
    windows: &[MorphWindow],
    dragged_id: u64,
    dropped_rect: ScreenRect,
    safe_bounds: ScreenRect,
    adapter: &mut HyprlandMorphGlassAdapter,
) -> Result<(Option<FusionOutcome>, String), String> {
    let mut engine = MorphGlassEngine::new(cfg);
    for w in windows {
        engine.register_window(*w);
    }
    let outcome = engine.commit_drop(dragged_id, dropped_rect, safe_bounds);
    engine.sync_to_wm(adapter)?;
    Ok((outcome, engine.to_overlay_json()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;
    use std::thread;

    #[test]
    fn hyprland_adapter_dispatches_batch_rect_and_overlay_over_unix_socket() {
        let dir = env::temp_dir().join(format!("osmund-mg-sock-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let sock_path = dir.join(".socket.sock");
        let _ = fs::remove_file(&sock_path);
        let listener = UnixListener::bind(&sock_path).expect("bind mock hypr socket");

        let handle = thread::spawn(move || {
            let mut received = Vec::new();
            for _ in 0..2 {
                if let Ok((mut stream, _)) = listener.accept() {
                    let mut buf = [0u8; 512];
                    if let Ok(n) = stream.read(&mut buf) {
                        received.push(String::from_utf8_lossy(&buf[..n]).to_string());
                        let _ = stream.write_all(b"ok");
                    }
                }
            }
            received
        });

        let mut adapter = HyprlandMorphGlassAdapter::with_socket(
            Some(sock_path.clone()),
            DEFAULT_SHELL_QML,
            false,
        );
        adapter
            .apply_window_rect(
                0x1a2b,
                ScreenRect {
                    x: 100,
                    y: 40,
                    w: 800,
                    h: 600,
                },
            )
            .expect("apply rect");
        adapter
            .set_window_minimized(0x1a2b, true)
            .expect("minimize");

        let cmds = handle.join().expect("listener join");
        assert_eq!(cmds.len(), 2);
        assert!(cmds[0].contains("movewindowpixel exact 100 40,address:0x1a2b"));
        assert!(cmds[0].contains("resizewindowpixel exact 800 600,address:0x1a2b"));
        assert_eq!(
            cmds[1],
            "dispatch movetoworkspacesilent special:minimized,address:0x1a2b"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn full_morphglass_lifecycle_preview_commit_move_resize_minimize_and_clear() {
        let safe = ScreenRect {
            x: 0,
            y: 24,
            w: 1920,
            h: 1056,
        };
        let mut engine = MorphGlassEngine::new(MorphGlassConfig::default());
        engine.register_window(MorphWindow {
            id: 1,
            rect: ScreenRect {
                x: 100,
                y: 100,
                w: 600,
                h: 500,
            },
            cluster_id: None,
            min_w: MIN_MORPH_WINDOW_W,
            min_h: MIN_MORPH_WINDOW_H,
            minimized: false,
        });
        engine.register_window(MorphWindow {
            id: 2,
            rect: ScreenRect {
                x: 720,
                y: 100,
                w: 600,
                h: 500,
            },
            cluster_id: None,
            min_w: MIN_MORPH_WINDOW_W,
            min_h: MIN_MORPH_WINDOW_H,
            minimized: false,
        });

        // 1. preview_drag near right edge of window 1 creates a magnetic metaball bridge
        let bridge = engine
            .preview_drag(
                2,
                ScreenRect {
                    x: 712,
                    y: 100,
                    w: 600,
                    h: 500,
                },
                safe,
            )
            .expect("expected magnetic metaball bridge");
        assert!(bridge.strength > 0.0);

        // 2. commit_drop fuses both into a unified cluster
        let outcome = engine
            .commit_drop(
                2,
                ScreenRect {
                    x: 706,
                    y: 100,
                    w: 600,
                    h: 500,
                },
                safe,
            )
            .expect("expected fusion outcome");
        let cid = match outcome {
            FusionOutcome::Fused {
                cluster_id,
                members,
                ..
            } => {
                assert_eq!(members.len(), 2);
                cluster_id
            }
            other => panic!("expected Fused, got {other:?}"),
        };

        // 3. move_cluster shifts the unified cluster atomically
        let moved = engine.move_cluster(cid, 40, 20, safe).expect("move cluster");
        assert_eq!(moved.x, 140);
        assert_eq!(moved.y, 120);

        // 4. resize_divider adjusts adjacent fused tiles proportionally
        assert!(engine.resize_divider(cid, 0, 50));

        // 5. toggle_cluster_minimize collapses and restores together
        assert_eq!(engine.toggle_cluster_minimize(cid), Some(true));
        assert_eq!(engine.toggle_cluster_minimize(cid), Some(false));

        // 6. sync_to_wm emits Hyprland commands + MorphGlassOverlay JSON
        let mut adapter = HyprlandMorphGlassAdapter::with_socket(None, DEFAULT_SHELL_QML, true);
        engine.sync_to_wm(&mut adapter).expect("sync_to_wm");
        let overlay = adapter.last_overlay_json().expect("overlay json");
        assert!(overlay.contains("\"clusters\":["));
        adapter.clear_overlay().expect("clear");
        assert!(adapter.last_overlay_json().is_none());
    }
}
