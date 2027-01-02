//! osmund-android-apps, which the shell knows as /usr/lib/osmund/android-apps.

use osmund_android_apps::android::Boxed;
use osmund_android_apps::network::{self, Allowed};
use osmund_android_apps::serve_files::Server;
use osmund_android_apps::service::{Places, Service};
use osmund_android_apps::share::Rules;
use osmund_android_apps::{apk, sign};
use osmund_android_sandbox::sys;
use serde_json::{json, Value};
use std::io::{BufRead, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

const USAGE: &str = "Usage:
  android-apps ask                       one request as JSON on standard input, see ANDROID-APPS-API.md
  android-apps start PACKAGE             opens an app
  android-apps warm|freeze|thaw          manages the warm Android container
  android-apps serve                     the service behind both, as root
  android-apps files RULES AT BASE       the file server alone: each line on standard input reads RULES again";

fn rules(path: &str) -> Rules {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    Rules::from_json(&serde_json::from_str(&text).unwrap_or(Value::Null))
}

fn files(path: &str, at: &str, base: u32) -> std::io::Result<()> {
    let fuse = std::fs::File::options()
        .read(true)
        .write(true)
        .open("/dev/fuse")?;
    let tree = sys::mount_files(&fuse)?;
    sys::attach(&tree, Path::new(at))?;
    let server = Server::new(fuse, base, rules(path));
    for _ in 0..4 {
        let s = server.clone();
        std::thread::spawn(move || s.run());
    }
    println!("ready");
    for _ in std::io::stdin().lock().lines() {
        server.change(rules(path));
        println!("changed");
    }
    Ok(())
}

fn print_answer(q: &str) -> std::io::Result<()> {
    let a = ask(q).unwrap_or_else(|_| json!({"ok": false, "error": "android-not-ready", "message": "The service for Android apps is not running."}).to_string());
    println!("{}", a.trim());
    if a.contains("\"ok\":true") {
        Ok(())
    } else {
        std::process::exit(1)
    }
}

const DOOR: &str = "/run/osmund-android/apps.sock";

fn ask(q: &str) -> std::io::Result<String> {
    let mut s = UnixStream::connect(DOOR)?;
    s.write_all(format!("{}\n", q.replace('\n', " ")).as_bytes())?;
    let mut line = String::new();
    std::io::BufReader::new(s).read_line(&mut line)?;
    Ok(line)
}

/// One setting, which the service file gives.
fn setting(name: &str, or: &str) -> PathBuf {
    std::env::var_os(name).unwrap_or(or.into()).into()
}

/// Runs as root, started by the system. Keeps the file server and Android, and answers requests from root and
/// from the phone's owner.
fn serve() -> std::result::Result<(), String> {
    let words = |e: std::io::Error| e.to_string();
    let run = Path::new("/run/osmund-android");
    std::fs::create_dir_all(run.join("files")).map_err(words)?;
    let (home, state) = (
        setting("OSMUND_HOME", "/root"),
        setting("OSMUND_ANDROID", "/var/lib/osmund/android"),
    );
    let base = osmund_android_sandbox::policy::DEFAULT_ID_BASE;
    let fuse = std::fs::File::options()
        .read(true)
        .write(true)
        .open("/dev/fuse")
        .map_err(words)?;
    let at = run.join("files");
    // Left by one that ended badly
    let _ = std::process::Command::new("umount")
        .arg("-l")
        .arg(&at)
        .stderr(std::process::Stdio::null())
        .status();
    sys::attach(&sys::mount_files(&fuse).map_err(words)?, &at).map_err(words)?;
    let files = Server::new(fuse, base, Rules::default());
    for _ in 0..4 {
        let f = files.clone();
        std::thread::spawn(move || f.run());
    }
    let allowed = Allowed::default();
    let a = allowed.clone();
    std::thread::spawn(move || network::names(a));
    let first = setting(
        "OSMUND_ANDROID_FIRST",
        "/osmund/osmund-guest init second_stage",
    );
    let android = Boxed {
        tool: setting(
            "OSMUND_ANDROID_TOOL",
            "/usr/local/bin/osmund-android-sandbox",
        ),
        image: state.join("image"),
        data: state.join("data"),
        window: run.join("window"),
        files: at,
        first: first
            .to_string_lossy()
            .split_whitespace()
            .map(Into::into)
            .collect(),
        running: Mutex::default(),
        booted: AtomicBool::new(false),
        base,
        allowed: allowed.clone(),
    };
    let told = setting("XDG_RUNTIME_DIR", "/run/osmund-phone").join("osmund-android.json");
    let places = Places {
        desktop: setting("OSMUND_DESKTOP_FILES", "/usr/local/share/applications"),
        state,
        home: home.clone(),
        told,
    };
    let s = Service::new(
        places,
        Arc::new(android),
        Box::new(move |r| files.change(r)),
    )
    .map_err(|e| e.message)?;

    let idle_secs: u64 = std::env::var("OSMUND_ANDROID_IDLE_FREEZE_SECS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(30);
    s.set_idle_freeze(if idle_secs == 0 {
        None
    } else {
        Some(std::time::Duration::from_secs(idle_secs))
    });

    let warm_enabled = std::env::var("OSMUND_ANDROID_WARM")
        .map(|v| !matches!(v.as_str(), "0" | "false" | "no" | "off"))
        .unwrap_or(true);
    if warm_enabled {
        let delay_secs: u64 = std::env::var("OSMUND_ANDROID_WARM_DELAY_SECS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(5);
        let warm = s.clone();
        std::thread::spawn(move || {
            if delay_secs > 0 {
                std::thread::sleep(std::time::Duration::from_secs(delay_secs));
            }
            if let Err(e) = warm.warm_up() {
                eprintln!("android-apps: warm-boot failed: {}", e.message);
            }
        });
    }

    // Which windows are open is for the phone's session to say, and it writes it down
    let (me, list) = (
        s.clone(),
        setting("XDG_RUNTIME_DIR", "/run/osmund-phone").join("apps.json"),
    );
    let mut beat = 0u64;
    std::thread::spawn(move || loop {
        let open: Value = std::fs::read(&list)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let all = open["apps"].as_array().into_iter().flatten();
        let ours = all.filter_map(|a| {
            Some((
                a["app"].as_str()?.strip_prefix("android.")?.to_string(),
                a["id"].as_u64()? as u32,
            ))
        });
        me.windows(ours.collect());
        me.maybe_freeze_idle();
        beat += 1;
        if beat.is_multiple_of(10) {
            me.look_after();
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    });
    let _ = std::fs::remove_file(DOOR);
    let l = UnixListener::bind(DOOR).map_err(words)?;
    std::fs::set_permissions(DOOR, std::os::unix::fs::PermissionsExt::from_mode(0o666))
        .map_err(words)?;
    let owner = std::os::unix::fs::MetadataExt::uid(&home.metadata().map_err(words)?);
    println!("ready");
    for c in l.incoming().flatten() {
        if !sys::peer_user(&c).is_ok_and(|u| u == 0 || u == owner) {
            continue;
        }
        let s = s.clone();
        std::thread::spawn(move || {
            let mut line = String::new();
            let read = std::io::BufReader::new(&c)
                .take(1 << 20)
                .read_line(&mut line);
            if read.is_ok_and(|n| n > 0) {
                let a = s.ask(&serde_json::from_str(&line).unwrap_or(Value::Null));
                let _ = (&c).write_all(format!("{a}\n").as_bytes());
            }
        });
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let r = match args[..] {
        ["files", rules, at, base] if base.parse::<u32>().is_ok() => {
            files(rules, at, base.parse().expect("just checked"))
        }
        ["serve"] => serve().map_err(std::io::Error::other),
        ["ask"] => {
            let mut q = String::new();
            let _ = std::io::stdin().lock().read_line(&mut q);
            print_answer(&q)
        }
        // For `.desktop` files
        ["start", package] => {
            print_answer(&json!({"cmd": "start", "package": package}).to_string())
        }
        ["warm"] => print_answer(&json!({"cmd": "android-warm"}).to_string()),
        ["freeze"] => print_answer(&json!({"cmd": "android-freeze"}).to_string()),
        ["thaw"] => print_answer(&json!({"cmd": "android-thaw"}).to_string()),
        ["inspect", path] => {
            let work = std::env::temp_dir().join(format!("osmund-apk-{}", std::process::id()));
            let a = apk::inspect(Path::new(path), &work);
            let _ = std::fs::remove_dir_all(&work);
            match a {
                Ok(a) => println!(
                    "{}",
                    json!({"package": a.package, "name": a.name, "version": a.version, "code": a.version_code, "signer": a.signer.sha256,
                        "by": a.signer.name, "min": a.min_android, "target": a.target_android, "native": a.native, "google": a.needs_google,
                        "permissions": a.permissions, "why_not": a.why_not, "warnings": a.warnings, "icon": a.icon.map(|i| sign::hex(&i[..8.min(i.len())]))})
                ),
                Err(e) => println!(
                    "{}",
                    json!({"ok": false, "error": e.error, "message": e.message})
                ),
            }
            Ok(())
        }
        _ => {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    };
    if let Err(e) = r {
        eprintln!("android-apps: {e}");
        std::process::exit(1);
    }
}
