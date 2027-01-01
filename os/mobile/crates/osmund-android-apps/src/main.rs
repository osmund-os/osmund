//! osmund-android-apps, which the shell knows as /usr/lib/osmund/android-apps.

use osmund_android_apps::serve_files::Server;
use osmund_android_apps::share::Rules;
use osmund_android_apps::{apk, sign};
use osmund_android_sandbox::sys;
use serde_json::{json, Value};
use std::io::BufRead;
use std::path::Path;

const USAGE: &str = "Usage:
  android-apps ask                       one request as JSON on standard input, see ANDROID-APPS-API.md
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

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let r = match args[..] {
        ["files", rules, at, base] if base.parse::<u32>().is_ok() => {
            files(rules, at, base.parse().expect("just checked"))
        }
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
