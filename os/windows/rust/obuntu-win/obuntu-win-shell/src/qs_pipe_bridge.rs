//! Named-pipe (`\\.\pipe\obuntu-qs-ipc`) to Bloodlang `osmund-shell` loopback TCP bridge.
//!
//! When `osmund-shell.exe` is the active shell host (replacing Qt6 `quickshell.exe`), this
//! zero-idle-CPU background thread accepts existing Windows IPC callers (`osmund-wm-win.exe`
//! snap/MorphGlass overlays, `osmund-win.exe` menu/panel triggers, `wallpaper.rs`) on
//! `\\.\pipe\obuntu-qs-ipc` and forwards each JSON line directly to `osmund-shell`'s loopback
//! TCP endpoint recorded in `%LOCALAPPDATA%\osmund-shell\default.path`.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{
    FlushFileBuffers, ReadFile, WriteFile, PIPE_ACCESS_DUPLEX,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE,
    PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};

static STARTED: AtomicBool = AtomicBool::new(false);

/// Starts the `\\.\pipe\obuntu-qs-ipc` -> `osmund-shell` TCP bridge once per supervisor process.
pub fn ensure_started() {
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("osmund-qs-pipe-bridge".into())
        .spawn(run_pipe_server);
}

fn resolve_osmund_shell_tcp_port() -> Option<u16> {
    let base = std::env::var("LOCALAPPDATA")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| std::env::var("TEMP").ok())?;
    let runtime_dir = PathBuf::from(base).join("osmund-shell");
    let default_ptr = runtime_dir.join("default.path");
    let sock_file = std::fs::read_to_string(&default_ptr).ok()?;
    let sock_path = sock_file.lines().next()?.trim();
    if sock_path.is_empty() {
        return None;
    }
    let endpoint = if sock_path.starts_with("tcp://") {
        sock_path.to_string()
    } else {
        std::fs::read_to_string(sock_path).ok()?.trim().to_string()
    };
    let rest = endpoint.strip_prefix("tcp://")?.trim();
    let port_str = rest.rsplit(':').next()?.trim();
    port_str.parse::<u16>().ok().filter(|&p| p > 0)
}

fn forward_to_osmund_shell(line: &str) -> String {
    let Some(port) = resolve_osmund_shell_tcp_port() else {
        return "{\"ok\":false,\"error\":\"osmund-shell ipc unavailable\"}\n".into();
    };
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(250)) else {
        return "{\"ok\":false,\"error\":\"osmund-shell connect failed\"}\n".into();
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(1000)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
    let mut wire = line.trim_end_matches(['\r', '\n']).to_string();
    wire.push('\n');
    if stream.write_all(wire.as_bytes()).is_err() {
        return "{\"ok\":false,\"error\":\"osmund-shell write failed\"}\n".into();
    }
    let mut reply = Vec::new();
    let _ = stream.read_to_end(&mut reply);
    if reply.is_empty() {
        "{\"ok\":true}\n".into()
    } else {
        let mut s = String::from_utf8_lossy(&reply).into_owned();
        if !s.ends_with('\n') {
            s.push('\n');
        }
        s
    }
}

fn run_pipe_server() {
    let pipe_w: Vec<u16> = r"\\.\pipe\obuntu-qs-ipc"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    loop {
        let handle = unsafe {
            CreateNamedPipeW(
                pipe_w.as_ptr(),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                PIPE_UNLIMITED_INSTANCES,
                8192,
                8192,
                0,
                std::ptr::null(),
            )
        };
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            std::thread::sleep(Duration::from_millis(500));
            continue;
        }
        let connected = unsafe { ConnectNamedPipe(handle, std::ptr::null_mut()) } != 0
            || unsafe { windows_sys::Win32::Foundation::GetLastError() }
                == windows_sys::Win32::Foundation::ERROR_PIPE_CONNECTED;
        if connected {
            let mut buf = [0u8; 8192];
            let mut read_n = 0u32;
            let ok = unsafe {
                ReadFile(
                    handle,
                    buf.as_mut_ptr(),
                    buf.len() as u32,
                    &mut read_n,
                    std::ptr::null_mut(),
                )
            };
            if ok != 0 && read_n > 0 {
                let req = String::from_utf8_lossy(&buf[..read_n as usize]);
                let resp = forward_to_osmund_shell(&req);
                let mut written = 0u32;
                unsafe {
                    let _ = WriteFile(
                        handle,
                        resp.as_ptr(),
                        resp.len() as u32,
                        &mut written,
                        std::ptr::null_mut(),
                    );
                    let _ = FlushFileBuffers(handle);
                }
            }
            unsafe {
                let _ = DisconnectNamedPipe(handle);
            }
        }
        unsafe {
            let _ = CloseHandle(handle);
        }
    }
}
