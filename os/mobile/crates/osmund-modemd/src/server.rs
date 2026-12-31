//! The socket the phone app talks to: one JSON request per line, one JSON reply per line.

use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::{chown, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use nix::sys::socket::{getsockopt, sockopt::PeerCredentials};
use serde_json::{json, Value};

use crate::service::Service;

const LONGEST: u64 = 32 * 1024;
const MOST: usize = 24;

fn wrong(what: &str) -> io::Error {
    io::Error::other(what)
}

/// Opens the socket for root and one group; the file's own permissions keep everyone else out.
pub fn open(path: &Path, group: Option<u32>) -> io::Result<UnixListener> {
    let _ = fs::remove_file(path);
    let socket = UnixListener::bind(path)?;
    if group.is_some() {
        chown(path, None, group)?;
    }
    fs::set_permissions(path, fs::Permissions::from_mode(0o660))?;
    Ok(socket)
}

pub fn serve(service: &Arc<Service>, socket: &UnixListener) {
    let busy = Arc::new(AtomicUsize::new(0));
    for line in socket.incoming().flatten() {
        if busy.load(Ordering::Relaxed) >= MOST {
            continue; // dropped: the other side sees the line close
        }
        busy.fetch_add(1, Ordering::Relaxed);
        let (service, count) = (Arc::clone(service), Arc::clone(&busy));
        let started = thread::Builder::new()
            .name("modem-client".into())
            .spawn(move || {
                let _ = answer(&service, line);
                count.fetch_sub(1, Ordering::Relaxed);
            });
        if started.is_err() {
            busy.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

fn answer(service: &Arc<Service>, mut line: UnixStream) -> io::Result<()> {
    line.set_read_timeout(Some(Duration::from_secs(2)))?;
    line.set_write_timeout(Some(Duration::from_secs(5)))?;
    let user = getsockopt(&line, PeerCredentials)?.uid();
    let mut raw = String::new();
    BufReader::new((&line).take(LONGEST)).read_line(&mut raw)?;
    let request: Value = serde_json::from_str(&raw).unwrap_or_default();
    if request["action"] == "subscribe" {
        writeln!(
            line,
            "{}",
            json!({"ok": true, "result": {"subscribed": true}})
        )?;
        return follow(service, line);
    }
    line.set_nonblocking(true)?;
    let gave_up = || matches!((&line).read(&mut [0; 1]), Ok(0));
    let reply = match act(service, &request, user, &gave_up) {
        Ok(result) => json!({"ok": true, "result": result}),
        Err(e) => json!({"ok": false, "error": e.to_string()}),
    };
    line.set_nonblocking(false)?;
    writeln!(line, "{reply}")
}

/// Sends the status now and after every change, until the other side closes the line.
fn follow(service: &Service, mut line: UnixStream) -> io::Result<()> {
    let mut last = Value::Null;
    let mut seen = 0;
    line.set_nonblocking(true)?;
    while !service.link.gone() {
        let status = service.status();
        if status != last {
            line.set_nonblocking(false)?;
            writeln!(line, "{}", json!({"event": "status", "status": status}))?;
            line.set_nonblocking(true)?;
            last = status;
        }
        if matches!(line.read(&mut [0; 16]), Ok(0)) {
            return Ok(());
        }
        let next = service.wait(Duration::from_secs(20), |s| {
            (s.version != seen).then_some(s.version)
        });
        seen = next.unwrap_or(seen);
    }
    Ok(())
}

fn act(
    service: &Service,
    request: &Value,
    user: u32,
    gave_up: &dyn Fn() -> bool,
) -> io::Result<Value> {
    let text = |name: &str| {
        request[name]
            .as_str()
            .ok_or_else(|| wrong("The request is not complete"))
    };
    let nothing = |()| json!({});
    let outcome = |(state, why): (String, String)| json!({"state": state, "error": why});
    match text("action")? {
        "status" => Ok(service.status()),
        "dial" => {
            let id = service.dial(text("number")?, gave_up)?;
            Ok(json!({"call": id}))
        }
        "accept" => service.answer(text("id")?).map(nothing),
        "hangup" => service.hang_up(text("id")?).map(nothing),
        "delete-call" => service.forget_call(text("id")?).map(nothing),
        "dtmf" => service.tones(text("id")?, text("keys")?).map(nothing),
        "sim-pin" => service
            .unlock(text("pin")?, request["last_try"] == true)
            .map(nothing),
        "audio" if request["what"] == "volume" => {
            let level = request["value"].as_u64().filter(|v| *v <= 100);
            let level = level.ok_or_else(|| wrong("Say a volume from 0 to 100"))?;
            service.set_volume(level as u8)?;
            Ok(service.status()["audio"].take())
        }
        "audio" => {
            let on = match text("value")? {
                "on" => true,
                "off" => false,
                _ => return Err(wrong("Say on or off")),
            };
            service.sound_switch(text("what")?, on, user)?;
            Ok(service.status()["audio"].take())
        }
        "sms-send" => service
            .send_text(text("request_id")?, text("number")?, text("text")?)
            .map(outcome),
        "sms-status" => crate::link::hold(&service.store)
            .outcome(text("request_id")?)
            .map(outcome),
        "sms-list" => service.texts(),
        "sms-delete" => service.forget_text(text("id")?).map(nothing),
        _ => Err(wrong("This service can't do that")),
    }
}
