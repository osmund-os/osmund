//! Complete, testable cross-OS CLI engine for `osmund-doctor`.
//!
//! Provides 100% CLI parity with `obuntu-doctor` and `ProblemsSection.qml` / `QuickPanel.qml`
//! (`list`, `show`, `diagnose`, `fix`, `undo`, `report`, `forget`, `record`, `hook`, `status`,
//! `pause`, `resume`, `focus`, `migrate`, `probe`, `redact`, `--version`) while remaining
//! zero-dependency, `#![forbid(unsafe_code)]`, and fully injectable for unit tests.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use osmund_core::OsKind;

use crate::ai_fix::{compile_ai_fix_step, execute_ai_fix_with_rollback, AiFixStep, AppDataKind};
use crate::context::{
    ai_explain, ai_preview, build_context, parse_os_kind, AiAdvisor, CommandRunner,
    ContextBuildOptions, APT_HISTORY_PATH, OSMUND_RELEASE_PATH,
};
use crate::ingest::{event_from_notification, event_from_task, ingest_event, DoctorNotifier};
use crate::json::{JsonObject, JsonValue};
use crate::mcp::{DoctorMcpContext, DoctorMcpServer, McpEndpointHealthProbe};
use crate::migrate::{migrate_from_obuntu, MigrationOptions};
use crate::playbooks::{
    diagnose_advice, execute_plan, parse_snapshots, propose_playbooks, verify_plan,
    PlaybookContext, RepairPlan, UndoAction,
};
use crate::probes::{
    detect_host_os, HeadlessDaemonProbe, LinuxBootHealthProbe, LinuxSleepLidProbe,
    LinuxSystemdProbe, ProblemEvent, WindowsEventLogProbe,
};
use crate::redact::{redact_text, Redactor};
use crate::report::{
    developer_bundle, draft_issue, draft_upstream, reporting_allowed_system, upstream_target,
};
use crate::storage::{
    collect_open_paths_under, execute_cleanup, scan_cleanup_targets, CleanupOptions,
    LinuxStorageIoProbe,
};
use crate::store::{now_unix_f64, user_home_dir, DoctorPaths, ProblemStore};
use crate::webhook::{
    dispatch_hooks, format_diagnostics_json, test_hooks, HookTransport, HooksConfig,
    WebhookEndpoint, DEFAULT_MIN_REPEAT_DELTA, DEFAULT_MIN_REPEAT_SECONDS,
};

pub const CLI_USAGE: &str = "\
osmund-doctor — cross-OS diagnostics, PII redaction, playbooks, webhooks, and obuntu-doctor migration
Usage:
  osmund-doctor --version
  osmund-doctor status [--json]
  osmund-doctor pause | resume
  osmund-doctor list [--json]
  osmund-doctor show ID [--json|--markdown]
  osmund-doctor diagnose ID [--preview] [--ai] [--allow-cloud] [--json]
  osmund-doctor fix ID [FIXID] [--yes] [--dry-run] [--json]
  osmund-doctor ai-fix ACTION TARGET [--scope user|system] [--kind cache|settings] [--attempt N] [--yes] [--dry-run] [--json]
  osmund-doctor undo ID FIXID [--yes] [--dry-run] [--json]
  osmund-doctor report ID [--upstream|--bundle [--out FILE]] [--json]
  osmund-doctor forget ID | --all
  osmund-doctor record --source notification|task --title T [--body B --component C --log L --code N]
  osmund-doctor hook list [--json]
  osmund-doctor hook add --name N --url URL [--secret S --min-delta N --min-seconds N --disabled]
  osmund-doctor hook remove NAME
  osmund-doctor hook test [ID] [--name N --json]
  osmund-doctor probe [--os linux|windows|headless|auto] [--mcp] [--record] [--fix [--yes]] [--json]
  osmund-doctor cleanup [--dry-run] [--yes] [--min-age-mins N] [--include-system] [--json]
  osmund-doctor --fix [--dry-run] [--yes] [--include-system] [--json]
  osmund-doctor mcp [--socket [PATH]]
  osmund-doctor daemon [--catchup] [--once]
  osmund-doctor migrate [--dry-run] [--to-root DIR] [--json]
  osmund-doctor focus
  osmund-doctor redact <TEXT>";

/// Injectable runtime environment for [`run_cli`].
pub struct CliContext<'a> {
    pub os: OsKind,
    pub store: &'a ProblemStore,
    pub legacy_source: &'a DoctorPaths,
    pub redactor: &'a Redactor,
    pub run_cmd: CommandRunner<'a>,
    pub exec_step: &'a mut dyn FnMut(&[String]) -> (i32, String),
    pub advisor: &'a dyn AiAdvisor,
    pub transport: &'a mut dyn HookTransport,
    pub notifier: &'a mut dyn DoctorNotifier,
    pub reporting_policy: &'a dyn Fn() -> (bool, String),
    pub history_path: &'a Path,
    pub release_path: &'a Path,
    pub home_dir: PathBuf,
    pub runtime_dir: Option<PathBuf>,
    pub out: &'a mut dyn Write,
    pub err: &'a mut dyn Write,
}

impl<'a> CliContext<'a> {
    fn say(&mut self, msg: &str) {
        let _ = writeln!(self.out, "{msg}");
    }

    fn warn(&mut self, msg: &str) {
        let _ = writeln!(self.err, "{msg}");
    }

    fn need_problem(&mut self, pid: Option<&str>) -> Option<JsonObject> {
        let id = pid.unwrap_or("").trim();
        if id.is_empty() {
            self.warn("osmund-doctor: missing problem ID (see: osmund-doctor list)");
            return None;
        }
        match self.store.get(id) {
            Some(p) => Some(p),
            None => {
                self.warn(&format!(
                    "osmund-doctor: no problem '{id}' (see: osmund-doctor list)"
                ));
                None
            }
        }
    }
}

/// Execute an `osmund-doctor` CLI invocation, returning a POSIX-style exit code (`0` = ok).
pub fn run_cli(args: &[String], ctx: &mut CliContext<'_>) -> i32 {
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        ctx.say(CLI_USAGE);
        return 0;
    }

    match args[0].as_str() {
        "-V" | "--version" | "version" => {
            ctx.say(&format!("osmund-doctor {}", env!("CARGO_PKG_VERSION")));
            0
        }
        "status" => cmd_status(&args[1..], ctx),
        "pause" => cmd_toggle(false, ctx),
        "resume" => cmd_toggle(true, ctx),
        "list" => cmd_list(&args[1..], ctx),
        "show" => cmd_show(&args[1..], ctx),
        "diagnose" => cmd_diagnose(&args[1..], ctx),
        "fix" => cmd_fix(&args[1..], ctx),
        "ai-fix" => cmd_ai_fix(&args[1..], ctx),
        "undo" => cmd_undo(&args[1..], ctx),
        "report" => cmd_report(&args[1..], ctx),
        "forget" => cmd_forget(&args[1..], ctx),
        "record" => cmd_record(&args[1..], ctx),
        "hook" => cmd_hook(&args[1..], ctx),
        "migrate" => cmd_migrate(&args[1..], ctx),
        "probe" => cmd_probe(&args[1..], ctx),
        "cleanup" => cmd_cleanup(&args[1..], ctx),
        "--fix" => cmd_cleanup(&args[1..], ctx),
        "mcp" => cmd_mcp(&args[1..], ctx),
        "daemon" => cmd_daemon(&args[1..], ctx),
        "focus" => cmd_focus(ctx),
        "redact" => {
            let input = args[1..].join(" ");
            ctx.say(&ctx.redactor.redact(&input));
            0
        }
        other => {
            ctx.warn(&format!("osmund-doctor: unknown command '{other}'\n\n{CLI_USAGE}"));
            2
        }
    }
}

fn cmd_status(args: &[String], ctx: &mut CliContext<'_>) -> i32 {
    let as_json = has_flag(args, "--json");
    let cfg = ctx.store.load_config();
    let problems = ctx.store.all();
    let open_count = problems
        .iter()
        .filter(|p| matches!(p.get_str("status").unwrap_or("new"), "new" | "diagnosed"))
        .count();
    let (reporting_allowed, reporting_note) = (ctx.reporting_policy)();
    let legacy_present = ctx.legacy_source.problems_file().is_file()
        || ctx.legacy_source.router_seen_file.is_file();

    if as_json {
        let mut obj = JsonObject::new();
        obj.insert("os", JsonValue::from(ctx.os.to_string()));
        obj.insert("enabled", JsonValue::Bool(cfg.enabled));
        obj.insert("notify", JsonValue::Bool(cfg.notify));
        obj.insert("keep_days", JsonValue::Int(cfg.keep_days));
        obj.insert("problems_count", JsonValue::from(problems.len()));
        obj.insert("open_count", JsonValue::from(open_count));
        obj.insert("reporting_allowed", JsonValue::Bool(reporting_allowed));
        obj.insert("reporting_note", JsonValue::from(reporting_note));
        obj.insert(
            "state_dir",
            JsonValue::from(ctx.store.paths.state_dir.to_string_lossy().into_owned()),
        );
        obj.insert(
            "config_dir",
            JsonValue::from(ctx.store.paths.config_dir.to_string_lossy().into_owned()),
        );
        obj.insert(
            "runtime_dir",
            JsonValue::from(
                ctx.runtime_dir
                    .clone()
                    .unwrap_or_else(DoctorPaths::osmund_runtime_dir)
                    .to_string_lossy()
                    .into_owned(),
            ),
        );
        obj.insert(
            "log_dir",
            JsonValue::from(DoctorPaths::osmund_log_dir().to_string_lossy().into_owned()),
        );
        obj.insert("legacy_obuntu_state_detected", JsonValue::Bool(legacy_present));
        ctx.say(&JsonValue::Object(obj).to_pretty_string(2));
    } else {
        ctx.say(&format!("OSmund Doctor ({}):", ctx.os));
        ctx.say(&format!("  enabled: {}", cfg.enabled));
        ctx.say(&format!("  problems: {} ({open_count} open)", problems.len()));
        ctx.say(&format!("  reporting allowed: {reporting_allowed}"));
        ctx.say(&format!("  state dir: {}", ctx.store.paths.state_dir.display()));
        ctx.say(&format!("  legacy obuntu-doctor state detected: {legacy_present}"));
    }
    0
}

fn cmd_toggle(enabled: bool, ctx: &mut CliContext<'_>) -> i32 {
    let mut cfg = ctx.store.load_config();
    cfg.enabled = enabled;
    match ctx.store.save_config(&cfg) {
        Ok(()) => {
            ctx.say(if enabled {
                "OSmund Doctor resumed."
            } else {
                "OSmund Doctor paused."
            });
            0
        }
        Err(e) => {
            ctx.warn(&format!("osmund-doctor: failed to save config: {e}"));
            1
        }
    }
}

fn cmd_list(args: &[String], ctx: &mut CliContext<'_>) -> i32 {
    let as_json = has_flag(args, "--json");
    let problems = ctx.store.all();
    if as_json {
        let arr: Vec<JsonValue> = problems.into_iter().map(JsonValue::Object).collect();
        ctx.say(&JsonValue::Array(arr).to_compact_string());
        return 0;
    }
    if problems.is_empty() {
        ctx.say("No problems recorded.");
        return 0;
    }
    for p in problems {
        let id = p.get_str("id").unwrap_or("?");
        let status = p.get_str("status").unwrap_or("new");
        let kind = p.get_str("kind").unwrap_or("?");
        let count = p.get_i64("count").unwrap_or(1);
        let title = p.get_str("title").unwrap_or("");
        ctx.say(&format!("{id}  [{status:<9}]  {kind:<6}  {count:>3}x  {title}"));
    }
    0
}

fn cmd_show(args: &[String], ctx: &mut CliContext<'_>) -> i32 {
    let as_json = has_flag(args, "--json");
    let as_md = has_flag(args, "--markdown");
    let pid = first_positional(args);
    let Some(prob) = ctx.need_problem(pid) else {
        return 1;
    };
    if as_json {
        ctx.say(&JsonValue::Object(prob).to_pretty_string(2));
    } else if as_md {
        let md = developer_bundle(&prob, None, None, ctx.redactor);
        ctx.say(&md);
    } else {
        let id = prob.get_str("id").unwrap_or("");
        let title = prob.get_str("title").unwrap_or("");
        let kind = prob.get_str("kind").unwrap_or("");
        let status = prob.get_str("status").unwrap_or("new");
        let count = prob.get_i64("count").unwrap_or(1);
        ctx.say(&format!("{title} ({id})"));
        ctx.say(&format!("  kind: {kind}  status: {status}  count: {count}"));
        if let Some(ev) = prob.get_object("evidence") {
            for (k, v) in ev.iter() {
                if let Some(s) = v.as_str() {
                    ctx.say(&format!("  {k}: {s}"));
                }
            }
        }
    }
    0
}

fn build_plans_for_problem(
    prob: &JsonObject,
    ctx: &CliContext<'_>,
) -> (crate::context::DiagnosticContext, Vec<RepairPlan>, Vec<String>) {
    let now = now_unix_f64();
    let diag_ctx = build_context(
        prob,
        ctx.run_cmd,
        &ContextBuildOptions {
            os: ctx.os,
            history_path: ctx.history_path,
            release_path: ctx.release_path,
            now_unix: Some(now),
            redactor: ctx.redactor,
        },
    );
    let os = diag_ctx.facts.os.unwrap_or(ctx.os);
    let load_state = diag_ctx
        .facts
        .unit_state
        .as_ref()
        .and_then(|m| m.get("LoadState"))
        .cloned()
        .unwrap_or_else(|| "loaded".to_string());
    let unit_result = diag_ctx
        .facts
        .unit_state
        .as_ref()
        .and_then(|m| m.get("Result"))
        .cloned()
        .or_else(|| {
            prob.get_object("evidence")
                .and_then(|e| e.get_str("result"))
                .map(str::to_string)
        })
        .unwrap_or_default();

    let cache_dir_exists = if os == OsKind::Windows {
        let app = diag_ctx
            .facts
            .subject
            .strip_suffix(".exe")
            .unwrap_or(&diag_ctx.facts.subject);
        ctx.home_dir
            .join("AppData")
            .join("Local")
            .join(app)
            .join("Cache")
            .is_dir()
    } else {
        let app = diag_ctx
            .facts
            .subject
            .strip_suffix(".service")
            .unwrap_or(&diag_ctx.facts.subject);
        ctx.home_dir.join(".cache").join(app).is_dir()
    };

    let dpkg_verify_failed = if os == OsKind::Linux && !diag_ctx.facts.package.is_empty() {
        (ctx.run_cmd)(&["dpkg", "--verify", &diag_ctx.facts.package])
            .lines()
            .any(|l| !l.trim().is_empty())
    } else {
        false
    };
    let cpio_installed = if diag_ctx.facts.unit == "dracut-shutdown.service" {
        (ctx.run_cmd)(&["dpkg-query", "-W", "-f=${Status}", "cpio"])
            .contains("install ok installed")
    } else {
        true
    };
    let available_apt_policy = if os == OsKind::Linux
        && !diag_ctx.facts.package.is_empty()
        && !diag_ctx.facts.recent_changes.is_empty()
    {
        (ctx.run_cmd)(&["apt-cache", "policy", &diag_ctx.facts.package])
    } else {
        String::new()
    };
    let snapshots = if os == OsKind::Linux && !diag_ctx.facts.recent_changes.is_empty() {
        let s = (ctx.run_cmd)(&["osmund-recovery", "os-list"]);
        if s.trim().is_empty() {
            parse_snapshots(&(ctx.run_cmd)(&["obuntu-recovery", "os-list"]))
        } else {
            parse_snapshots(&s)
        }
    } else {
        Vec::new()
    };

    let pb_ctx = PlaybookContext {
        os,
        kind: diag_ctx.facts.kind.clone(),
        subject: diag_ctx.facts.subject.clone(),
        unit: diag_ctx.facts.unit.clone(),
        scope: diag_ctx.facts.scope.clone(),
        unit_load_state: load_state,
        unit_result,
        package: diag_ctx.facts.package.clone(),
        log_text: diag_ctx.facts.log_text.clone(),
        home_dir: ctx.home_dir.clone(),
        now_unix: now as i64,
        first_seen_unix: prob.get_f64("first_seen").unwrap_or(0.0),
        cache_dir_exists,
        dpkg_verify_failed,
        cpio_installed,
        root_stat_owner_mode: Some(("0:0".to_string(), "0755".to_string())),
        stale_runtime_file: prob
            .get_object("evidence")
            .and_then(|e| e.get_str("file"))
            .map(str::to_string),
        recent_changes: diag_ctx.facts.recent_changes.clone(),
        available_apt_policy,
        snapshots,
    };

    let plans = propose_playbooks(&pb_ctx);
    let advice = diagnose_advice(&pb_ctx.log_text);
    (diag_ctx, plans, advice)
}

fn cmd_diagnose(args: &[String], ctx: &mut CliContext<'_>) -> i32 {
    let as_json = has_flag(args, "--json");
    let preview = has_flag(args, "--preview");
    let ask_ai = has_flag(args, "--ai");
    let allow_cloud = has_flag(args, "--allow-cloud");
    let pid = first_positional(args);
    let Some(prob) = ctx.need_problem(pid) else {
        return 1;
    };

    let (diag_ctx, plans, advice) = build_plans_for_problem(&prob, ctx);
    let mut diag = JsonObject::new();
    diag.insert("ts", JsonValue::Int(now_unix_f64() as i64));
    diag.insert(
        "fixes",
        JsonValue::Array(plans.iter().map(RepairPlan::to_json).collect()),
    );
    diag.insert(
        "advice",
        JsonValue::Array(advice.iter().map(|a| JsonValue::from(a.as_str())).collect()),
    );
    diag.insert(
        "rules",
        JsonValue::Array(plans.iter().map(|p| JsonValue::from(p.rule.as_str())).collect()),
    );
    let sections_json = diag_ctx.sections_json();
    diag.insert("context", sections_json.clone());

    let mut versions_obj = JsonObject::new();
    for (k, v) in &diag_ctx.facts.versions {
        versions_obj.insert(k.clone(), JsonValue::from(v.as_str()));
    }
    let mut facts_obj = JsonObject::new();
    facts_obj.insert("package", JsonValue::from(diag_ctx.facts.package.as_str()));
    facts_obj.insert("versions", JsonValue::Object(versions_obj));
    diag.insert("facts", JsonValue::Object(facts_obj));

    if let Some(prev_ai) = prob.get_object("diagnosis").and_then(|d| d.get("ai")) {
        diag.insert("ai", prev_ai.clone());
    } else {
        diag.insert("ai", JsonValue::Null);
    }

    let mut update_fields = vec![("diagnosis", JsonValue::Object(diag.clone()))];
    if prob.get_str("status").unwrap_or("new") == "new" {
        update_fields.push(("status", JsonValue::from("diagnosed")));
    }
    let updated = ctx
        .store
        .update(prob.get_str("id").unwrap_or(""), update_fields)
        .unwrap_or(prob);

    if preview {
        let pv = ai_preview(&sections_json, ctx.advisor, ctx.redactor);
        diag.insert("ai_preview", JsonValue::Object(pv));
    }
    if ask_ai {
        let ai_res = ai_explain(
            &updated,
            ctx.store,
            ctx.advisor,
            ctx.redactor,
            allow_cloud,
            None,
        );
        diag.insert("ai", JsonValue::Object(ai_res));
    }

    if as_json {
        ctx.say(&JsonValue::Object(diag).to_pretty_string(2));
    } else {
        ctx.say(&diag_ctx.render_markdown());
        if !plans.is_empty() {
            ctx.say("\nProposed fixes:");
            for p in &plans {
                ctx.say(&format!(
                    "  [{}] {} — `{}`",
                    p.id,
                    p.title,
                    p.describe_commands()
                ));
            }
        }
        for a in &advice {
            ctx.say(&format!("\nAdvice: {a}"));
        }
    }
    0
}

fn cmd_fix(args: &[String], ctx: &mut CliContext<'_>) -> i32 {
    let yes = has_flag(args, "--yes");
    let dry_run = has_flag(args, "--dry-run");
    let as_json = has_flag(args, "--json");
    let pos = positionals(args);
    let Some(prob) = ctx.need_problem(pos.first().copied()) else {
        return 1;
    };
    let (diag_ctx, plans, _advice) = build_plans_for_problem(&prob, ctx);

    let Some(fix_id) = pos.get(1).copied() else {
        if as_json {
            ctx.say(
                &JsonValue::Array(plans.iter().map(RepairPlan::to_json).collect())
                    .to_pretty_string(2),
            );
        } else if plans.is_empty() {
            ctx.say("No deterministic fix playbooks apply to this problem.");
        } else {
            for p in &plans {
                ctx.say(&format!(
                    "{}: {} (risk: {}, reversible: {})\n  {}",
                    p.id,
                    p.title,
                    p.risk.as_str(),
                    p.is_reversible(),
                    p.describe_commands()
                ));
            }
        }
        return 0;
    };

    let Some(plan) = plans.iter().find(|p| p.id == fix_id) else {
        ctx.warn(&format!("osmund-doctor: no fix '{fix_id}' proposed for this problem"));
        return 1;
    };

    if !yes {
        ctx.warn(&format!(
            "Refusing to run fix '{}' without explicit --yes approval.\nExact command(s):\n  {}",
            plan.id,
            plan.describe_commands()
        ));
        return 2;
    }

    let hash = plan.approval_hash();
    let res = if dry_run {
        crate::playbooks::ExecutionResult {
            plan_id: plan.id.clone(),
            ok: true,
            exit_code: 0,
            redacted_output: format!("dry-run: {}", plan.describe_commands()),
        }
    } else {
        match execute_plan(plan, true, &hash, |step| (ctx.exec_step)(step)) {
            Ok(r) => r,
            Err(e) => {
                ctx.warn(&format!("osmund-doctor fix error: {e}"));
                return 1;
            }
        }
    };

    let pb_ctx = PlaybookContext {
        os: diag_ctx.facts.os.unwrap_or(ctx.os),
        unit: diag_ctx.facts.unit.clone(),
        scope: diag_ctx.facts.scope.clone(),
        ..Default::default()
    };
    let verified = if dry_run {
        None
    } else {
        verify_plan(plan, &pb_ctx, |argv| (ctx.run_cmd)(argv))
    };

    let mut applied = JsonObject::new();
    applied.insert("id", JsonValue::from(plan.id.as_str()));
    applied.insert("title", JsonValue::from(plan.title.as_str()));
    applied.insert("ts", JsonValue::Int(now_unix_f64() as i64));
    applied.insert("ok", JsonValue::Bool(res.ok));
    applied.insert("exit_code", JsonValue::Int(i64::from(res.exit_code)));
    applied.insert("output", JsonValue::from(res.redacted_output.as_str()));
    applied.insert(
        "undo",
        plan.undo
            .as_ref()
            .map(UndoAction::to_json)
            .unwrap_or(JsonValue::Null),
    );
    if let Some(v) = verified {
        applied.insert("verified", JsonValue::from(if v { "active" } else { "inactive" }));
    }

    if !dry_run {
        let pid = prob.get_str("id").unwrap_or("");
        ctx.store
            .append_list(pid, "fixes_applied", JsonValue::Object(applied.clone()));
        if res.ok && verified != Some(false) {
            ctx.store
                .update(pid, vec![("status", JsonValue::from("fixed"))]);
        }
    }

    if as_json {
        ctx.say(&JsonValue::Object(applied).to_pretty_string(2));
    } else {
        ctx.say(&format!(
            "Fix '{}' {} (exit {})",
            plan.id,
            if res.ok { "succeeded" } else { "failed" },
            res.exit_code
        ));
        if !res.redacted_output.is_empty() {
            ctx.say(&res.redacted_output);
        }
    }
    if res.ok { 0 } else { 1 }
}

fn cmd_undo(args: &[String], ctx: &mut CliContext<'_>) -> i32 {
    let yes = has_flag(args, "--yes");
    let dry_run = has_flag(args, "--dry-run");
    let as_json = has_flag(args, "--json");
    let pos = positionals(args);
    let Some(prob) = ctx.need_problem(pos.first().copied()) else {
        return 1;
    };
    let Some(fix_id) = pos.get(1).copied() else {
        ctx.warn("osmund-doctor undo: missing FIXID");
        return 2;
    };
    let undo_obj = prob
        .get_array("fixes_applied")
        .and_then(|arr| {
            arr.iter()
                .rev()
                .filter_map(JsonValue::as_object)
                .find(|f| f.get_str("id") == Some(fix_id))
                .and_then(|f| f.get_object("undo"))
        });
    let Some(action) = undo_obj.and_then(undo_action_from_json) else {
        ctx.warn(&format!("osmund-doctor undo: fix '{fix_id}' has no reversible undo action"));
        return 1;
    };
    let Some(steps) = action.to_steps() else {
        ctx.warn("osmund-doctor undo: undo metadata failed safety validation");
        return 1;
    };
    if !yes {
        ctx.warn("Refusing to run undo without explicit --yes approval.");
        return 2;
    }

    let mut code = 0;
    let mut outputs = Vec::new();
    if dry_run {
        outputs.push(format!("dry-run undo steps: {}", steps.len()));
    } else {
        for step in &steps {
            let (c, out) = (ctx.exec_step)(step);
            code = c;
            outputs.push(redact_text(&out));
            if c != 0 {
                break;
            }
        }
    }

    let ok = code == 0;
    if as_json {
        let mut o = JsonObject::new();
        o.insert("id", JsonValue::from(fix_id));
        o.insert("ok", JsonValue::Bool(ok));
        o.insert("exit_code", JsonValue::Int(i64::from(code)));
        o.insert("output", JsonValue::from(outputs.join("\n")));
        ctx.say(&JsonValue::Object(o).to_pretty_string(2));
    } else {
        ctx.say(&format!(
            "Undo '{}' {} (exit {code})",
            fix_id,
            if ok { "succeeded" } else { "failed" }
        ));
    }
    if ok { 0 } else { 1 }
}

fn undo_action_from_json(u: &JsonObject) -> Option<UndoAction> {
    match u.get_str("type")? {
        "move" => Some(UndoAction::Move {
            from: u.get_str("from")?.to_string(),
            to: u.get_str("to")?.to_string(),
        }),
        "apt" => Some(UndoAction::AptVersion {
            pkg: u.get_str("pkg")?.to_string(),
            version: u.get_str("version")?.to_string(),
        }),
        "apt-remove" => Some(UndoAction::AptRemove {
            pkg: u.get_str("pkg")?.to_string(),
        }),
        "path-perms" => Some(UndoAction::PathPerms {
            path: u.get_str("path")?.to_string(),
            owner: u.get_str("owner")?.to_string(),
            mode: u.get_str("mode")?.to_string(),
        }),
        "disable-unit" => Some(UndoAction::DisableUnit {
            unit: u.get_str("unit")?.to_string(),
            scope: u.get_str("scope")?.to_string(),
        }),
        "boot-optimize-revert" => Some(UndoAction::BootOptimizeRevert {
            binary: u.get_str("binary")?.to_string(),
        }),
        _ => None,
    }
}

fn cmd_report(args: &[String], ctx: &mut CliContext<'_>) -> i32 {
    let as_json = has_flag(args, "--json");
    let as_upstream = has_flag(args, "--upstream");
    let as_bundle = has_flag(args, "--bundle");
    let out_file = opt_value(args, "--out");
    let pid = first_positional(args);
    let Some(prob) = ctx.need_problem(pid) else {
        return 1;
    };

    if as_bundle {
        let is_third_party = prob
            .get_object("origin")
            .and_then(|o| o.get_str("origin"))
            .map(|o| o != "osmund" && o != "obuntu")
            .unwrap_or(true);
        let up = if is_third_party {
            Some(upstream_target(&prob, ctx.run_cmd))
        } else {
            None
        };
        let md = developer_bundle(&prob, None, up.as_ref(), ctx.redactor);
        if let Some(path) = out_file {
            if let Err(e) = fs::write(path, &md) {
                ctx.warn(&format!("osmund-doctor report: failed to write {path}: {e}"));
                return 1;
            }
            ctx.say(&format!("Wrote developer bundle to {path}"));
        } else {
            ctx.say(&md);
        }
        return 0;
    }

    let is_first_party = prob
        .get_object("origin")
        .and_then(|o| o.get_str("origin"))
        .is_some_and(|o| o == "osmund" || o == "obuntu");
    let draft = if as_upstream || !is_first_party {
        draft_upstream(&prob, ctx.run_cmd, None, ctx.redactor)
    } else {
        draft_issue(&prob, None, ctx.redactor)
    };

    if as_json {
        ctx.say(&draft.to_json().to_pretty_string(2));
    } else {
        ctx.say(&format!("Title: {}\nHash: {}\n\n{}", draft.title, draft.hash, draft.body));
    }
    0
}

fn cmd_forget(args: &[String], ctx: &mut CliContext<'_>) -> i32 {
    if has_flag(args, "--all") {
        let n = ctx.store.forget(None);
        ctx.say(&format!("Forgot {n} problem(s)."));
        return 0;
    }
    let Some(prob) = ctx.need_problem(first_positional(args)) else {
        return 1;
    };
    let n = ctx.store.forget(prob.get_str("id"));
    ctx.say(&format!("Forgot {n} problem(s)."));
    0
}

fn cmd_record(args: &[String], ctx: &mut CliContext<'_>) -> i32 {
    let source = opt_value(args, "--source").unwrap_or("");
    let title = opt_value(args, "--title").unwrap_or("");
    let body = opt_value(args, "--body").unwrap_or("");
    let component = opt_value(args, "--component").unwrap_or("osmund");
    let log = opt_value(args, "--log").unwrap_or("");
    let code = opt_value(args, "--code").and_then(|s| s.parse::<i64>().ok());

    let ev = match source {
        "notification" => event_from_notification(ctx.os, title, body, component, ctx.redactor),
        "task" => event_from_task(ctx.os, title, log, code, ctx.redactor),
        other => {
            ctx.warn(&format!(
                "osmund-doctor record: invalid --source '{other}' (expected 'notification' or 'task')"
            ));
            return 2;
        }
    };

    let os = ctx.os;
    let store = ctx.store;
    let transport = &mut *ctx.transport;
    let outcome = ingest_event(
        &ev,
        store,
        Some(ctx.notifier),
        |prob, is_new| {
            let _ = dispatch_hooks(prob, is_new, os, store, None, transport);
        },
        None,
    );
    if let Some(res) = outcome {
        ctx.say(res.problem.get_str("id").unwrap_or(""));
    }
    0
}

fn cmd_hook(args: &[String], ctx: &mut CliContext<'_>) -> i32 {
    let Some(action) = args.first().map(String::as_str) else {
        ctx.warn("osmund-doctor hook: expected list|add|remove|test");
        return 2;
    };
    let rest = &args[1..];
    match action {
        "list" => {
            let cfg = HooksConfig::load(&ctx.store.paths.hooks_file);
            if has_flag(rest, "--json") {
                ctx.say(&cfg.to_redacted_json().to_pretty_string(2));
            } else if cfg.webhooks.is_empty() && cfg.commands.is_empty() {
                ctx.say("No hooks configured.");
            } else {
                for w in &cfg.webhooks {
                    ctx.say(&format!(
                        "webhook {}  {}  enabled={}  signed={}",
                        w.display_name(),
                        crate::webhook::redact_url(&w.url),
                        w.enabled,
                        !w.secret.is_empty()
                    ));
                }
                for cmd in &cfg.commands {
                    ctx.say(&format!("command {}", cmd.join(" ")));
                }
            }
            0
        }
        "add" => {
            let name = opt_value(rest, "--name").unwrap_or("").to_string();
            let url = opt_value(rest, "--url").unwrap_or("").to_string();
            let secret = opt_value(rest, "--secret").unwrap_or("").to_string();
            let min_delta = opt_value(rest, "--min-delta")
                .and_then(|s| s.parse::<i64>().ok())
                .unwrap_or(DEFAULT_MIN_REPEAT_DELTA);
            let min_seconds = opt_value(rest, "--min-seconds")
                .and_then(|s| s.parse::<i64>().ok())
                .unwrap_or(DEFAULT_MIN_REPEAT_SECONDS);
            let enabled = !has_flag(rest, "--disabled");

            let mut cfg = HooksConfig::load(&ctx.store.paths.hooks_file);
            let ep = WebhookEndpoint {
                name: name.clone(),
                url,
                secret,
                enabled,
                min_repeat_delta: min_delta,
                min_repeat_seconds: min_seconds,
                legacy_compat: true,
            };
            if let Err(e) = cfg.add_webhook(ep) {
                ctx.warn(&format!("osmund-doctor hook add: {e}"));
                return 1;
            }
            if let Err(e) = cfg.save(&ctx.store.paths.hooks_file) {
                ctx.warn(&format!("osmund-doctor hook add: failed to save: {e}"));
                return 1;
            }
            ctx.say(&format!("Saved webhook '{name}'."));
            0
        }
        "remove" => {
            let Some(name) = first_positional(rest) else {
                ctx.warn("osmund-doctor hook remove: missing NAME");
                return 2;
            };
            let mut cfg = HooksConfig::load(&ctx.store.paths.hooks_file);
            if !cfg.remove_webhook(name) {
                ctx.warn(&format!("osmund-doctor hook remove: no webhook '{name}'"));
                return 1;
            }
            if let Err(e) = cfg.save(&ctx.store.paths.hooks_file) {
                ctx.warn(&format!("osmund-doctor hook remove: failed to save: {e}"));
                return 1;
            }
            ctx.say(&format!("Removed webhook '{name}'."));
            0
        }
        "test" => {
            let pid = first_positional(rest);
            let prob = pid.and_then(|id| ctx.store.get(id));
            let name_filter = opt_value(rest, "--name");
            let results = test_hooks(
                prob.as_ref(),
                name_filter,
                &ctx.store.paths.hooks_file,
                ctx.os,
                ctx.transport,
            );
            if has_flag(rest, "--json") {
                let arr: Vec<JsonValue> = results.iter().map(|r| r.to_json()).collect();
                ctx.say(&JsonValue::Array(arr).to_pretty_string(2));
            } else if results.is_empty() {
                ctx.say("No matching enabled hooks to test.");
            } else {
                for r in &results {
                    ctx.say(&format!(
                        "{}: {} ({})",
                        r.target,
                        if r.ok { "ok" } else { "failed" },
                        r.error
                            .as_deref()
                            .or_else(|| r.status.map(|_| "HTTP status returned"))
                            .unwrap_or("done")
                    ));
                }
            }
            if results.iter().all(|r| r.ok) { 0 } else { 1 }
        }
        other => {
            ctx.warn(&format!("osmund-doctor hook: unknown action '{other}'"));
            2
        }
    }
}

fn cmd_migrate(args: &[String], ctx: &mut CliContext<'_>) -> i32 {
    let dry_run = has_flag(args, "--dry-run");
    let as_json = has_flag(args, "--json");
    let dest = match opt_value(args, "--to-root") {
        Some(dir) => DoctorPaths::under(Path::new(dir)),
        None => ctx.store.paths.clone(),
    };
    let opts = MigrationOptions {
        dry_run,
        ..Default::default()
    };
    match migrate_from_obuntu(ctx.legacy_source, &dest, &opts) {
        Ok(report) => {
            if as_json {
                ctx.say(&report.to_json().to_pretty_string(2));
            } else {
                ctx.say(&format!(
                    "Migration {} (source untouched: {}):",
                    if dry_run { "dry-run" } else { "complete" },
                    report.source_untouched
                ));
                ctx.say(&format!(
                    "  problems: {} found ({} added, {} merged)",
                    report.source_problems_found, report.problems_added, report.problems_merged
                ));
                ctx.say(&format!(
                    "  router-seen: {} found ({} added, {} merged)",
                    report.source_router_seen_found,
                    report.router_seen_added,
                    report.router_seen_merged
                ));
                ctx.say(&format!("  drafts copied: {}", report.drafts_copied));
                ctx.say(&format!("  config migrated: {}", report.config_migrated));
                ctx.say(&format!("  hooks migrated: {}", report.hooks_migrated));
            }
            0
        }
        Err(e) => {
            ctx.warn(&format!("osmund-doctor migrate error: {e}"));
            1
        }
    }
}

fn collect_live_events_for_os(os: OsKind, redactor: &Redactor) -> Vec<ProblemEvent> {
    match os {
        OsKind::Linux => {
            let mut events = LinuxSystemdProbe::collect_live(redactor.clone()).collect_events();
            events.extend(LinuxBootHealthProbe::collect_live().collect_events());
            events.extend(LinuxSleepLidProbe::collect_live(redactor.clone()).collect_events());
            events.extend(LinuxStorageIoProbe::collect_live(redactor.clone()).collect_events());
            events
        }
        OsKind::Windows => WindowsEventLogProbe::collect_live(redactor.clone()).collect_events(),
        OsKind::Headless => {
            let mut events = HeadlessDaemonProbe::collect_live(
                &[
                    "osmund-headless.service",
                    "osmund-mcp.service",
                    "tailscaled.service",
                ],
                redactor.clone(),
            )
            .collect_events();
            events.extend(LinuxStorageIoProbe::collect_live(redactor.clone()).collect_events());
            events
        }
    }
}

fn cmd_cleanup(args: &[String], ctx: &mut CliContext<'_>) -> i32 {
    let cwd = std::env::current_dir().ok();
    let mut opts = CleanupOptions::host_default(&ctx.home_dir, cwd);
    if let Some(mins) = opt_value(args, "--min-age-mins").and_then(|s| s.parse::<u64>().ok()) {
        opts.min_temp_age_secs = mins.saturating_mul(60);
    }
    let open = collect_open_paths_under(&opts.tmp_dir);
    run_cleanup_cli(args, &opts, &open, ctx)
}

/// Testable cleanup CLI entry point with injectable [`CleanupOptions`] and open-path set.
pub fn run_cleanup_cli(
    args: &[String],
    opts: &CleanupOptions,
    open_paths: &std::collections::HashSet<PathBuf>,
    ctx: &mut CliContext<'_>,
) -> i32 {
    let as_json = has_flag(args, "--json");
    let approved = has_flag(args, "--yes");
    let dry_run = has_flag(args, "--dry-run") || !approved;
    let include_system = has_flag(args, "--include-system");

    let plan = scan_cleanup_targets(opts, open_paths);
    let exec_report = execute_cleanup(
        &plan,
        &opts.tmp_dir,
        open_paths,
        dry_run,
        include_system,
        |step| (ctx.exec_step)(step),
    );

    if as_json {
        let mut o = JsonObject::new();
        o.insert("plan", plan.to_json(ctx.redactor));
        o.insert("execution", exec_report.to_json(ctx.redactor));
        o.insert("approval_required", JsonValue::Bool(!approved && !has_flag(args, "--dry-run")));
        ctx.say(&JsonValue::Object(o).to_pretty_string(2));
    } else {
        let auto_mib = plan.auto_reclaimable_bytes() as f64 / (1024.0 * 1024.0);
        let adv_mib = plan.advisory_reclaimable_bytes() as f64 / (1024.0 * 1024.0);
        ctx.say(&format!(
            "OSmund Doctor cleanup ({}): {:.1} MiB auto-reclaimable, {:.1} MiB advisory (skipped: {} in-use, {} fresh, {} unsafe)",
            if dry_run { "preview/dry-run" } else { "applied" },
            auto_mib,
            adv_mib,
            plan.skipped_in_use,
            plan.skipped_too_fresh,
            plan.skipped_unsafe
        ));
        for t in &plan.targets {
            let mib = t.bytes as f64 / (1024.0 * 1024.0);
            let tag = if t.auto_removable { "auto" } else { "advisory" };
            ctx.say(&format!(
                "  [{tag}] {} ({mib:.1} MiB) — {}",
                ctx.redactor.redact(&t.path.to_string_lossy()),
                ctx.redactor.redact(&t.reason)
            ));
        }
        if dry_run && !has_flag(args, "--dry-run") && plan.auto_reclaimable_bytes() > 0 {
            ctx.say("Re-run with --yes to remove stale temp directories (nothing was changed).");
        } else if !dry_run {
            let rec_mib = exec_report.reclaimed_bytes as f64 / (1024.0 * 1024.0);
            ctx.say(&format!(
                "Removed {} stale directory(ies), reclaimed {:.1} MiB.",
                exec_report.removed_count, rec_mib
            ));
        }
        for e in &exec_report.errors {
            ctx.warn(&format!("cleanup warning: {}", ctx.redactor.redact(e)));
        }
    }

    if exec_report.errors.is_empty() {
        0
    } else {
        1
    }
}

fn cmd_ai_fix(args: &[String], ctx: &mut CliContext<'_>) -> i32 {
    let as_json = has_flag(args, "--json");
    let approved = has_flag(args, "--yes");
    let dry_run = has_flag(args, "--dry-run");
    let scope = opt_value(args, "--scope").unwrap_or("user").to_string();
    let kind_opt = opt_value(args, "--kind").unwrap_or("cache");
    let attempt = opt_value(args, "--attempt")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(1);

    let pos = positionals(args);
    let action = pos.first().copied().unwrap_or("");
    let target = pos.get(1).copied().unwrap_or("");

    let step = match action {
        "restart-service" => AiFixStep::RestartService {
            unit: target.to_string(),
            scope: scope.clone(),
        },
        "restart-component" => AiFixStep::RestartComponent {
            target: target.to_string(),
        },
        "enable-service" => AiFixStep::EnableService {
            unit: target.to_string(),
            scope: scope.clone(),
        },
        "install-package" => AiFixStep::InstallPackage {
            pkg: target.to_string(),
        },
        "reinstall-package" => AiFixStep::ReinstallPackage {
            pkg: target.to_string(),
        },
        "move-app-data" => {
            let kind = if kind_opt.eq_ignore_ascii_case("settings") {
                AppDataKind::Settings
            } else {
                AppDataKind::Cache
            };
            AiFixStep::MoveAppData {
                app: target.to_string(),
                kind,
            }
        }
        "boot-optimize" => AiFixStep::ApplyBootOptimize {
            binary: if target.is_empty() {
                "osmund-boot-optimize".to_string()
            } else {
                target.to_string()
            },
        },
        _ => {
            ctx.warn(
                "osmund-doctor ai-fix: expected ACTION in {restart-service, restart-component, enable-service, install-package, reinstall-package, move-app-data, boot-optimize}",
            );
            return 2;
        }
    };

    let plan = match compile_ai_fix_step(ctx.os, &step, &ctx.home_dir, now_unix_f64() as i64) {
        Ok(p) => p,
        Err(e) => {
            if as_json {
                let mut o = JsonObject::new();
                o.insert("ok", JsonValue::Bool(false));
                o.insert("error", JsonValue::from(e));
                ctx.say(&JsonValue::Object(o).to_pretty_string(2));
            } else {
                ctx.warn(&format!("osmund-doctor ai-fix: {e}"));
            }
            return 2;
        }
    };

    if dry_run || !approved {
        if as_json {
            let mut o = plan.to_json();
            if let JsonValue::Object(ref mut m) = o {
                m.insert("dry_run", JsonValue::Bool(dry_run));
                m.insert("approval_required", JsonValue::Bool(!approved));
            }
            ctx.say(&o.to_pretty_string(2));
        } else {
            ctx.say(&format!("{} [{}]", plan.title, plan.id));
            ctx.say(&format!("  why: {}", plan.why));
            ctx.say(&format!("  approval hash: {}", plan.approval_hash()));
            for s in &plan.steps {
                ctx.say(&format!("  step: {}", s.join(" ")));
            }
            if !dry_run {
                ctx.say("Refused without --yes (nothing was changed).");
            }
        }
        return if dry_run { 0 } else { 2 };
    }

    let pb_ctx = PlaybookContext {
        os: ctx.os,
        unit: target.to_string(),
        scope,
        ..Default::default()
    };
    let hash = plan.approval_hash();
    let run_cmd = ctx.run_cmd;
    match execute_ai_fix_with_rollback(
        &plan,
        &pb_ctx,
        attempt,
        true,
        &hash,
        |s| (ctx.exec_step)(s),
        |argv| run_cmd(argv),
    ) {
        Ok(outcome) => {
            if as_json {
                ctx.say(&outcome.to_json().to_pretty_string(2));
            } else if outcome.execution.ok && outcome.verified != Some(false) {
                ctx.say(&format!("AI fix succeeded: {}", plan.title));
            } else {
                ctx.say(&format!(
                    "AI fix failed (exit {}, rolled_back={}): {}",
                    outcome.execution.exit_code, outcome.rolled_back, plan.title
                ));
            }
            if outcome.execution.ok && outcome.verified != Some(false) {
                0
            } else {
                1
            }
        }
        Err(e) => {
            ctx.warn(&format!("osmund-doctor ai-fix: {e}"));
            2
        }
    }
}

fn cmd_mcp(args: &[String], ctx: &mut CliContext<'_>) -> i32 {
    if has_flag(args, "--socket") || opt_value(args, "--socket").is_some() {
        #[cfg(unix)]
        {
            let sock = opt_value(args, "--socket")
                .filter(|s| !s.trim().is_empty() && !s.starts_with("--"))
                .map(PathBuf::from)
                .unwrap_or_else(crate::mcp::osmund_doctor_socket_path);
            match crate::mcp::serve_unix_socket(
                &sock,
                ctx.os,
                ctx.store.paths.clone(),
                ctx.redactor.clone(),
                ctx.home_dir.clone(),
                None,
            ) {
                Ok(()) => return 0,
                Err(e) => {
                    ctx.warn(&format!("osmund-doctor mcp socket error: {e}"));
                    return 1;
                }
            }
        }
        #[cfg(not(unix))]
        {
            ctx.warn("osmund-doctor mcp --socket is Unix-only; omit --socket for stdio JSON-RPC");
            return 2;
        }
    }

    let stdin = std::io::stdin();
    let mcp_ctx = DoctorMcpContext {
        os: ctx.os,
        store: ctx.store,
        redactor: ctx.redactor,
        home_dir: ctx.home_dir.clone(),
        cleanup_options: None,
        open_paths: None,
        storage_probe: None,
        mcp_probe: None,
        ce_plus_audit: None,
        exec_step: ctx.exec_step,
        verify_cmd: ctx.run_cmd,
    };
    let mut server = DoctorMcpServer::new(mcp_ctx);
    match server.serve_stdio(stdin.lock(), &mut ctx.out) {
        Ok(()) => 0,
        Err(e) => {
            ctx.warn(&format!("osmund-doctor mcp stdio error: {e}"));
            1
        }
    }
}

fn cmd_probe(args: &[String], ctx: &mut CliContext<'_>) -> i32 {
    let as_json = has_flag(args, "--json");
    let record = has_flag(args, "--record");
    let include_mcp = has_flag(args, "--mcp");
    let target_os = opt_value(args, "--os")
        .and_then(|s| if s == "auto" { None } else { parse_os_kind(s) })
        .unwrap_or(ctx.os);

    let mut events = collect_live_events_for_os(target_os, ctx.redactor);
    if include_mcp {
        events.extend(McpEndpointHealthProbe::collect_live(ctx.redactor.clone()).collect_events());
    }
    let findings: Vec<crate::DoctorFinding> = events.iter().map(ProblemEvent::to_finding).collect();

    if record {
        let store = ctx.store;
        let transport = &mut *ctx.transport;
        for ev in &events {
            let _ = ingest_event(
                ev,
                store,
                Some(ctx.notifier),
                |prob, is_new| {
                    let _ = dispatch_hooks(prob, is_new, target_os, store, None, transport);
                },
                None,
            );
        }
    }

    if as_json {
        ctx.say(&format_diagnostics_json(target_os, &findings, &[]));
    } else if findings.is_empty() {
        ctx.say(&format!("OSmund Doctor probe ({target_os}): healthy (0 findings)."));
    } else {
        for f in &findings {
            ctx.say(&format!(
                "[{:?}] {} — {} (auto_fixable={})",
                f.severity, f.code, f.summary, f.auto_fixable
            ));
        }
    }
    if has_flag(args, "--fix") {
        return cmd_cleanup(args, ctx);
    }
    0
}

fn cmd_daemon(args: &[String], ctx: &mut CliContext<'_>) -> i32 {
    let once = has_flag(args, "--once");
    let catchup = once || has_flag(args, "--catchup") || !has_flag(args, "--no-catchup");

    if catchup {
        let target_os = ctx.os;
        let events = collect_live_events_for_os(target_os, ctx.redactor);
        let store = ctx.store;
        let transport = &mut *ctx.transport;
        let mut count = 0usize;
        for ev in &events {
            if ingest_event(
                ev,
                store,
                Some(ctx.notifier),
                |prob, is_new| {
                    let _ = dispatch_hooks(prob, is_new, target_os, store, None, transport);
                },
                None,
            )
            .is_some()
            {
                count += 1;
            }
        }
        if once {
            ctx.say(&format!(
                "OSmund Doctor daemon catchup complete ({count} event(s) processed)."
            ));
            return 0;
        }
    }

    if ctx.os == OsKind::Windows {
        ctx.warn("osmund-doctor daemon: streaming follow mode is Linux/systemd-only; use --once on Windows");
        return 0;
    }

    // Spawn lightweight AF_UNIX semantic MCP listener ($XDG_RUNTIME_DIR/osmund-doctor.sock)
    // for <0.05 ms local queries from `osmund mcp` (osmund-linux SemanticMcpAggregator).
    #[cfg(unix)]
    {
        let sock = crate::mcp::osmund_doctor_socket_path();
        let sock_os = ctx.os;
        let sock_paths = ctx.store.paths.clone();
        let sock_red = ctx.redactor.clone();
        let sock_home = ctx.home_dir.clone();
        let _ = std::thread::Builder::new()
            .name("osmund-doctor-mcp-sock".to_string())
            .spawn(move || {
                let _ = crate::mcp::serve_unix_socket(
                    &sock, sock_os, sock_paths, sock_red, sock_home, None,
                );
            });
    }

    let coredump_match = format!("MESSAGE_ID={}", crate::probes::MSG_COREDUMP);
    let unit_match = format!("MESSAGE_ID={}", crate::probes::MSG_UNIT_FAILURE);
    let mut child = match std::process::Command::new("journalctl")
        .args([
            "--follow",
            "--lines=0",
            "--output=json",
            "--no-pager",
            &coredump_match,
            "+",
            &unit_match,
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            ctx.warn(&format!("osmund-doctor daemon: cannot start journalctl: {e}"));
            return 1;
        }
    };

    let Some(stdout) = child.stdout.take() else {
        return 1;
    };
    let reader = std::io::BufReader::with_capacity(16 * 1024, stdout);
    let self_uid = crate::probes::run_readonly_command(&["id", "-u"])
        .trim()
        .parse::<u32>()
        .unwrap_or(1000);
    let coredump_avail = [
        "/usr/lib/systemd/systemd-coredump",
        "/lib/systemd/systemd-coredump",
    ]
    .iter()
    .any(|p| Path::new(p).exists());

    let store = ctx.store;
    let transport = &mut *ctx.transport;
    let os = ctx.os;
    crate::ingest::ingest_journal_stream(
        reader,
        self_uid,
        coredump_avail,
        ctx.redactor.clone(),
        store,
        Some(ctx.notifier),
        |prob, is_new| {
            let _ = dispatch_hooks(prob, is_new, os, store, None, transport);
        },
    );

    child.wait().ok().and_then(|s| s.code()).unwrap_or(1)
}

fn cmd_focus(ctx: &mut CliContext<'_>) -> i32 {
    if let Some(ref rt) = ctx.runtime_dir {
        for candidate in [
            rt.join("osmund").join("doctor-focus"),
            rt.join("doctor-focus"),
            rt.join("osmund-doctor-focus"),
        ] {
            if let Ok(text) = fs::read_to_string(&candidate) {
                let _ = fs::remove_file(&candidate);
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    ctx.say(trimmed);
                }
                break;
            }
        }
    }
    0
}

/// Build a standard production [`CliContext`] wired to host system commands and defaults.
pub fn run_system_cli(args: &[String]) -> i32 {
    let os = detect_host_os();
    let paths = DoctorPaths::osmund_default();
    let legacy = DoctorPaths::legacy_obuntu_default();
    let store = ProblemStore::new(paths);
    let redactor = Redactor::from_system_env(&[]);
    let run_cmd = |argv: &[&str]| crate::probes::run_readonly_command(argv);
    let mut exec_step = |argv: &[String]| -> (i32, String) {
        let Some((prog, rest)) = argv.split_first() else {
            return (126, "empty step".to_string());
        };
        match std::process::Command::new(prog).args(rest).output() {
            Ok(out) => {
                let code = out.status.code().unwrap_or(1);
                let mut combined = String::from_utf8_lossy(&out.stdout).into_owned();
                combined.push_str(&String::from_utf8_lossy(&out.stderr));
                (code, combined)
            }
            Err(e) => (127, format!("{prog}: {e}")),
        }
    };
    let advisor = crate::context::OfflineNoAiAdvisor;
    let mut transport = crate::webhook::SystemHookTransport;
    let mut desktop_notifier = crate::ingest::DesktopNotifier;
    let mut noop_notifier = crate::ingest::NoopNotifier;
    let notifier: &mut dyn DoctorNotifier = if os == OsKind::Linux {
        &mut desktop_notifier
    } else {
        &mut noop_notifier
    };
    let mut stdout = std::io::stdout();
    let mut stderr = std::io::stderr();
    let runtime_dir = Some(DoctorPaths::osmund_runtime_dir());

    let mut ctx = CliContext {
        os,
        store: &store,
        legacy_source: &legacy,
        redactor: &redactor,
        run_cmd: &run_cmd,
        exec_step: &mut exec_step,
        advisor: &advisor,
        transport: &mut transport,
        notifier,
        reporting_policy: &reporting_allowed_system,
        history_path: Path::new(APT_HISTORY_PATH),
        release_path: Path::new(OSMUND_RELEASE_PATH),
        home_dir: user_home_dir(),
        runtime_dir,
        out: &mut stdout,
        err: &mut stderr,
    };
    run_cli(args, &mut ctx)
}

// --------------------------------------------------------------------------- Arg helpers

fn has_flag(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}

fn opt_value<'a>(args: &'a [String], opt: &str) -> Option<&'a str> {
    let prefix = format!("{opt}=");
    for (idx, a) in args.iter().enumerate() {
        if let Some(v) = a.strip_prefix(&prefix) {
            return Some(v);
        }
        if a == opt {
            return args.get(idx + 1).map(String::as_str);
        }
    }
    None
}

const VALUE_OPTS: &[&str] = &[
    "--out",
    "--source",
    "--title",
    "--body",
    "--component",
    "--log",
    "--code",
    "--name",
    "--url",
    "--secret",
    "--min-delta",
    "--min-seconds",
    "--to-root",
    "--os",
    "--scope",
    "--kind",
    "--attempt",
    "--min-age-mins",
    "--socket",
];

fn positionals(args: &[String]) -> Vec<&str> {
    let mut out = Vec::new();
    let mut skip_next = false;
    for a in args {
        if skip_next {
            skip_next = false;
            continue;
        }
        if VALUE_OPTS.contains(&a.as_str()) {
            skip_next = true;
            continue;
        }
        if a.starts_with("--") {
            continue;
        }
        out.push(a.as_str());
    }
    out
}

fn first_positional(args: &[String]) -> Option<&str> {
    positionals(args).into_iter().next()
}
