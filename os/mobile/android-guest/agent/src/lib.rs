//! Runs inside Android and shows its apps to the phone: each app gets a display of its own, whose picture
//! goes to a window on the phone, and whose touches come from there. See `docs/ANDROID-SANDBOX.md`.
//!
//! `osmund-guest open PACKAGE` asks it to open an app.

mod app;
mod java;
mod ndk;

use java::{Env, Machine, Object, Result};
use osmund_android_sandbox::sys;
use std::io::{BufRead, BufReader, Write};
use std::os::android::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};

/// Android's own objects that every app's thread needs. They are made once and stay.
#[derive(Clone, Copy)]
pub struct Android {
    pub machine: Machine,
    pub context: Object,
}
// SAFETY: these are global references, which Java allows on every thread.
unsafe impl Send for Android {}

pub fn say(text: impl std::fmt::Display) {
    ndk::log(&text.to_string());
}

fn requests(a: Android, l: UnixListener) {
    for s in l.incoming().flatten() {
        // Only Android's own system, which is also how the phone comes in
        if !sys::peer_user(&s).is_ok_and(|u| u == 0 || u == 1000) {
            continue;
        }
        let mut line = String::new();
        if BufReader::new(&s).read_line(&mut line).is_err() {
            continue;
        }
        match line.split_whitespace().collect::<Vec<_>>()[..] {
            ["open", package] => {
                let package = package.to_string();
                std::thread::spawn(move || app::run(a, &package, s));
            }
            _ => drop((&s).write_all(b"unknown\n")),
        }
    }
}

/// When Android's system ends, every app and all we hold of it is gone. Then this ends too, and `init` starts
/// it anew for the next system.
fn stay_with(system: Android) {
    let env = system.machine.here();
    while env.yes(system.context, "isBinderAlive", "()Z", &[]).unwrap_or(false) {
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    say("Android's system ended");
    std::process::exit(1);
}

/// Android's parts come up one after another. An app can be opened once the owner's storage is there.
fn until_ready(env: Env, a: Object) -> Result<()> {
    let began = std::time::Instant::now();
    loop {
        let ready = ["activity", "package", "window", "display", "input"].iter().all(|name| {
            env.short(|| {
                env.of("android/os/ServiceManager", "checkService", "(Ljava/lang/String;)Landroid/os/IBinder;", &[env.string(name).into()])
                    .and_then(|s| env.yes(s, "isBinderAlive", "()Z", &[]))
                    .unwrap_or(false)
            })
        }) && env.short(|| {
            env.get(a, "getSystemService", "(Ljava/lang/String;)Ljava/lang/Object;", &[env.string("user").into()])
                .and_then(|u| env.yes(u, "isUserUnlocked", "()Z", &[]))
                .unwrap_or(false)
        });
        if ready {
            return Ok(());
        }
        if began.elapsed().as_secs() > 300 {
            return Err("Android's parts did not come up".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
}

fn start(env: Env) -> Result<()> {
    env.of("android/os/Looper", "prepareMainLooper", "()V", &[])?;
    let thread = env.of("android/app/ActivityThread", "systemMain", "()Landroid/app/ActivityThread;", &[])?;
    let context = env.get(thread, "getSystemContext", "()Landroid/app/ContextImpl;", &[])?;
    let a = Android { machine: env.machine(), context: env.keep(context) };
    until_ready(env, context)?;
    let name = SocketAddr::from_abstract_name("osmund-agent").map_err(|e| e.to_string())?;
    let l = UnixListener::bind_addr(&name).map_err(|e| e.to_string())?;
    let system = env.of("android/os/ServiceManager", "getService", "(Ljava/lang/String;)Landroid/os/IBinder;", &[env.string("activity").into()])?;
    let system = Android { context: env.keep(system), ..a };
    std::thread::spawn(move || stay_with(system));
    std::thread::spawn(move || requests(a, l));
    say("ready");
    env.of("android/os/Looper", "loop", "()V", &[]).map(drop)
}

/// The one method of the class that loads this library.
#[no_mangle]
pub extern "C" fn Java_uk_osmund_Agent_run(env: Env, _class: Object) {
    if let Err(e) = start(env) {
        say(format!("stopped: {e}"));
    }
    std::process::exit(1);
}

/// Connects to the phone's window service.
pub fn window() -> std::io::Result<UnixStream> {
    UnixStream::connect("/dev/osmund-window")
}
