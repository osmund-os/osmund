#![forbid(unsafe_code)]
//! Sends OSmund window commands to the Bloodlang window manager (`osmund-wm-win.exe`).
//!
//! `osmund-win-wm` listens on a named pipe; `osmund-wm-win` speaks Hyprland-style text over
//! loopback TCP. Menus and settings build a [`WmCommand`] and try the pipe first, so without this
//! route every window setting was silently dropped while the Bloodlang manager was running.

use crate::ipc::{WindowInfo, WmCommand, WmResponse, WmStateSnapshot, WorkspaceInfo};
use crate::layout::LayoutMode;
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::PathBuf;
use std::time::Duration;

/// Port the supervisor starts `osmund-wm-win.exe` on.
pub const BLOOD_WM_PORT: u16 = 49200;

/// Per-user secret file authenticating loopback TCP control commands on [`BLOOD_WM_PORT`].
pub fn ipc_token_path() -> Option<PathBuf> {
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let t = local.trim();
        if !t.is_empty() {
            return Some(PathBuf::from(t).join("OSmund").join("current").join("wm-ipc.token"));
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let t = home.trim();
        if !t.is_empty() {
            return Some(PathBuf::from(t).join(".local").join("state").join("osmund").join("wm-ipc.token"));
        }
    }
    None
}

/// Generates a fresh 256-bit (64-hex-char) per-session token backed by the OS CSPRNG
/// (`RandomState` uses `BCryptGenRandom` on Windows and `getrandom` on Linux) and writes it
/// into [`ipc_token_path`] inside the user's private profile directory.
pub fn generate_and_save_ipc_token() -> Result<String, String> {
    let mut token = String::with_capacity(64);
    for i in 0u64..4 {
        let mut h = RandomState::new().build_hasher();
        h.write_u64(i);
        h.write_u32(std::process::id());
        token.push_str(&format!("{:016x}", h.finish()));
    }
    let path = ipc_token_path().ok_or_else(|| "LOCALAPPDATA/HOME not set".to_string())?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create token dir: {e}"))?;
    }
    std::fs::write(&path, format!("{token}\n")).map_err(|e| format!("write ipc token: {e}"))?;
    Ok(token)
}

/// Reads the current per-user IPC token, if configured by the supervisor.
pub fn read_ipc_token() -> Option<String> {
    let path = ipc_token_path()?;
    let raw = std::fs::read_to_string(path).ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() { None } else { Some(trimmed.to_string()) }
}

/// Formats an optional `hwnd` selector for `osmund-wm-win` (`" address:0x..."` or `""`).
fn target_suffix(hwnd: Option<u64>) -> String {
    match hwnd {
        Some(h) if h != 0 => format!(" address:0x{h:x}"),
        _ => String::new(),
    }
}

/// Translates a command, or `None` when `osmund-wm-win` has no equivalent.
pub fn to_blood_command(cmd: &WmCommand) -> Option<String> {
    let dir = |d: &str| d.chars().next().map(|c| c.to_ascii_lowercase());
    Some(match cmd {
        WmCommand::FocusWorkspace { workspace } => format!("dispatch workspace {workspace}"),
        WmCommand::FocusPreviousWorkspace => "dispatch workspace previous".into(),
        WmCommand::SwitchWorkspaceRelative { delta: 1 } => "dispatch workspace e+1".into(),
        WmCommand::SwitchWorkspaceRelative { delta: -1 } => "dispatch workspace e-1".into(),
        WmCommand::FocusWindow { hwnd } if *hwnd != 0 => {
            format!("dispatch focuswindow address:0x{hwnd:x}")
        }
        WmCommand::BringToTop { hwnd } => {
            format!("dispatch focuswindow{}", target_suffix(*hwnd))
        }
        WmCommand::MinimizeWindow { hwnd } => {
            format!("dispatch minimizewindow{}", target_suffix(*hwnd))
        }
        WmCommand::RestoreLastMinimized => "dispatch restoreminimized".into(),
        WmCommand::RestoreAllMinimized => "dispatch restoreallminimized".into(),
        WmCommand::SetLayout { mode } => format!("keyword general:layout {}", blood_layout(*mode)),
        WmCommand::ToggleFloating => "dispatch togglefloating".into(),
        WmCommand::TogglePin { hwnd } | WmCommand::FloatPin { hwnd } => {
            format!("dispatch pin{}", target_suffix(*hwnd))
        }
        WmCommand::SnapWindow { hwnd, zone } => {
            format!("dispatch aerosnap {}{}", one_word(zone)?, target_suffix(*hwnd))
        }
        WmCommand::ToggleFullscreen => "dispatch fullscreen".into(),
        WmCommand::CloseActive => "dispatch killactive".into(),
        WmCommand::CloseWindow { hwnd } if *hwnd != 0 => {
            format!("dispatch closewindow address:0x{hwnd:x}")
        }
        WmCommand::MoveFocus { direction } => format!("dispatch movefocus {}", dir(direction)?),
        WmCommand::SwapWindow { direction } => format!("dispatch swapwindow {}", dir(direction)?),
        WmCommand::MoveWindowToMonitor { hwnd, direction } => {
            format!("dispatch movetomonitor {}{}", one_word(direction)?, target_suffix(*hwnd))
        }
        WmCommand::ResizeActive { dx, dy } => format!("dispatch resizeactive {dx} {dy}"),
        WmCommand::ToggleSplit => "dispatch togglesplit".into(),
        WmCommand::ToggleGaps => "dispatch togglegaps".into(),
        WmCommand::ToggleAspectCenter => "dispatch centerlone".into(),
        WmCommand::ToggleShowDesktop => "dispatch showdesktop".into(),
        WmCommand::AeroShake { hwnd } => {
            format!("dispatch aeroshake{}", target_suffix(*hwnd))
        }
        WmCommand::ReloadConfig => "reload".into(),
        // While a new shortcut is recorded, the keys have to reach Settings.
        WmCommand::SetKeyCapture { enabled, timeout_secs } => {
            format!("keypause {}", if *enabled { (*timeout_secs).min(60) } else { 0 })
        }
        _ => return None,
    })
}

fn blood_layout(mode: LayoutMode) -> &'static str {
    match mode {
        LayoutMode::Dwindle => "dwindle",
        LayoutMode::Master => "master",
        LayoutMode::Floating => "freedom",
    }
}

/// Keeps an argument from smuggling in a second command.
fn one_word(s: &str) -> Option<&str> {
    let ok = !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_/".contains(c));
    ok.then_some(s)
}

/// Sends one command and returns the reply, or `None` if the manager is not running.
pub fn request(command: &str) -> Option<String> {
    let tok = read_ipc_token();
    request_on_with_token(BLOOD_WM_PORT, tok.as_deref(), command)
}

fn request_on_with_token(port: u16, token: Option<&str>, command: &str) -> Option<String> {
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(150)).ok()?;
    s.set_read_timeout(Some(Duration::from_millis(1000))).ok()?;
    s.set_write_timeout(Some(Duration::from_millis(500))).ok()?;
    if let Some(t) = token.filter(|t| !t.is_empty()) {
        s.write_all(format!("token:{t} {command}").as_bytes()).ok()?;
    } else {
        s.write_all(command.as_bytes()).ok()?;
    }
    let mut out = Vec::new();
    s.read_to_end(&mut out).ok()?;
    String::from_utf8(out).ok()
}

/// Runs a [`WmCommand`] on the Bloodlang manager.
pub fn send(cmd: &WmCommand) -> Option<WmResponse> {
    match cmd {
        WmCommand::GetState => {
            let layout = current_layout()?;
            let state = parse_state(&request("j/clients")?, &request("j/activeworkspace")?, &layout)?;
            Some(WmResponse::Ok { state: Some(state) })
        }
        WmCommand::CycleLayout => {
            let next = match current_layout()?.as_str() {
                "dwindle" => "master",
                "master" => "freedom",
                "freedom" => "morphglass",
                _ => "dwindle",
            };
            reply(&request(&format!("keyword general:layout {next}"))?)
        }
        _ => {
            if *cmd == WmCommand::ReloadConfig {
                // A changed shortcut ends in a reload. Without a new list the old shortcuts stay.
                let _ = crate::wm_keys::write_wm_keys();
            }
            reply(&request(&to_blood_command(cmd)?)?)
        }
    }
}

/// The pipe's answer, or this manager's own route if the pipe did not know the command.
///
/// `osmund-wm-win` serves the pipe too, but only the commands the shell needs, so settings such as
/// a reload would otherwise be refused there and lost.
pub fn or_send(pipe: Option<WmResponse>, cmd: &WmCommand) -> Option<WmResponse> {
    or_else(pipe, || send(cmd))
}

fn or_else(pipe: Option<WmResponse>, other: impl FnOnce() -> Option<WmResponse>) -> Option<WmResponse> {
    match pipe {
        Some(WmResponse::Ok { .. }) => pipe,
        _ => other().or(pipe),
    }
}

fn reply(text: &str) -> Option<WmResponse> {
    Some(if text.trim() == "ok" {
        WmResponse::Ok { state: None }
    } else {
        WmResponse::Error { message: text.trim().to_string() }
    })
}

/// `dwindle`, `master`, `freedom` or `morphglass`.
pub fn current_layout() -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(&request("getoption general:layout")?).ok()?;
    Some(v.get("str")?.as_str()?.to_string())
}

fn parse_state(clients: &str, active_ws: &str, layout: &str) -> Option<WmStateSnapshot> {
    let clients: Vec<serde_json::Value> = serde_json::from_str(clients).ok()?;
    let active: serde_json::Value = serde_json::from_str(active_ws).ok()?;
    let active_workspace = active.get("id")?.as_u64()? as u8;
    let pair = |v: &serde_json::Value, key: &str| -> (i32, i32) {
        let at = |i: usize| v[key][i].as_i64().unwrap_or(0) as i32;
        (at(0), at(1))
    };
    let windows: Vec<WindowInfo> = clients
        .iter()
        .filter_map(|c| {
            let (x, y) = pair(c, "at");
            let (width, height) = pair(c, "size");
            let text = |k: &str| c[k].as_str().unwrap_or_default().to_string();
            Some(WindowInfo {
                // `osmund-wm-win` emits real lowercase hex after `0x` (e.g. `0x60026`).
                hwnd: {
                    let raw = c["address"].as_str()?;
                    if let Some(hex) = raw.strip_prefix("0x").or_else(|| raw.strip_prefix("0X")) {
                        u64::from_str_radix(hex, 16).ok()?
                    } else {
                        raw.parse().ok()?
                    }
                },
                title: text("title"),
                process_name: String::new(),
                class_name: text("class"),
                workspace: c["workspace"]["id"].as_u64().unwrap_or(0) as u8,
                focused: c["focused"].as_bool().unwrap_or(false),
                minimized: c["hidden"].as_bool().unwrap_or(false),
                floating: c["floating"].as_bool().unwrap_or(false),
                fullscreen: c["fullscreen"].as_u64().unwrap_or(0) != 0,
                pinned: c["pinned"].as_bool().unwrap_or(false),
                x,
                y,
                width,
                height,
                pid: c["pid"].as_u64().unwrap_or(0) as u32,
            })
        })
        .collect();
    let focused = windows.iter().find(|w| w.focused);
    let workspaces = (1..=10u8)
        .map(|id| WorkspaceInfo {
            id,
            active: id == active_workspace,
            window_count: windows.iter().filter(|w| w.workspace == id).count(),
        })
        .collect();
    Some(WmStateSnapshot {
        active_workspace,
        layout: match layout {
            "dwindle" => LayoutMode::Dwindle,
            "master" => LayoutMode::Master,
            _ => LayoutMode::Floating,
        },
        focused_title: focused.map(|w| w.title.clone()).unwrap_or_default(),
        focused_hwnd: focused.map_or(0, |w| w.hwnd),
        managed_count: windows.len(),
        theme_id: String::new(),
        workspaces,
        windows,
        push: false,
    })
}

/// Window layouts offered in the menu: `(menu value, Bloodlang mode, pipe mode)`.
pub const MENU_LAYOUTS: [(&str, &str, LayoutMode); 4] = [
    ("freedom", "freedom", LayoutMode::Floating),
    ("morphglass", "morphglass", LayoutMode::Floating),
    ("tiling", "dwindle", LayoutMode::Dwindle),
    ("master", "master", LayoutMode::Master),
];

/// `window-layout.conf` for a menu choice. The marker line is what `osmund-wm-win` and
/// [`saved_menu_layout`] read; the block keeps the choice for `osmund-win-wm`.
pub fn menu_layout_conf(name: &str) -> Option<String> {
    let (value, _, mode) = MENU_LAYOUTS.iter().find(|(v, _, _)| *v == name)?;
    let conf = match mode {
        LayoutMode::Floating => "floating",
        LayoutMode::Master => "master",
        LayoutMode::Dwindle => "dwindle",
    };
    Some(format!("# osmund-layout: {value}\ngeneral {{\n    layout = {conf}\n}}\n"))
}

pub fn saved_menu_layout(conf: &str) -> Option<&'static str> {
    // Older builds wrote the marker under the previous name.
    let v = conf
        .lines()
        .map(str::trim)
        .find_map(|l| l.strip_prefix("# osmund-layout:").or_else(|| l.strip_prefix("# obuntu-layout:")))?
        .trim();
    MENU_LAYOUTS.iter().map(|(n, _, _)| *n).find(|n| *n == v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn commands_map_to_the_dispatchers_the_manager_has() {
        let m = |c: WmCommand| to_blood_command(&c);
        assert_eq!(m(WmCommand::SetLayout { mode: LayoutMode::Floating }).as_deref(), Some("keyword general:layout freedom"));
        assert_eq!(m(WmCommand::SnapWindow { hwnd: None, zone: "top-left".into() }).as_deref(), Some("dispatch aerosnap top-left"));
        assert_eq!(m(WmCommand::MoveFocus { direction: "Left".into() }).as_deref(), Some("dispatch movefocus l"));
        assert_eq!(m(WmCommand::ReloadConfig).as_deref(), Some("reload"));
        assert_eq!(m(WmCommand::SetKeyCapture { enabled: true, timeout_secs: 10 }).as_deref(), Some("keypause 10"));
        assert_eq!(m(WmCommand::SetKeyCapture { enabled: false, timeout_secs: 10 }).as_deref(), Some("keypause 0"));
        // Per-window targeting & parity dispatchers map cleanly to osmund-wm-win.
        assert_eq!(m(WmCommand::SnapWindow { hwnd: Some(0x60026), zone: "left".into() }).as_deref(), Some("dispatch aerosnap left address:0x60026"));
        assert_eq!(m(WmCommand::FocusWindow { hwnd: 0x60026 }).as_deref(), Some("dispatch focuswindow address:0x60026"));
        assert_eq!(m(WmCommand::CloseWindow { hwnd: 0x60026 }).as_deref(), Some("dispatch closewindow address:0x60026"));
        assert_eq!(m(WmCommand::MinimizeWindow { hwnd: Some(0x60026) }).as_deref(), Some("dispatch minimizewindow address:0x60026"));
        assert_eq!(m(WmCommand::TogglePin { hwnd: Some(0x60026) }).as_deref(), Some("dispatch pin address:0x60026"));
        assert_eq!(m(WmCommand::RestoreLastMinimized).as_deref(), Some("dispatch restoreminimized"));
        assert_eq!(m(WmCommand::RestoreAllMinimized).as_deref(), Some("dispatch restoreallminimized"));
        assert_eq!(m(WmCommand::ToggleShowDesktop).as_deref(), Some("dispatch showdesktop"));
        assert_eq!(m(WmCommand::ToggleGaps).as_deref(), Some("dispatch togglegaps"));
        assert_eq!(m(WmCommand::ToggleAspectCenter).as_deref(), Some("dispatch centerlone"));
        assert_eq!(m(WmCommand::AeroShake { hwnd: Some(0x60026) }).as_deref(), Some("dispatch aeroshake address:0x60026"));
        assert_eq!(m(WmCommand::MoveWindowToMonitor { hwnd: Some(0x60026), direction: "next".into() }).as_deref(), Some("dispatch movetomonitor next address:0x60026"));
        // Arguments carrying a second command, or unsupported lifecycle commands, are still refused.
        assert_eq!(m(WmCommand::SnapWindow { hwnd: None, zone: "left ; dispatch exit".into() }), None);
        assert_eq!(m(WmCommand::Exit), None);
    }

    #[test]
    fn talks_to_a_real_socket_with_and_without_ipc_token() {
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = l.local_addr().unwrap().port();
        let t = std::thread::spawn(move || {
            let mut b = [0u8; 128];
            let first = {
                let (mut s, _) = l.accept().unwrap();
                let n = s.read(&mut b).unwrap();
                s.write_all(b"ok").unwrap();
                String::from_utf8_lossy(&b[..n]).into_owned()
            };
            let second = {
                let (mut s2, _) = l.accept().unwrap();
                let n2 = s2.read(&mut b).unwrap();
                s2.write_all(b"ok").unwrap();
                String::from_utf8_lossy(&b[..n2]).into_owned()
            };
            (first, second)
        });
        assert_eq!(request_on_with_token(port, None, "reload").as_deref(), Some("ok"));
        assert_eq!(request_on_with_token(port, Some("deadbeef"), "reload").as_deref(), Some("ok"));
        assert_eq!(t.join().unwrap(), ("reload".into(), "token:deadbeef reload".into()));
        assert_eq!(request_on_with_token(port, None, "reload"), None);
    }

    #[test]
    fn a_command_the_pipe_refuses_takes_the_other_route() {
        let ok = || Some(WmResponse::Ok { state: None });
        let no = || Some(WmResponse::Error { message: "unknown".into() });
        assert_eq!(or_else(ok(), || panic!("must not be sent twice")), ok());
        assert_eq!(or_else(no(), ok), ok());
        assert_eq!(or_else(None, ok), ok());
        assert_eq!(or_else(no(), || None), no());
    }

    #[test]
    fn state_is_read_from_the_managers_replies() {
        let clients = r#"[{"address":"0x60026","id":1,"hidden":false,"at":[10,-20],"size":[640,480],"workspace":{"id":2,"name":"2"},"floating":true,"class":"App","title":"Hi","pid":42,"pinned":false,"fullscreen":0,"focused":true},{"address":"0x1a2b3c","id":2,"hidden":false,"at":[0,0],"size":[400,300],"workspace":{"id":2,"name":"2"},"floating":false,"class":"App2","title":"Hex","pid":43,"pinned":false,"fullscreen":0,"focused":false}]"#;
        let st = parse_state(clients, r#"{"id":2,"name":"2"}"#, "morphglass").unwrap();
        assert_eq!((st.active_workspace, st.focused_hwnd, st.managed_count), (2, 0x60026, 2));
        assert_eq!(st.windows[1].hwnd, 0x1a2b3c);
        assert_eq!(st.layout, LayoutMode::Floating);
        assert_eq!((st.windows[0].x, st.windows[0].y, st.windows[0].width), (10, -20, 640));
        assert_eq!(st.workspaces.iter().find(|w| w.active).map(|w| (w.id, w.window_count)), Some((2, 2)));
        assert!(parse_state("nonsense", "{}", "dwindle").is_none());
    }

    #[test]
    fn menu_layout_round_trips_and_packages_do_not_count_as_a_menu_choice() {
        for (name, _, _) in MENU_LAYOUTS {
            assert_eq!(saved_menu_layout(&menu_layout_conf(name).unwrap()), Some(name));
        }
        assert_eq!(saved_menu_layout("# obuntu-layout: freedom\n"), Some("freedom"));
        assert_eq!(menu_layout_conf("nope"), None);
        assert_eq!(saved_menu_layout("# Managed by OSmund ShellLayoutAdapter\ngeneral {\n    layout = floating\n}\n"), None);
    }
}
