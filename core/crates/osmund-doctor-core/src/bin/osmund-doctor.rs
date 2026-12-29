//! `osmund-doctor`: lightweight, zero-dependency cross-OS CLI for OSmund Doctor.

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use osmund_core::OsKind;
use osmund_doctor_core::json::{JsonObject, JsonValue};
use osmund_doctor_core::migrate::{migrate_from_obuntu, MigrationOptions};
use osmund_doctor_core::redact::redact_text;
use osmund_doctor_core::store::{DoctorPaths, ProblemStore};
use osmund_doctor_core::webhook::{
    build_webhook_payload, sign_webhook_body, WebhookEventKind,
};

const USAGE: &str = "\
osmund-doctor — cross-OS diagnostics, PII redaction, playbooks, and obuntu-doctor state migration
Usage:
  osmund-doctor --version
  osmund-doctor status [--json]
  osmund-doctor migrate [--dry-run] [--to-root DIR] [--json]
  osmund-doctor redact <TEXT>
  osmund-doctor webhook-test [--id ID] [--os linux|windows|headless] [--secret SECRET]";

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }

    match args[0].as_str() {
        "-V" | "--version" | "version" => {
            println!("osmund-doctor {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        "status" => cmd_status(&args[1..]),
        "migrate" => cmd_migrate(&args[1..]),
        "redact" => {
            let input = args[1..].join(" ");
            println!("{}", redact_text(&input));
            ExitCode::SUCCESS
        }
        "webhook-test" => cmd_webhook_test(&args[1..]),
        other => {
            eprintln!("osmund-doctor: unknown command '{other}'\n\n{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn cmd_status(args: &[String]) -> ExitCode {
    let as_json = args.iter().any(|a| a == "--json");
    let paths = DoctorPaths::osmund_default();
    let store = ProblemStore::new(paths.clone());
    let cfg = store.load_config();
    let problems = store.all();
    let legacy = DoctorPaths::legacy_obuntu_default();
    let legacy_present = legacy.problems_file().is_file() || legacy.router_seen_file.is_file();

    if as_json {
        let mut obj = JsonObject::new();
        obj.insert("enabled", JsonValue::Bool(cfg.enabled));
        obj.insert("notify", JsonValue::Bool(cfg.notify));
        obj.insert("keep_days", JsonValue::Int(cfg.keep_days));
        obj.insert("problems_count", JsonValue::from(problems.len()));
        obj.insert(
            "state_dir",
            JsonValue::from(paths.state_dir.to_string_lossy().into_owned()),
        );
        obj.insert("legacy_obuntu_state_detected", JsonValue::Bool(legacy_present));
        println!("{}", JsonValue::Object(obj).to_pretty_string(2));
    } else {
        println!("OSmund Doctor status:");
        println!("  enabled: {}", cfg.enabled);
        println!("  problems tracked: {}", problems.len());
        println!("  state dir: {}", paths.state_dir.display());
        println!("  legacy obuntu-doctor state detected: {legacy_present}");
    }
    ExitCode::SUCCESS
}

fn cmd_migrate(args: &[String]) -> ExitCode {
    let mut dry_run = false;
    let mut as_json = false;
    let mut to_root: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--dry-run" => dry_run = true,
            "--json" => as_json = true,
            "--to-root" => {
                i += 1;
                if let Some(val) = args.get(i) {
                    to_root = Some(PathBuf::from(val));
                } else {
                    eprintln!("osmund-doctor migrate: --to-root requires a path");
                    return ExitCode::from(2);
                }
            }
            other => {
                eprintln!("osmund-doctor migrate: unknown flag '{other}'");
                return ExitCode::from(2);
            }
        }
        i += 1;
    }

    let source = DoctorPaths::legacy_obuntu_default();
    let dest = match to_root {
        Some(root) => DoctorPaths::under(&root),
        None => DoctorPaths::osmund_default(),
    };
    let opts = MigrationOptions {
        dry_run,
        ..Default::default()
    };

    match migrate_from_obuntu(&source, &dest, &opts) {
        Ok(report) => {
            if as_json {
                println!("{}", report.to_json().to_pretty_string(2));
            } else {
                println!(
                    "Migration {} (source untouched: {}):",
                    if dry_run { "dry-run" } else { "complete" },
                    report.source_untouched
                );
                println!(
                    "  problems: {} found ({} added, {} merged)",
                    report.source_problems_found, report.problems_added, report.problems_merged
                );
                println!(
                    "  router-seen: {} found ({} added, {} merged)",
                    report.source_router_seen_found,
                    report.router_seen_added,
                    report.router_seen_merged
                );
                println!("  drafts copied: {}", report.drafts_copied);
                println!("  config migrated: {}", report.config_migrated);
                println!("  hooks migrated: {}", report.hooks_migrated);
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("osmund-doctor migrate error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn cmd_webhook_test(args: &[String]) -> ExitCode {
    let mut id = "hook-test".to_string();
    let mut os = if cfg!(windows) {
        OsKind::Windows
    } else {
        OsKind::Linux
    };
    let mut secret: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--id" => {
                i += 1;
                if let Some(v) = args.get(i) {
                    id = v.clone();
                }
            }
            "--os" => {
                i += 1;
                if let Some(v) = args.get(i) {
                    os = match v.to_ascii_lowercase().as_str() {
                        "linux" => OsKind::Linux,
                        "windows" => OsKind::Windows,
                        "headless" => OsKind::Headless,
                        other => {
                            eprintln!("unknown --os '{other}'");
                            return ExitCode::from(2);
                        }
                    };
                }
            }
            "--secret" => {
                i += 1;
                if let Some(v) = args.get(i) {
                    secret = Some(v.clone());
                }
            }
            _ => {}
        }
        i += 1;
    }

    let mut prob = JsonObject::new();
    prob.insert("id", JsonValue::from(id));
    prob.insert("kind", JsonValue::from("crash"));
    prob.insert("count", JsonValue::Int(1));
    prob.insert("origin", JsonValue::from("osmund"));

    let payload = build_webhook_payload(&prob, WebhookEventKind::ProblemTest, os, None);
    let compact = payload.to_compact_string();
    println!("{compact}");
    if let Some(sec) = secret {
        println!(
            "X-OSmund-Doctor-Signature: {}",
            sign_webhook_body(&sec, compact.as_bytes())
        );
    }
    ExitCode::SUCCESS
}
