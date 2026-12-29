//! Safe cross-OS AI-Fix step catalog, validator, and plan compiler (`#![forbid(unsafe_code)]`).
//!
//! Aligned with OSmund's `AI-FIX.md` safety contract (Linux, Windows, and Headless):
//! - The AI NEVER writes or executes raw shell commands.
//! - The AI selects only from a closed, typed [`AiFixStep`] allowlist.
//! - Every parameter is validated against the local machine's denylists and strict grammar rules
//!   (blocking protected OS services, autostart/shell/key files, and shell-metacharacter injection).
//! - Approval is cryptographically bound to the SHA-256 hash of the previewed steps.
//! - At most [`MAX_AI_FIX_ATTEMPTS`] (3) tries are permitted per problem; if post-fix verification
//!   fails, any reversible step is rolled back automatically via its typed [`UndoAction`].
//! - Settings files named in a problem are strictly local-AI-only (never sent to cloud AI).

use std::path::{Path, PathBuf};

use osmund_core::OsKind;

use crate::json::{JsonObject, JsonValue};
use crate::playbooks::{
    execute_plan, is_protected_linux_unit, is_protected_windows_service, is_valid_linux_unit,
    is_valid_pkg_name, is_valid_windows_service, verify_plan, ExecutionResult, PlaybookContext,
    RepairPlan, RiskLevel, UndoAction,
};

pub const MAX_AI_FIX_ATTEMPTS: usize = 3;
pub const MAX_STEPS_PER_PLAN: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppDataKind {
    Cache,
    Settings,
}

impl AppDataKind {
    pub fn as_str(self) -> &'static str {
        match self {
            AppDataKind::Cache => "cache",
            AppDataKind::Settings => "settings",
        }
    }
}

/// Closed allowlist of actions an AI advisor may propose.
/// The AI can NEVER supply arbitrary command lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AiFixStep {
    /// Restart a non-protected service (`systemctl [--user] restart` on Linux/Headless,
    /// `sc.exe start` on Windows).
    RestartService {
        unit: String,
        scope: String,
    },
    /// Restart a known desktop subsystem (`bar`, `audio`, `wifi`, `bluetooth`, `shell`).
    RestartComponent {
        target: String,
    },
    /// Enable and start a non-protected service that is currently disabled (reversible).
    EnableService {
        unit: String,
        scope: String,
    },
    /// Install a missing package from configured OS repositories (reversible via remove).
    InstallPackage {
        pkg: String,
    },
    /// Reinstall a damaged package from configured OS repositories.
    ReinstallPackage {
        pkg: String,
    },
    /// Non-destructively move an app's cache or settings folder aside (reversible move).
    MoveAppData {
        app: String,
        kind: AppDataKind,
    },
    /// Run OSmund's boot optimizer (`osmund-boot-optimize apply` / reversible `revert`,
    /// with legacy `obuntu-boot-optimize` compat).
    ApplyBootOptimize {
        binary: String,
    },
}

/// Paths that must NEVER be touched by automated config edits or sent to cloud AI.
const FORBIDDEN_PATH_FRAGMENTS: &[&str] = &[
    "/etc/systemd/",
    "/etc/pam",
    "/etc/sudoers",
    "/etc/shadow",
    "/etc/passwd",
    "/etc/ssh/",
    "/.ssh/",
    "/.gnupg/",
    "/.bashrc",
    "/.zshrc",
    "/.profile",
    "/.bash_profile",
    "/autostart/",
    "/hypr/",
    "/.config/systemd/",
    "\\startup\\",
    "\\run\\",
    "id_rsa",
    "id_ed25519",
    ".pem",
    ".key",
    "credentials",
    "secrets",
];

/// Returns `true` if `path` references a settings/config file that must stay local-only
/// (never sent to a cloud AI provider per `AI-FIX.md`).
pub fn is_local_only_settings_path(path: &str) -> bool {
    let low = path.trim().to_ascii_lowercase();
    if low.is_empty() {
        return false;
    }
    low.contains("/.config/")
        || low.contains("/etc/")
        || low.contains("\\appdata\\")
        || low.contains("\\programdata\\")
        || low.ends_with(".conf")
        || low.ends_with(".toml")
        || low.ends_with(".ini")
        || low.ends_with(".json")
        || low.ends_with(".yaml")
        || low.ends_with(".yml")
        || low.ends_with(".env")
}

/// Returns `true` if a proposed config-edit target path is forbidden (autostart, shells,
/// Hyprland, systemd, SSH/GPG keys, credentials, or traversal).
pub fn is_forbidden_config_path(path: &str) -> bool {
    let norm = path.trim().to_ascii_lowercase();
    if norm.is_empty() || norm.contains("..") || norm.contains('\0') {
        return true;
    }
    FORBIDDEN_PATH_FRAGMENTS
        .iter()
        .any(|frag| norm.contains(frag))
}

/// Returns `true` if a proposed config value looks like a shell command, subshell, pipe,
/// or network address/URL (rejected to defeat prompt injection from log lines).
pub fn is_suspicious_config_value(value: &str) -> bool {
    let v = value.trim();
    if v.is_empty() || v.len() > 128 {
        return true;
    }
    let low = v.to_ascii_lowercase();
    v.contains(['`', '$', ';', '|', '&', '>', '<', '\n', '\r', '\0'])
        || low.contains("://")
        || low.starts_with("http:")
        || low.starts_with("https:")
        || low.starts_with("curl ")
        || low.starts_with("wget ")
        || low.starts_with("bash ")
        || low.starts_with("sh ")
        || low.starts_with("powershell")
        || low.starts_with("cmd ")
}

/// Validate a single [`AiFixStep`] and compile it into a deterministic [`RepairPlan`].
pub fn compile_ai_fix_step(
    os: OsKind,
    step: &AiFixStep,
    home_dir: &Path,
    now_unix: i64,
) -> Result<RepairPlan, String> {
    match step {
        AiFixStep::RestartService { unit, scope } => match os {
            OsKind::Windows => {
                if !is_valid_windows_service(unit) || is_protected_windows_service(unit) {
                    return Err(format!(
                        "refused AI fix step: protected or invalid Windows service '{unit}'"
                    ));
                }
                Ok(RepairPlan {
                    id: format!("ai-restart-{unit}"),
                    rule: "ai-restart-service".to_string(),
                    os,
                    title: format!("Restart Windows service {unit}"),
                    why: "AI-proposed safe service restart (validated against protected denylist)."
                        .to_string(),
                    steps: vec![s(&["sc.exe", "start", unit])],
                    requires_elevation: true,
                    undo: None,
                    risk: RiskLevel::Low,
                })
            }
            OsKind::Linux | OsKind::Headless => {
                if !unit.ends_with(".service")
                    || !is_valid_linux_unit(unit)
                    || is_protected_linux_unit(unit)
                {
                    return Err(format!(
                        "refused AI fix step: protected or invalid systemd unit '{unit}'"
                    ));
                }
                let is_user = scope == "user";
                let cmd = if is_user {
                    s(&["systemctl", "--user", "restart", unit])
                } else {
                    s(&["pkexec", "systemctl", "restart", unit])
                };
                Ok(RepairPlan {
                    id: format!("ai-restart-{unit}"),
                    rule: "restart-unit".to_string(),
                    os,
                    title: format!("Restart {unit}"),
                    why: "AI-proposed safe service restart (validated against protected denylist)."
                        .to_string(),
                    steps: vec![cmd],
                    requires_elevation: !is_user,
                    undo: None,
                    risk: RiskLevel::None,
                })
            }
        },
        AiFixStep::RestartComponent { target } => {
            let t = target.trim().to_ascii_lowercase();
            match os {
                OsKind::Windows => {
                    if t != "shell" && t != "bar" {
                        return Err(format!(
                            "unsupported Windows desktop component '{target}'"
                        ));
                    }
                    Ok(RepairPlan {
                        id: "ai-restart-win-shell".to_string(),
                        rule: "win-restart-shell".to_string(),
                        os,
                        title: "Restart OSmund Windows shell".to_string(),
                        why: "AI-proposed safe restart of OSmund desktop shell.".to_string(),
                        steps: vec![s(&["osmund.exe", "shell", "restart"])],
                        requires_elevation: false,
                        undo: None,
                        risk: RiskLevel::None,
                    })
                }
                OsKind::Linux => {
                    let norm = if t == "shell" { "bar" } else { t.as_str() };
                    if !matches!(norm, "bar" | "audio" | "wifi" | "bluetooth") {
                        return Err(format!(
                            "unsupported Linux desktop component '{target}'"
                        ));
                    }
                    Ok(RepairPlan {
                        id: format!("ai-restart-component-{norm}"),
                        rule: "restart-component".to_string(),
                        os,
                        title: format!("Restart {norm} desktop component"),
                        why: "AI-proposed safe restart of OSmund desktop subsystem.".to_string(),
                        steps: vec![s(&["osmund-restart", norm])],
                        requires_elevation: matches!(norm, "wifi" | "bluetooth"),
                        undo: None,
                        risk: RiskLevel::None,
                    })
                }
                OsKind::Headless => Err(
                    "desktop component restart is not applicable on Headless nodes".to_string(),
                ),
            }
        }
        AiFixStep::EnableService { unit, scope } => {
            if os == OsKind::Windows {
                return Err("EnableService is Linux/Headless systemd-only".to_string());
            }
            if !unit.ends_with(".service")
                || !is_valid_linux_unit(unit)
                || is_protected_linux_unit(unit)
            {
                return Err(format!(
                    "refused AI fix step: protected or invalid unit '{unit}'"
                ));
            }
            let is_user = scope == "user";
            let cmd = if is_user {
                s(&["systemctl", "--user", "enable", "--now", unit])
            } else {
                s(&["pkexec", "systemctl", "enable", "--now", unit])
            };
            Ok(RepairPlan {
                id: format!("ai-enable-{unit}"),
                rule: "ai-enable-service".to_string(),
                os,
                title: format!("Enable and start {unit}"),
                why: "AI-proposed service enablement (reversible by disabling the unit)."
                    .to_string(),
                steps: vec![cmd],
                requires_elevation: !is_user,
                undo: Some(UndoAction::DisableUnit {
                    unit: unit.clone(),
                    scope: if is_user {
                        "user".to_string()
                    } else {
                        "system".to_string()
                    },
                }),
                risk: RiskLevel::Low,
            })
        }
        AiFixStep::InstallPackage { pkg } => {
            if os == OsKind::Windows {
                return Err("APT InstallPackage is Linux/Headless-only".to_string());
            }
            if !is_valid_pkg_name(pkg) {
                return Err(format!("refused AI fix step: invalid package name '{pkg}'"));
            }
            Ok(RepairPlan {
                id: format!("ai-install-{pkg}"),
                rule: "ai-install-package".to_string(),
                os,
                title: format!("Install missing package {pkg}"),
                why: "AI-proposed package install from configured APT sources (reversible via remove)."
                    .to_string(),
                steps: vec![s(&["pkexec", "apt-get", "install", "-y", "--", pkg])],
                requires_elevation: true,
                undo: Some(UndoAction::AptRemove { pkg: pkg.clone() }),
                risk: RiskLevel::Low,
            })
        }
        AiFixStep::ReinstallPackage { pkg } => {
            if os == OsKind::Windows {
                return Err("APT ReinstallPackage is Linux/Headless-only".to_string());
            }
            if !is_valid_pkg_name(pkg) {
                return Err(format!("refused AI fix step: invalid package name '{pkg}'"));
            }
            Ok(RepairPlan {
                id: format!("ai-reinstall-{pkg}"),
                rule: "reinstall-package".to_string(),
                os,
                title: format!("Reinstall {pkg}"),
                why: "AI-proposed package reinstall to repair missing or corrupted files."
                    .to_string(),
                steps: vec![s(&[
                    "pkexec",
                    "apt-get",
                    "install",
                    "--reinstall",
                    "-y",
                    "--",
                    pkg,
                ])],
                requires_elevation: true,
                undo: None,
                risk: RiskLevel::Low,
            })
        }
        AiFixStep::MoveAppData { app, kind } => {
            if !is_safe_app_folder_name(app) {
                return Err(format!(
                    "refused AI fix step: unsafe or protected app folder '{app}'"
                ));
            }
            let (src, dst) = compute_app_data_move_paths(os, home_dir, app, *kind, now_unix);
            if is_forbidden_config_path(&src) {
                return Err(format!("refused AI fix step: forbidden target path '{src}'"));
            }
            let step_argv = if os == OsKind::Windows {
                s(&[
                    "powershell.exe",
                    "-NoProfile",
                    "-Command",
                    "Move-Item -LiteralPath $args[0] -Destination $args[1]",
                    &src,
                    &dst,
                ])
            } else {
                s(&["mv", "--", &src, &dst])
            };
            Ok(RepairPlan {
                id: format!("ai-move-{}-{app}", kind.as_str()),
                rule: "ai-move-app-data".to_string(),
                os,
                title: format!("Move aside {app} {} folder", kind.as_str()),
                why: format!(
                    "Non-destructively moves {app}'s {} folder aside; Undo restores it.",
                    kind.as_str()
                ),
                steps: vec![step_argv],
                requires_elevation: false,
                undo: Some(UndoAction::Move { from: dst, to: src }),
                risk: RiskLevel::None,
            })
        }
        AiFixStep::ApplyBootOptimize { binary } => {
            if os != OsKind::Linux {
                return Err("boot optimization playbook is Linux-only".to_string());
            }
            let bin = match binary.as_str() {
                "osmund-boot-optimize" | "obuntu-boot-optimize" => binary.as_str(),
                _ => {
                    return Err(format!(
                        "refused AI fix step: invalid boot optimizer binary '{binary}'"
                    ))
                }
            };
            Ok(RepairPlan {
                id: "linux-boot-optimize".to_string(),
                rule: "linux-boot-optimize".to_string(),
                os: OsKind::Linux,
                title: "Apply OSmund Linux boot speed optimizations".to_string(),
                why: "Enables host-only dracut initramfs and on-demand /boot automount while keeping CE+ hardening intact (reversible via revert)."
                    .to_string(),
                steps: vec![s(&["pkexec", bin, "apply"])],
                requires_elevation: true,
                undo: Some(UndoAction::BootOptimizeRevert {
                    binary: bin.to_string(),
                }),
                risk: RiskLevel::Low,
            })
        }
    }
}

/// Outcome of an approval-gated AI-Fix attempt with automatic post-fix verification and rollback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiFixOutcome {
    pub attempt: usize,
    pub execution: ExecutionResult,
    pub verified: Option<bool>,
    pub rolled_back: bool,
    pub rollback_output: Option<String>,
}

impl AiFixOutcome {
    pub fn to_json(&self) -> JsonValue {
        let mut o = JsonObject::new();
        o.insert("attempt", JsonValue::from(self.attempt));
        o.insert("plan_id", JsonValue::from(self.execution.plan_id.as_str()));
        o.insert("ok", JsonValue::Bool(self.execution.ok));
        o.insert("exit_code", JsonValue::Int(i64::from(self.execution.exit_code)));
        o.insert("output", JsonValue::from(self.execution.redacted_output.as_str()));
        if let Some(v) = self.verified {
            o.insert("verified", JsonValue::Bool(v));
        }
        o.insert("rolled_back", JsonValue::Bool(self.rolled_back));
        if let Some(ref rb) = self.rollback_output {
            o.insert("rollback_output", JsonValue::from(rb.as_str()));
        }
        JsonValue::Object(o)
    }
}

/// Execute an approved AI-Fix [`RepairPlan`] enforcing the 3-attempt ceiling, verifying the
/// outcome deterministically (never trusting AI self-report), and automatically rolling back
/// reversible changes when execution fails or verification reports `Some(false)`.
pub fn execute_ai_fix_with_rollback<E, V>(
    plan: &RepairPlan,
    ctx: &PlaybookContext,
    attempt: usize,
    approved: bool,
    expected_hash: &str,
    mut exec: E,
    mut verify_runner: V,
) -> Result<AiFixOutcome, String>
where
    E: FnMut(&[String]) -> (i32, String),
    V: FnMut(&[&str]) -> String,
{
    if attempt == 0 || attempt > MAX_AI_FIX_ATTEMPTS {
        return Err(format!(
            "AI fix attempt {attempt} exceeds maximum allowed attempts ({MAX_AI_FIX_ATTEMPTS})"
        ));
    }
    let execution = execute_plan(plan, approved, expected_hash, &mut exec)?;
    let verified = if execution.ok {
        verify_plan(plan, ctx, &mut verify_runner)
    } else {
        Some(false)
    };

    let needs_rollback = !execution.ok || verified == Some(false);
    let mut rolled_back = false;
    let mut rollback_output = None;

    if needs_rollback {
        if let Some(steps) = plan.undo.as_ref().and_then(UndoAction::to_steps) {
            let mut rb_out = Vec::new();
            let mut rb_ok = true;
            for step in &steps {
                let (c, text) = exec(step);
                rb_out.push(text);
                if c != 0 {
                    rb_ok = false;
                    break;
                }
            }
            rolled_back = rb_ok;
            rollback_output = Some(rb_out.join("\n"));
        }
    }

    Ok(AiFixOutcome {
        attempt,
        execution,
        verified,
        rolled_back,
        rollback_output,
    })
}

fn compute_app_data_move_paths(
    os: OsKind,
    home_dir: &Path,
    app: &str,
    kind: AppDataKind,
    now_unix: i64,
) -> (String, String) {
    let base: PathBuf = match (os, kind) {
        (OsKind::Windows, AppDataKind::Cache) => home_dir.join("AppData").join("Local").join(app).join("Cache"),
        (OsKind::Windows, AppDataKind::Settings) => home_dir.join("AppData").join("Roaming").join(app),
        (_, AppDataKind::Cache) => home_dir.join(".cache").join(app),
        (_, AppDataKind::Settings) => home_dir.join(".config").join(app),
    };
    let src = base.to_string_lossy().into_owned();
    let dst = format!("{src}.osmund-doctor-{now_unix}");
    (src, dst)
}

fn is_safe_app_folder_name(app: &str) -> bool {
    const PROTECTED_APPS: &[&str] = &[
        "hypr",
        "systemd",
        "autostart",
        "ssh",
        "gnupg",
        "osmund",
        "obuntu",
        "polkit",
        "dbus",
        "pam",
        "keyring",
    ];
    let low = app.to_ascii_lowercase();
    (2..=60).contains(&app.len())
        && !app.contains("..")
        && !PROTECTED_APPS.contains(&low.as_str())
        && app
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'+' | b'-'))
}

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| (*x).to_string()).collect()
}
