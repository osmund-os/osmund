//! Zero-unsafe Wayland wire client for `hyprland_global_shortcuts_manager_v1` and
//! `ext_image_copy_capture_manager_v1` capability discovery on `osmund-wm`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::sync::mpsc;

use crate::shortcuts::encode_wl_register_shortcut;

const WL_DISPLAY: u32 = 1;
const WL_REGISTRY: u32 = 2;
const WL_SYNC_CB: u32 = 3;
const GLOBAL_SHORTCUTS_MGR: u32 = 4;

/// Globals discovered on the compositor during the Wayland registry handshake.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CompositorCapabilities {
    pub global_shortcuts: Option<(u32, u32)>,
    pub image_copy_capture: Option<(u32, u32)>,
    pub output_capture_source: Option<(u32, u32)>,
    pub toplevel_capture_source: Option<(u32, u32)>,
}

/// Commands sent from D-Bus portal handlers to the Wayland event loop.
#[derive(Debug, Clone)]
pub enum WaylandCmd {
    RegisterShortcut {
        session_handle: String,
        app_id: String,
        shortcut_id: String,
        description: String,
        trigger_description: String,
    },
    UnbindSession {
        session_handle: String,
    },
}

/// Shortcut activation/deactivation events received from the compositor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutEvent {
    pub session_handle: String,
    pub shortcut_id: String,
    pub pressed: bool,
    pub timestamp: u64,
}

fn wl_pack_str(s: &str) -> Vec<u8> {
    let bytes = s.as_bytes();
    let len = (bytes.len() + 1) as u32;
    let mut out = Vec::with_capacity(4 + bytes.len() + 4);
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(bytes);
    out.push(0);
    let pad = (4 - (out.len() % 4)) % 4;
    out.resize(out.len() + pad, 0);
    out
}

fn wl_unpack_str(payload: &[u8], offset: usize) -> Option<(String, usize)> {
    if offset + 4 > payload.len() {
        return None;
    }
    let len = u32::from_le_bytes(payload[offset..offset + 4].try_into().ok()?) as usize;
    let start = offset + 4;
    let padded = (len + 3) & !3;
    if start + padded > payload.len() {
        return None;
    }
    let raw = &payload[start..start + len];
    let trimmed = raw.strip_suffix(&[0]).unwrap_or(raw);
    let s = String::from_utf8_lossy(trimmed).into_owned();
    Some((s, start + padded))
}

fn wl_msg(obj_id: u32, opcode: u16, payload: &[u8]) -> Vec<u8> {
    let size = (8 + payload.len()) as u32;
    let mut out = Vec::with_capacity(size as usize);
    out.extend_from_slice(&obj_id.to_le_bytes());
    out.extend_from_slice(&((size << 16) | u32::from(opcode)).to_le_bytes());
    out.extend_from_slice(payload);
    out
}

pub fn default_wayland_socket() -> Option<PathBuf> {
    let disp = std::env::var("WAYLAND_DISPLAY").ok()?;
    if disp.is_empty() {
        return None;
    }
    let p = PathBuf::from(&disp);
    if p.is_absolute() {
        return Some(p);
    }
    let rt = std::env::var("XDG_RUNTIME_DIR").ok()?;
    if rt.is_empty() {
        return None;
    }
    Some(PathBuf::from(rt).join(disp))
}

/// Handle to the background Wayland global-shortcuts loop.
#[derive(Clone)]
pub struct WaylandBridge {
    tx: mpsc::UnboundedSender<WaylandCmd>,
    pub caps: CompositorCapabilities,
}

impl WaylandBridge {
    pub fn register_shortcut(
        &self,
        session_handle: String,
        app_id: String,
        shortcut_id: String,
        description: String,
        trigger_description: String,
    ) {
        let _ = self.tx.send(WaylandCmd::RegisterShortcut {
            session_handle,
            app_id,
            shortcut_id,
            description,
            trigger_description,
        });
    }

    pub fn unbind_session(&self, session_handle: String) {
        let _ = self.tx.send(WaylandCmd::UnbindSession { session_handle });
    }
}

/// Connect to the Wayland compositor, run the registry handshake, and spawn the event loop.
pub async fn connect_wayland(
    sock_path: &Path,
) -> std::io::Result<(WaylandBridge, mpsc::UnboundedReceiver<ShortcutEvent>)> {
    let mut stream = UnixStream::connect(sock_path).await?;

    // Send wl_display::get_registry(2) + wl_display::sync(3)
    let mut init = wl_msg(WL_DISPLAY, 1, &WL_REGISTRY.to_le_bytes());
    init.extend_from_slice(&wl_msg(WL_DISPLAY, 0, &WL_SYNC_CB.to_le_bytes()));
    stream.write_all(&init).await?;

    let mut rx_buf: Vec<u8> = Vec::with_capacity(4096);
    let mut tmp = [0u8; 4096];
    let mut caps = CompositorCapabilities::default();
    let mut sync_done = false;

    while !sync_done {
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "Wayland socket closed during handshake",
            ));
        }
        rx_buf.extend_from_slice(&tmp[..n]);
        while rx_buf.len() >= 8 {
            let obj_id = u32::from_le_bytes(rx_buf[0..4].try_into().unwrap());
            let size_op = u32::from_le_bytes(rx_buf[4..8].try_into().unwrap());
            let size = (size_op >> 16) as usize;
            let opcode = (size_op & 0xFFFF) as u16;
            if size < 8 || rx_buf.len() < size {
                break;
            }
            let payload = rx_buf[8..size].to_vec();
            rx_buf.drain(..size);

            if obj_id == WL_REGISTRY && opcode == 0 {
                if payload.len() >= 8 {
                    let name = u32::from_le_bytes(payload[0..4].try_into().unwrap());
                    if let Some((iface, off)) = wl_unpack_str(&payload, 4)
                        && off + 4 <= payload.len()
                    {
                        let ver = u32::from_le_bytes(payload[off..off + 4].try_into().unwrap());
                        match iface.as_str() {
                            "hyprland_global_shortcuts_manager_v1" => {
                                caps.global_shortcuts = Some((name, ver));
                            }
                            "ext_image_copy_capture_manager_v1" => {
                                caps.image_copy_capture = Some((name, ver));
                            }
                            "ext_output_image_capture_source_manager_v1" => {
                                caps.output_capture_source = Some((name, ver));
                            }
                            "ext_foreign_toplevel_image_capture_source_manager_v1" => {
                                caps.toplevel_capture_source = Some((name, ver));
                            }
                            _ => {}
                        }
                    }
                }
            } else if obj_id == WL_SYNC_CB && opcode == 0 {
                sync_done = true;
            }
        }
    }

    let bound_shortcuts = if let Some((name, ver)) = caps.global_shortcuts {
        let mut pl = Vec::new();
        pl.extend_from_slice(&name.to_le_bytes());
        pl.extend_from_slice(&wl_pack_str("hyprland_global_shortcuts_manager_v1"));
        pl.extend_from_slice(&ver.min(1).to_le_bytes());
        pl.extend_from_slice(&GLOBAL_SHORTCUTS_MGR.to_le_bytes());
        stream.write_all(&wl_msg(WL_REGISTRY, 0, &pl)).await?;
        true
    } else {
        false
    };

    let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<WaylandCmd>();
    let (ev_tx, ev_rx) = mpsc::unbounded_channel::<ShortcutEvent>();

    tokio::spawn(async move {
        let mut next_id: u32 = 10;
        let mut obj_to_sc: HashMap<u32, (String, String)> = HashMap::new();
        let mut buf = [0u8; 4096];

        loop {
            tokio::select! {
                cmd = cmd_rx.recv() => {
                    let Some(cmd) = cmd else { break };
                    match cmd {
                        WaylandCmd::RegisterShortcut {
                            session_handle,
                            app_id,
                            shortcut_id,
                            description,
                            trigger_description,
                        } => {
                            if !bound_shortcuts {
                                continue;
                            }
                            let nid = next_id;
                            next_id = next_id.wrapping_add(1).max(10);
                            let msg = encode_wl_register_shortcut(
                                GLOBAL_SHORTCUTS_MGR,
                                nid,
                                &shortcut_id,
                                &app_id,
                                &description,
                                &trigger_description,
                            );
                            if stream.write_all(&msg).await.is_ok() {
                                obj_to_sc.insert(nid, (session_handle, shortcut_id));
                            }
                        }
                        WaylandCmd::UnbindSession { session_handle } => {
                            let gone: Vec<u32> = obj_to_sc
                                .iter()
                                .filter_map(|(&id, (sh, _))| (sh == &session_handle).then_some(id))
                                .collect();
                            for id in gone {
                                obj_to_sc.remove(&id);
                                let _ = stream.write_all(&wl_msg(id, 0, &[])).await;
                            }
                        }
                    }
                }
                read_res = stream.read(&mut buf) => {
                    let Ok(n) = read_res else { break };
                    if n == 0 {
                        break;
                    }
                    rx_buf.extend_from_slice(&buf[..n]);
                    while rx_buf.len() >= 8 {
                        let obj_id = u32::from_le_bytes(rx_buf[0..4].try_into().unwrap());
                        let size_op = u32::from_le_bytes(rx_buf[4..8].try_into().unwrap());
                        let size = (size_op >> 16) as usize;
                        let opcode = (size_op & 0xFFFF) as u16;
                        if size < 8 || rx_buf.len() < size {
                            break;
                        }
                        let payload = rx_buf[8..size].to_vec();
                        rx_buf.drain(..size);

                        if let Some((session_handle, shortcut_id)) = obj_to_sc.get(&obj_id)
                            && (opcode == 0 || opcode == 1)
                        {
                            let timestamp = if payload.len() >= 8 {
                                let hi = u32::from_le_bytes(payload[0..4].try_into().unwrap()) as u64;
                                let lo = u32::from_le_bytes(payload[4..8].try_into().unwrap()) as u64;
                                (hi << 32) | lo
                            } else {
                                0
                            };
                            let _ = ev_tx.send(ShortcutEvent {
                                session_handle: session_handle.clone(),
                                shortcut_id: shortcut_id.clone(),
                                pressed: opcode == 0,
                                timestamp,
                            });
                        }
                    }
                }
            }
        }
    });

    Ok((WaylandBridge { tx: cmd_tx, caps }, ev_rx))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::UnixListener;

    #[tokio::test]
    async fn wayland_bridge_discovers_portal_globals_and_roundtrips_shortcuts() {
        let sock_path = std::env::temp_dir().join(format!(
            "osmund-portal-wl-test-{}.sock",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&sock_path);
        let listener = UnixListener::bind(&sock_path).expect("bind mock wl");

        let server = tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.expect("accept");
            let mut rx = Vec::new();
            let mut buf = [0u8; 4096];
            let mut registered_id: Option<u32> = None;
            let mut destroyed = false;

            while !destroyed {
                let n = s.read(&mut buf).await.expect("read");
                if n == 0 {
                    break;
                }
                rx.extend_from_slice(&buf[..n]);
                while rx.len() >= 8 {
                    let obj = u32::from_le_bytes(rx[0..4].try_into().unwrap());
                    let size_op = u32::from_le_bytes(rx[4..8].try_into().unwrap());
                    let size = (size_op >> 16) as usize;
                    let op = (size_op & 0xFFFF) as u16;
                    if rx.len() < size {
                        break;
                    }
                    let pl = rx[8..size].to_vec();
                    rx.drain(..size);

                    if obj == WL_DISPLAY && op == 1 {
                        let reg = u32::from_le_bytes(pl[0..4].try_into().unwrap());
                        for (name, iface) in [
                            (10u32, "hyprland_global_shortcuts_manager_v1"),
                            (11u32, "ext_image_copy_capture_manager_v1"),
                            (12u32, "ext_output_image_capture_source_manager_v1"),
                            (13u32, "ext_foreign_toplevel_image_capture_source_manager_v1"),
                        ] {
                            let mut g = Vec::new();
                            g.extend_from_slice(&name.to_le_bytes());
                            g.extend_from_slice(&wl_pack_str(iface));
                            g.extend_from_slice(&1u32.to_le_bytes());
                            s.write_all(&wl_msg(reg, 0, &g)).await.unwrap();
                        }
                    } else if obj == WL_DISPLAY && op == 0 {
                        let cb = u32::from_le_bytes(pl[0..4].try_into().unwrap());
                        s.write_all(&wl_msg(cb, 0, &1u32.to_le_bytes())).await.unwrap();
                    } else if obj == GLOBAL_SHORTCUTS_MGR && op == 0 {
                        let sid = u32::from_le_bytes(pl[0..4].try_into().unwrap());
                        registered_id = Some(sid);
                        let mut ts = Vec::new();
                        ts.extend_from_slice(&0u32.to_le_bytes());
                        ts.extend_from_slice(&42u32.to_le_bytes());
                        ts.extend_from_slice(&0u32.to_le_bytes());
                        s.write_all(&wl_msg(sid, 0, &ts)).await.unwrap(); // pressed
                        s.write_all(&wl_msg(sid, 1, &ts)).await.unwrap(); // released
                    } else if registered_id == Some(obj) && op == 0 {
                        destroyed = true;
                    }
                }
            }
            assert!(destroyed, "expected destroy on session unbind");
        });

        let (bridge, mut ev_rx) = connect_wayland(&sock_path).await.expect("connect");
        assert!(bridge.caps.global_shortcuts.is_some());
        assert!(bridge.caps.image_copy_capture.is_some());
        assert!(bridge.caps.output_capture_source.is_some());
        assert!(bridge.caps.toplevel_capture_source.is_some());

        bridge.register_shortcut(
            "/s/1".into(),
            "org.example.App".into(),
            "ptt".into(),
            "Push to talk".into(),
            "SUPER+M".into(),
        );
        let ev1 = ev_rx.recv().await.expect("pressed");
        assert_eq!(ev1, ShortcutEvent { session_handle: "/s/1".into(), shortcut_id: "ptt".into(), pressed: true, timestamp: 42 });
        let ev2 = ev_rx.recv().await.expect("released");
        assert_eq!(ev2, ShortcutEvent { session_handle: "/s/1".into(), shortcut_id: "ptt".into(), pressed: false, timestamp: 42 });

        bridge.unbind_session("/s/1".into());
        server.await.expect("server");
        let _ = std::fs::remove_file(&sock_path);
    }
}
