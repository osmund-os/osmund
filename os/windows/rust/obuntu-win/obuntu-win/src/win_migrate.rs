//! `osmund-win migrate-names`: moves an existing install off the previous product name.
//!
//! Order matters. The sign-in shell is changed only when the new program is on disk, the old value
//! is saved first for `--undo`, and no program or folder is removed here.

use crate::{win_native, win_ops, win_update};
use obuntu_win_core::brand_migrate::{merge_folder, renamed_shell_command, MergeReport, STATE_SKIP};
use obuntu_win_core::theme::{
    canonical_state_root, default_program_data_root, legacy_program_data_root, legacy_state_root,
};
use std::path::{Path, PathBuf};

const WINLOGON: &str = r"HKCU\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon";
const RUN: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
const OLD_WATCHDOG: &str = "ObuntuWinShellWatchdog";
const OLD_LIVE_PATCH: &str = "ObuntuWinLivePatchTask";

fn backup_root() -> PathBuf {
    canonical_state_root().join("backup").join("previous-name")
}

fn saved_startup() -> PathBuf {
    backup_root().join("startup.json")
}

pub fn migrate_names(dry_run: bool) -> Result<(), String> {
    let bin = canonical_state_root().join("bin");
    let shell = bin.join("osmund-win-shell.exe");
    if !shell.is_file() {
        return Err(format!("{} is not installed yet, so nothing was changed", shell.display()));
    }
    let mut problems = Vec::new();
    report("Your app data", merge_folder(
        &legacy_state_root(), &canonical_state_root(), &backup_root().join("app-data"), STATE_SKIP, dry_run,
    ), &mut problems);
    report("Shared data", merge_folder(
        &legacy_program_data_root(), &default_program_data_root(), &backup_root().join("shared-data"), &["old-bins"], dry_run,
    ), &mut problems);
    migrate_startup(&shell, dry_run)?;
    migrate_tasks(&shell, dry_run, &mut problems);
    if problems.is_empty() {
        Ok(())
    } else {
        Err(format!("finished with problems; run it again to retry:\n  {}", problems.join("\n  ")))
    }
}

fn report(what: &str, r: MergeReport, problems: &mut Vec<String>) {
    if r.nothing_to_do {
        println!("[migrate] {what}: nothing to do");
    } else {
        println!(
            "[migrate] {what}: {} copied, {} already the same, {} older versions kept in the backup",
            r.copied, r.identical, r.kept_in_backup
        );
    }
    problems.extend(r.errors);
}

fn migrate_startup(shell: &Path, dry_run: bool) -> Result<(), String> {
    let old_shell = win_ops::reg_query_sz(WINLOGON, "Shell");
    let old_run = win_ops::reg_query_sz(RUN, "ObuntuWinShell");
    let new_shell = old_shell.as_deref().and_then(|v| renamed_shell_command(v, shell));
    let new_run = old_run.as_deref().and_then(|v| renamed_shell_command(v, shell));
    if new_shell.is_none() && new_run.is_none() {
        println!("[migrate] Sign-in: nothing to do");
        return Ok(());
    }
    if dry_run {
        println!("[dry-run] [migrate] Would set sign-in to {:?}", new_shell.or(new_run));
        return Ok(());
    }
    let saved = serde_json::json!({ "shell": old_shell, "run": old_run }).to_string();
    std::fs::create_dir_all(backup_root())
        .and_then(|()| std::fs::write(saved_startup(), saved))
        .map_err(|e| format!("could not save the current sign-in setting, so it was not changed: {e}"))?;
    if let Some(v) = new_shell {
        win_ops::reg_set_sz(WINLOGON, "Shell", &v)?;
        if win_ops::reg_query_sz(WINLOGON, "Shell").as_deref() != Some(v.as_str()) {
            undo_names()?;
            return Err("the new sign-in setting did not stick, so the old one was put back".into());
        }
    }
    if let Some(v) = new_run {
        win_ops::reg_set_sz(RUN, "OSmundShell", &v)?;
        win_ops::reg_delete_value(RUN, "ObuntuWinShell");
    }
    println!("[migrate] Sign-in now starts {}", shell.display());
    Ok(())
}

/// The new task has to exist before the old one goes.
fn migrate_tasks(shell: &Path, dry_run: bool, problems: &mut Vec<String>) {
    for (old, new) in [(OLD_WATCHDOG, "OSmundShellWatchdog"), (OLD_LIVE_PATCH, "OSmundLivePatchTask")] {
        if !win_native::scheduled_task_exists_native(old) {
            continue;
        }
        if dry_run {
            println!("[dry-run] [migrate] Would replace scheduled task {old} with {new}");
            continue;
        }
        if old == OLD_WATCHDOG {
            let user = std::env::var("USERNAME").unwrap_or_else(|_| "SYSTEM".into());
            let xml = obuntu_win_core::boot_greeter::build_watchdog_task_xml(
                &user, &shell.display().to_string(), "--supervisor", false,
            );
            win_native::register_scheduled_task_xml(new, &xml);
        } else if let Err(e) = win_update::install_live_patch_task(false) {
            problems.push(e);
        }
        if win_native::scheduled_task_exists_native(new) {
            win_native::delete_scheduled_task_native(old);
            println!("[migrate] Scheduled task {old} is now {new}");
        } else {
            problems.push(format!("scheduled task {new} was not created; {old} was left in place"));
        }
    }
}

/// Puts the saved sign-in setting back.
pub fn undo_names() -> Result<(), String> {
    let raw = std::fs::read_to_string(saved_startup())
        .map_err(|e| format!("no saved sign-in setting at {}: {e}", saved_startup().display()))?;
    let v: serde_json::Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    if let Some(shell) = v["shell"].as_str() {
        win_ops::reg_set_sz(WINLOGON, "Shell", shell)?;
    }
    if let Some(run) = v["run"].as_str() {
        win_ops::reg_set_sz(RUN, "ObuntuWinShell", run)?;
        win_ops::reg_delete_value(RUN, "OSmundShell");
    }
    println!("[migrate] The previous sign-in setting is back.");
    Ok(())
}
