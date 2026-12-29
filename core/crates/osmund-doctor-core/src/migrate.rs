//! Seamless, strictly non-destructive, idempotent state migration from `obuntu-doctor`
//! to `osmund-doctor`.
//!
//! Safety guarantees:
//! - Source files under `~/.local/state/obuntu/` and `~/.config/obuntu/` are opened **read-only**
//!   and NEVER modified, truncated, moved, or deleted — live `obuntu-doctor` schedules,
//!   systemd units, `problems.json`, and `doctor-router-seen.json` remain 100% intact.
//! - Refuses to run if source and destination resolve to the same directory/file.
//! - Incremental & merge-safe: re-running migration merges newly arrived `obuntu-doctor`
//!   crashes and router-seen entries into `osmund-doctor` without overwriting newer OSmund state.

use std::fs;
use std::path::PathBuf;

use crate::json::{parse_json, JsonObject, JsonValue};
use crate::store::{
    atomic_write, create_private_dir_all, empty_store_doc, now_unix_f64, DoctorPaths,
};

#[derive(Debug, Clone)]
pub struct MigrationOptions {
    /// Inspect and compute exact migration counts without writing any destination files.
    pub dry_run: bool,
    /// Copy `drafts/*` files if not already present in destination.
    pub migrate_drafts: bool,
    /// Copy `doctor.json` config if not already present in destination.
    pub migrate_config: bool,
    /// Copy `doctor-hooks.json` if not already present in destination.
    pub migrate_hooks: bool,
}

impl Default for MigrationOptions {
    fn default() -> Self {
        Self {
            dry_run: false,
            migrate_drafts: true,
            migrate_config: true,
            migrate_hooks: true,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MigrationReport {
    pub dry_run: bool,
    pub source_untouched: bool,
    pub source_problems_found: usize,
    pub problems_added: usize,
    pub problems_merged: usize,
    pub meta_keys_added: usize,
    pub source_router_seen_found: usize,
    pub router_seen_added: usize,
    pub router_seen_merged: usize,
    pub drafts_copied: usize,
    pub config_migrated: bool,
    pub hooks_migrated: bool,
    pub warnings: Vec<String>,
}

impl MigrationReport {
    pub fn to_json(&self) -> JsonValue {
        let mut o = JsonObject::new();
        o.insert("dry_run", JsonValue::Bool(self.dry_run));
        o.insert("source_untouched", JsonValue::Bool(self.source_untouched));
        o.insert("source_problems_found", JsonValue::from(self.source_problems_found));
        o.insert("problems_added", JsonValue::from(self.problems_added));
        o.insert("problems_merged", JsonValue::from(self.problems_merged));
        o.insert("meta_keys_added", JsonValue::from(self.meta_keys_added));
        o.insert(
            "source_router_seen_found",
            JsonValue::from(self.source_router_seen_found),
        );
        o.insert("router_seen_added", JsonValue::from(self.router_seen_added));
        o.insert("router_seen_merged", JsonValue::from(self.router_seen_merged));
        o.insert("drafts_copied", JsonValue::from(self.drafts_copied));
        o.insert("config_migrated", JsonValue::Bool(self.config_migrated));
        o.insert("hooks_migrated", JsonValue::Bool(self.hooks_migrated));
        o.insert(
            "warnings",
            JsonValue::Array(
                self.warnings
                    .iter()
                    .map(|w| JsonValue::Str(w.clone()))
                    .collect(),
            ),
        );
        JsonValue::Object(o)
    }
}

/// Migrate `obuntu-doctor` crash history, router-seen state, drafts, config, and hooks
/// into `osmund-doctor` without ever modifying or deleting any source file.
pub fn migrate_from_obuntu(
    source: &DoctorPaths,
    dest: &DoctorPaths,
    options: &MigrationOptions,
) -> Result<MigrationReport, String> {
    guard_distinct_paths(source, dest)?;

    let mut report = MigrationReport {
        dry_run: options.dry_run,
        source_untouched: true,
        ..Default::default()
    };

    // 1. Migrate problems.json (lossless merge of problems + meta)
    let src_problems_path = source.problems_file();
    if src_problems_path.is_file() {
        let src_text = fs::read_to_string(&src_problems_path)
            .map_err(|e| format!("failed to read {}: {e}", src_problems_path.display()))?;
        let src_doc = match parse_json(&src_text) {
            Ok(JsonValue::Object(obj)) => obj,
            Ok(_) => {
                return Err(format!(
                    "{} is not a JSON object",
                    src_problems_path.display()
                ));
            }
            Err(e) => {
                return Err(format!(
                    "failed to parse {}: {e}",
                    src_problems_path.display()
                ));
            }
        };

        let mut dst_doc = read_json_object_or_default(&dest.problems_file(), empty_store_doc);
        if !matches!(dst_doc.get("problems"), Some(JsonValue::Object(_))) {
            dst_doc.insert("problems", JsonValue::Object(JsonObject::new()));
        }
        if !matches!(dst_doc.get("meta"), Some(JsonValue::Object(_))) {
            dst_doc.insert("meta", JsonValue::Object(JsonObject::new()));
        }

        if let Some(src_probs) = src_doc.get_object("problems") {
            report.source_problems_found = src_probs.len();
            if let Some(JsonValue::Object(dst_probs)) = dst_doc.get_mut("problems") {
                for (pid, src_val) in src_probs.iter() {
                    let Some(src_prob) = src_val.as_object() else {
                        continue;
                    };
                    if let Some(JsonValue::Object(existing)) = dst_probs.get_mut(pid) {
                        merge_problem_record(existing, src_prob);
                        report.problems_merged += 1;
                    } else {
                        dst_probs.insert(pid.to_string(), JsonValue::Object(src_prob.clone()));
                        report.problems_added += 1;
                    }
                }
            }
        }

        if let Some(src_meta) = src_doc.get_object("meta") {
            if let Some(JsonValue::Object(dst_meta)) = dst_doc.get_mut("meta") {
                for (k, v) in src_meta.iter() {
                    if !dst_meta.contains_key(k) {
                        dst_meta.insert(k.to_string(), v.clone());
                        report.meta_keys_added += 1;
                    }
                }
            }
        }

        if !options.dry_run {
            atomic_write(
                &dest.problems_file(),
                &JsonValue::Object(dst_doc).to_compact_string(),
            )
            .map_err(|e| format!("failed to write migrated problems.json: {e}"))?;
        }
    }

    // 2. Migrate doctor-router-seen.json (lossless merge preserving all arbitrary keys)
    if source.router_seen_file.is_file() {
        let src_text = fs::read_to_string(&source.router_seen_file).map_err(|e| {
            format!("failed to read {}: {e}", source.router_seen_file.display())
        })?;
        let src_router = match parse_json(&src_text) {
            Ok(JsonValue::Object(obj)) => obj,
            Ok(_) => {
                return Err(format!(
                    "{} is not a JSON object",
                    source.router_seen_file.display()
                ));
            }
            Err(e) => {
                return Err(format!(
                    "failed to parse {}: {e}",
                    source.router_seen_file.display()
                ));
            }
        };

        report.source_router_seen_found = src_router.len();
        let mut dst_router =
            read_json_object_or_default(&dest.router_seen_file, JsonObject::new);

        for (pid, src_val) in src_router.iter() {
            if let Some(existing) = dst_router.get_mut(pid) {
                match (existing.as_object_mut(), src_val.as_object()) {
                    (Some(dst_entry), Some(src_entry)) => {
                        merge_router_seen_entry(dst_entry, src_entry);
                        report.router_seen_merged += 1;
                    }
                    _ => {
                        report.router_seen_merged += 1;
                    }
                }
            } else {
                dst_router.insert(pid.to_string(), src_val.clone());
                report.router_seen_added += 1;
            }
        }

        if !options.dry_run {
            atomic_write(
                &dest.router_seen_file,
                &(JsonValue::Object(dst_router).to_pretty_string(2) + "\n"),
            )
            .map_err(|e| format!("failed to write migrated doctor-router-seen.json: {e}"))?;
        }
    }

    // 3. Migrate drafts/* (copy missing drafts without overwriting newer OSmund edits)
    if options.migrate_drafts && source.drafts_dir().is_dir() {
        let entries = fs::read_dir(source.drafts_dir())
            .map_err(|e| format!("failed to read source drafts dir: {e}"))?;
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name() else {
                continue;
            };
            let target = dest.drafts_dir().join(name);
            if target.exists() {
                continue;
            }
            if !options.dry_run {
                create_private_dir_all(&dest.drafts_dir())
                    .map_err(|e| format!("failed to create dest drafts dir: {e}"))?;
                let content = fs::read_to_string(&path)
                    .map_err(|e| format!("failed to read draft {}: {e}", path.display()))?;
                atomic_write(&target, &content)
                    .map_err(|e| format!("failed to write draft {}: {e}", target.display()))?;
            }
            report.drafts_copied += 1;
        }
    }

    // 4. Migrate doctor.json config (only if destination doesn't exist yet)
    if options.migrate_config && source.config_file().is_file() && !dest.config_file().exists() {
        let text = fs::read_to_string(source.config_file())
            .map_err(|e| format!("failed to read source doctor.json: {e}"))?;
        parse_json(&text).map_err(|e| format!("invalid source doctor.json: {e}"))?;
        if !options.dry_run {
            atomic_write(&dest.config_file(), &text)
                .map_err(|e| format!("failed to write dest doctor.json: {e}"))?;
        }
        report.config_migrated = true;
    }

    // 5. Migrate doctor-hooks.json (only if destination doesn't exist yet; preserves secrets/URLs)
    if options.migrate_hooks && source.hooks_file.is_file() && !dest.hooks_file.exists() {
        let text = fs::read_to_string(&source.hooks_file)
            .map_err(|e| format!("failed to read source doctor-hooks.json: {e}"))?;
        parse_json(&text).map_err(|e| format!("invalid source doctor-hooks.json: {e}"))?;
        if !options.dry_run {
            atomic_write(&dest.hooks_file, &text)
                .map_err(|e| format!("failed to write dest doctor-hooks.json: {e}"))?;
        }
        report.hooks_migrated = true;
    }

    // 6. Write migration marker in destination state dir
    if !options.dry_run {
        let mut marker = JsonObject::new();
        marker.insert("migrated_from", JsonValue::from("obuntu-doctor"));
        marker.insert("migrated_at_unix", JsonValue::Float(now_unix_f64()));
        marker.insert(
            "source_state_dir",
            JsonValue::from(source.state_dir.to_string_lossy().into_owned()),
        );
        marker.insert("report", report.to_json());
        atomic_write(
            &dest.migration_marker_file(),
            &(JsonValue::Object(marker).to_pretty_string(2) + "\n"),
        )
        .map_err(|e| format!("failed to write migration.json marker: {e}"))?;
    }

    Ok(report)
}

fn guard_distinct_paths(src: &DoctorPaths, dst: &DoctorPaths) -> Result<(), String> {
    let pairs: [(&str, PathBuf, PathBuf); 4] = [
        ("state_dir", src.state_dir.clone(), dst.state_dir.clone()),
        (
            "router_seen_file",
            src.router_seen_file.clone(),
            dst.router_seen_file.clone(),
        ),
        ("config_dir", src.config_dir.clone(), dst.config_dir.clone()),
        ("hooks_file", src.hooks_file.clone(), dst.hooks_file.clone()),
    ];
    for (label, a, b) in pairs {
        let ca = fs::canonicalize(&a).unwrap_or(a);
        let cb = fs::canonicalize(&b).unwrap_or(b);
        if ca == cb {
            return Err(format!(
                "refusing migration: source and destination {label} point to the same path ({})",
                ca.display()
            ));
        }
    }
    Ok(())
}

fn read_json_object_or_default<F>(path: &std::path::Path, default_fn: F) -> JsonObject
where
    F: FnOnce() -> JsonObject,
{
    if let Ok(text) = fs::read_to_string(path) {
        if let Ok(JsonValue::Object(obj)) = parse_json(&text) {
            return obj;
        }
    }
    default_fn()
}

/// Merge a legacy `obuntu-doctor` problem record into an existing `osmund-doctor` record
/// without losing counts, earliest/latest timestamps, fixes, reports, or newer OSmund status.
fn merge_problem_record(dst: &mut JsonObject, src: &JsonObject) {
    let src_first = src.get_f64("first_seen").unwrap_or(f64::MAX);
    let dst_first = dst.get_f64("first_seen").unwrap_or(f64::MAX);
    if src_first < dst_first && src_first > 0.0 {
        dst.insert("first_seen", JsonValue::Float(src_first));
    }

    let src_last = src.get_f64("last_seen").unwrap_or(0.0);
    let dst_last = dst.get_f64("last_seen").unwrap_or(0.0);
    if src_last > dst_last {
        dst.insert("last_seen", JsonValue::Float(src_last));
    }

    let src_count = src.get_i64("count").unwrap_or(0);
    let dst_count = dst.get_i64("count").unwrap_or(0);
    if src_count > dst_count {
        dst.insert("count", JsonValue::Int(src_count));
    }

    // Preserve a handled status on destination; adopt handled status from source if dest is still "new".
    let dst_status = dst.get_str("status").unwrap_or("new");
    let src_status = src.get_str("status").unwrap_or("new");
    if dst_status == "new" && src_status != "new" {
        dst.insert("status", JsonValue::Str(src_status.to_string()));
    }

    // Union array fields without duplicating identical JSON items.
    for arr_key in ["fixes_applied", "reports"] {
        if let Some(src_arr) = src.get_array(arr_key) {
            let mut merged = dst
                .get_array(arr_key)
                .map(|a| a.to_vec())
                .unwrap_or_default();
            for item in src_arr {
                if !merged.contains(item) {
                    merged.push(item.clone());
                }
            }
            dst.insert(arr_key, JsonValue::Array(merged));
        }
    }

    // Fill any missing keys from source without clobbering destination values.
    for (k, v) in src.iter() {
        if !dst.contains_key(k) {
            dst.insert(k.to_string(), v.clone());
        }
    }
}

/// Merge a `doctor-router-seen.json` entry losslessly (preserving routing targets,
/// suppression reasons, resolutions, timestamps, and any custom keys).
fn merge_router_seen_entry(dst: &mut JsonObject, src: &JsonObject) {
    let src_count = src.get_i64("count").unwrap_or(0);
    let dst_count = dst.get_i64("count").unwrap_or(0);
    if src_count > dst_count {
        dst.insert("count", JsonValue::Int(src_count));
    }

    let src_last = src.get_f64("last_seen").unwrap_or(0.0);
    let dst_last = dst.get_f64("last_seen").unwrap_or(0.0);
    if src_last > dst_last {
        dst.insert("last_seen", JsonValue::Float(src_last));
    }

    // Preserve every key from source that isn't already set on destination.
    for (k, v) in src.iter() {
        if !dst.contains_key(k) {
            dst.insert(k.to_string(), v.clone());
        }
    }
}
