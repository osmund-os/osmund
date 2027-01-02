//! `osmund-hub-link`: the AI Hub's threads for a paired phone, over Tailscale.
//! What it says, who it lets in and why: ai/docs/HUB-LINK.md.

mod changes;
mod guard;
mod hidden;
mod hub;
mod ops;
mod own;
mod patch;
mod serve;
mod settings;
mod wall;

use std::process::{Command, ExitCode};

use osmund_ai_core::link::Level;
use osmund_headless::{dev, link as tailnet};
use serde_json::json;
use settings::Settings;

const UNIT: &str = "osmund-hub-link.service";
const USAGE: &str = "osmund-hub-link: the AI Hub on a paired phone, over Tailscale. Off until you turn it on.

  osmund-hub-link on | off | state            for every phone at once
  osmund-hub-link status [--json]             what is on, and what each phone may do
  osmund-hub-link phone ID on | off           this phone (ID or name: obuntu-phone devices)
  osmund-hub-link phone ID level read | sandbox
                                              the most its threads may do: answer only, or change a
                                              private copy, which you apply or don't
  osmund-hub-link phone ID add | drop FOLDER  a project it may use, with everything inside it
  osmund-hub-link phone ID no-project | answer  on | off
                                              threads without a project; answer \"needs you\"
  osmund-hub-link phone ID device NAME        its Tailscale device (set by itself when it is paired)
  osmund-hub-link log [--json]                what phones did, newest last

Pair and remove phones in Super+Space, Connect, Phone companion, or with obuntu-phone.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // The hub's own, and not for people; the sandbox starts the last one in itself
    let own = match args.first().map(String::as_str) {
        Some("box") => Some(wall::run(&args[1..])),
        Some("copy") => Some(Ok(match changes::run(&args[1..]) {
            Ok(v) => {
                println!("{v}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                println!("{}", json!({ "error": e }));
                ExitCode::FAILURE
            }
        })),
        Some("dev-inside") => Some(dev::run_inside(&args[1..])),
        _ => None,
    };
    if let Some(done) = own {
        return done.unwrap_or_else(|e| {
            eprintln!("{e}");
            ExitCode::FAILURE
        });
    }
    let words: Vec<&str> = args.iter().map(String::as_str).filter(|a| *a != "--json").collect();
    let done = match words[..] {
        ["serve"] => serve::serve(),
        ["allowed"] => return if serve::allowed() { ExitCode::SUCCESS } else { ExitCode::FAILURE },
        ["on"] => turn(true),
        ["off"] => turn(false),
        ["state"] => {
            println!("{}", if Settings::load().enabled { "on" } else { "off" });
            Ok(())
        }
        ["status"] => status(words.len() != args.len()),
        ["log"] => log(words.len() != args.len()),
        ["phone", id, ref what @ ..] => phone(id, what),
        ["--help" | "-h" | "help"] => {
            println!("{USAGE}");
            Ok(())
        }
        _ => Err(USAGE.into()),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn change<T>(f: impl FnOnce(&mut Settings) -> T) -> Result<T, String> {
    Settings::change(f).map_err(|e| format!("couldn't save the settings: {e}"))
}

fn turn(on: bool) -> Result<(), String> {
    if on && !settings::companion_on() {
        return Err("Turn the phone companion on first: it is what pairs your phone.".into());
    }
    change(|s| s.enabled = on)?;
    if std::env::var("OSMUND_HUB_LINK_NO_SYSTEMD").is_ok_and(|v| v == "1") {
        return Ok(());
    }
    let verb = if on { "enable" } else { "disable" };
    match Command::new("systemctl").args(["--user", verb, "--now", "--quiet", UNIT]).status() {
        Ok(s) if s.success() => Ok(()),
        _ => Err(format!("Saved, but the service didn't follow: systemctl --user status {UNIT}")),
    }
}

/// The phone with this id, or the only one with this name.
fn find(who: &str) -> Result<settings::Paired, String> {
    let all = settings::paired();
    let mut hits = all.iter().filter(|d| d.id == who || d.name == who);
    match (hits.next(), hits.next()) {
        (Some(d), None) => Ok(d.clone()),
        (Some(_), Some(_)) => Err(format!("More than one phone is called {who}. Use its id.")),
        _ => Err("There is no such phone. Pair it in Phone companion first.".into()),
    }
}

fn phone(who: &str, what: &[&str]) -> Result<(), String> {
    let d = find(who)?;
    let switch = |w: &str| match w {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err(USAGE.to_string()),
    };
    match *what {
        [v @ ("on" | "off")] => {
            let known = Settings::load().phones.get(&d.id).is_some_and(|p| !p.node.is_empty());
            if v == "on" && !known {
                return Err(format!("Say which Tailscale device it is first: osmund-hub-link phone {} device NAME", d.id));
            }
            change(|s| s.phones.entry(d.id).or_default().on = v == "on")
        }
        ["level", l] => {
            let level = Level::parse(l).filter(|l| *l < Level::Direct).ok_or(USAGE)?;
            change(|s| s.phones.entry(d.id).or_default().permissions.level = level)
        }
        ["add", folder] => {
            use std::os::unix::fs::MetadataExt;
            let uid = std::fs::metadata("/proc/self").map_err(|e| e.to_string())?.uid();
            // The same folders `dev share` takes, for the same reasons
            let real = dev::check_folder(folder.as_ref(), &settings::home(), uid)?.display().to_string();
            change(|s| {
                let list = &mut s.phones.entry(d.id).or_default().permissions.projects;
                if !list.contains(&real) {
                    list.push(real);
                }
            })
        }
        ["drop", folder] => {
            let gone = change(|s| {
                let list = &mut s.phones.entry(d.id).or_default().permissions.projects;
                let n = list.len();
                list.retain(|p| p != folder);
                list.len() < n
            })?;
            if gone { Ok(()) } else { Err("That folder isn't in its list.".into()) }
        }
        [which @ ("no-project" | "answer"), v] => {
            let v = switch(v)?;
            change(|s| {
                let p = &mut s.phones.entry(d.id).or_default().permissions;
                *match which {
                    "no-project" => &mut p.no_project,
                    _ => &mut p.answer,
                } = v;
            })
        }
        ["device", name] => {
            let (_, all) = tailnet::devices()?;
            let t = all.iter().find(|t| t.name.eq_ignore_ascii_case(name)).ok_or_else(|| {
                let names: Vec<_> = all.iter().map(|t| t.name.as_str()).collect();
                format!("None of your own Tailscale devices is called {name}. You have: {}", names.join(", "))
            })?;
            change(|s| {
                let p = s.phones.entry(d.id).or_default();
                (p.node, p.node_name) = (t.id.clone(), t.name.clone());
            })
        }
        _ => Err(USAGE.into()),
    }
}

fn status(as_json: bool) -> Result<(), String> {
    let s = Settings::load();
    let phones: Vec<_> = settings::paired()
        .into_iter()
        .map(|d| {
            let p = s.phones.get(&d.id).cloned().unwrap_or_default();
            json!({"id": d.id, "name": d.name, "on": p.on, "device": p.node_name, "last_seen": p.last_seen,
                   "level": p.permissions.level, "projects": p.permissions.projects, "no_project": p.permissions.no_project,
                   "answer": p.permissions.answer})
        })
        .collect();
    if as_json {
        println!("{}", json!({"enabled": s.enabled, "companion": settings::companion_on(), "phones": phones}));
        return Ok(());
    }
    println!("AI Hub on your phone: {}", if s.enabled { "on" } else { "off" });
    for p in phones {
        let t = |k: &str| p[k].as_str().unwrap_or("").to_string();
        println!("{}  {}  {}", t("id"), t("name"), if p["on"] == true { "on" } else { "off" });
        let yes = |k: &str| if p[k] == true { "yes" } else { "no" };
        println!("  level {}, threads without a project {}, answers {}",
                 t("level"), yes("no_project"), yes("answer"));
        for f in p["projects"].as_array().into_iter().flatten().filter_map(|f| f.as_str()) {
            println!("  {f}");
        }
    }
    Ok(())
}

fn log(as_json: bool) -> Result<(), String> {
    let rows = guard::read_log(200);
    if as_json {
        println!("{}", json!(rows));
        return Ok(());
    }
    for r in rows {
        let t = |k: &str| r[k].as_str().unwrap_or("").to_string();
        println!("{}  {}  {} {}  {}", r["ts"], t("name"), t("op"), t("thread"), t("result"));
    }
    Ok(())
}
