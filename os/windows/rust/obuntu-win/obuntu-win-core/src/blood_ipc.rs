#![forbid(unsafe_code)]
//! Sends OSmund window commands to the Bloodlang window manager (`osmund-wm-win.exe`).
//!
//! `osmund-win-wm` listens on a named pipe; `osmund-wm-win` speaks Hyprland-style text over
//! loopback TCP. Menus and settings build a [`WmCommand`] and try the pipe first, so without this
//! route every window setting was silently dropped while the Bloodlang manager was running.

use crate::ipc::{WindowInfo, WmCommand, WmResponse, WmStateSnapshot, WorkspaceInfo};
use crate::layout::LayoutMode;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::Duration;

/// Port the supervisor starts `osmund-wm-win.exe` on.
pub const BLOOD_WM_PORT: u16 = 49200;

/// Translates a command, or `None` when `osmund-wm-win` has no equivalent.
///
/// Its dispatchers act on the focused window, so commands naming another window are not mapped:
/// acting on the wrong window would be worse than doing nothing.
pub fn to_blood_command(cmd: &WmCommand) -> Option<String> {
    let dir = |d: &str| d.chars().next().map(|c| c.to_ascii_lowercase());
    Some(match cmd {
        WmCommand::FocusWorkspace { workspace } => format!("dispatch workspace {workspace}"),
        WmCommand::FocusPreviousWorkspace => "dispatch workspace previous".into(),
        WmCommand::SwitchWorkspaceRelative { delta: 1 } => "dispatch workspace e+1".into(),
        WmCommand::SwitchWorkspaceRelative { delta: -1 } => "dispatch workspace e-1".into(),
        WmCommand::SetLayout { mode } => format!("keyword general:layout {}", blood_layout(*mode)),
        WmCommand::ToggleFloating => "dispatch togglefloating".into(),
        WmCommand::TogglePin { hwnd: None } => "dispatch pin".into(),
        WmCommand::SnapWindow { hwnd: None, zone } => format!("dispatch aerosnap {}", one_word(zone)?),
        WmCommand::ToggleFullscreen => "dispatch fullscreen".into(),
        WmCommand::CloseActive => "dispatch killactive".into(),
        WmCommand::MoveFocus { direction } => format!("dispatch movefocus {}", dir(direction)?),
        WmCommand::SwapWindow { direction } => format!("dispatch swapwindow {}", dir(direction)?),
        WmCommand::ResizeActive { dx, dy } => format!("dispatch resizeactive {dx} {dy}"),
        WmCommand::ToggleSplit => "dispatch togglesplit".into(),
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
    request_on(BLOOD_WM_PORT, command)
}

fn request_on(port: u16, command: &str) -> Option<String> {
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(150)).ok()?;
    s.set_read_timeout(Some(Duration::from_millis(1000))).ok()?;
    s.set_write_timeout(Some(Duration::from_millis(500))).ok()?;
    s.write_all(command.as_bytes()).ok()?;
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
                // The manager prints the handle in decimal after its `0x` prefix.
                hwnd: c["address"].as_str()?.trim_start_matches("0x").parse().ok()?,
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
        // Another window, or an argument carrying a second command, is refused.
        assert_eq!(m(WmCommand::SnapWindow { hwnd: Some(7), zone: "left".into() }), None);
        assert_eq!(m(WmCommand::CloseWindow { hwnd: 7 }), None);
        assert_eq!(m(WmCommand::SnapWindow { hwnd: None, zone: "left ; dispatch exit".into() }), None);
        assert_eq!(m(WmCommand::Exit), None);
    }

    #[test]
    fn talks_to_a_real_socket_and_reports_when_nothing_listens() {
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = l.local_addr().unwrap().port();
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut b = [0u8; 64];
            let n = s.read(&mut b).unwrap();
            s.write_all(b"ok").unwrap();
            String::from_utf8_lossy(&b[..n]).into_owned()
        });
        assert_eq!(request_on(port, "reload").as_deref(), Some("ok"));
        assert_eq!(t.join().unwrap(), "reload");
        assert_eq!(request_on(port, "reload"), None);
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
        let clients = r#"[{"address":"0x1311768","id":1,"hidden":false,"at":[10,-20],"size":[640,480],"workspace":{"id":2,"name":"2"},"floating":true,"class":"App","title":"Hi","pid":42,"pinned":false,"fullscreen":0,"focused":true}]"#;
        let st = parse_state(clients, r#"{"id":2,"name":"2"}"#, "morphglass").unwrap();
        assert_eq!((st.active_workspace, st.focused_hwnd, st.managed_count), (2, 1311768, 1));
        assert_eq!(st.layout, LayoutMode::Floating);
        assert_eq!((st.windows[0].x, st.windows[0].y, st.windows[0].width), (10, -20, 640));
        assert_eq!(st.workspaces.iter().find(|w| w.active).map(|w| (w.id, w.window_count)), Some((2, 1)));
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
