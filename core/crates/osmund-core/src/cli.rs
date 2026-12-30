#![forbid(unsafe_code)]
//! Canonical OSmund CLI command contract matching `core/cli-spec/commands.json`.

use std::fmt;
use std::path::Path;
use std::str::FromStr;

pub const CANONICAL_CLI_NAME: &str = "osmund";
pub const LEGACY_CLI_ALIASES: [&str; 2] = ["obuntu", "obuntu-win"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CliCommand {
    Status,
    Doctor,
    Audit,
    Theme,
    Layout,
    Mcp,
    Computer,
    Ai,
    Snapshot,
}

impl CliCommand {
    pub const ALL: [CliCommand; 9] = [
        CliCommand::Status,
        CliCommand::Doctor,
        CliCommand::Audit,
        CliCommand::Theme,
        CliCommand::Layout,
        CliCommand::Mcp,
        CliCommand::Computer,
        CliCommand::Ai,
        CliCommand::Snapshot,
    ];

    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            CliCommand::Status => "status",
            CliCommand::Doctor => "doctor",
            CliCommand::Audit => "audit",
            CliCommand::Theme => "theme",
            CliCommand::Layout => "layout",
            CliCommand::Mcp => "mcp",
            CliCommand::Computer => "computer",
            CliCommand::Ai => "ai",
            CliCommand::Snapshot => "snapshot",
        }
    }

    #[inline]
    pub const fn description(self) -> &'static str {
        match self {
            CliCommand::Status => {
                "Show OS delta status, RAM/idle metrics, active theme, and security posture."
            }
            CliCommand::Doctor => {
                "Diagnose and repair (--fix) shell, MCP registration, themes, and policies."
            }
            CliCommand::Audit => {
                "Check security settings against the Cyber Essentials controls (--ce-plus) and export a report. Not a certification."
            }
            CliCommand::Theme => {
                "Switch coordinated dark/light themes (osmund theme dark | light | <id>)."
            }
            CliCommand::Layout => {
                "Switch or manage declarative desktop layouts (osmund layout list | set <id> | current | install <url|path> | remove <id>)."
            }
            CliCommand::Mcp => {
                "Start local/computer MCP servers or register across AI clients (osmund mcp register)."
            }
            CliCommand::Computer => {
                "Semantic desktop control & pilot safety commands (observe, stop, resume)."
            }
            CliCommand::Ai => {
                "Local-first LLM planner, hardware probe, and idle-sleep model manager."
            }
            CliCommand::Snapshot => {
                "Manage whole-OS rollback snapshots (Btrfs/Snapper on Linux, restore points on Windows)."
            }
        }
    }
}

impl fmt::Display for CliCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for CliCommand {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "status" => Ok(CliCommand::Status),
            "doctor" => Ok(CliCommand::Doctor),
            "audit" => Ok(CliCommand::Audit),
            "theme" => Ok(CliCommand::Theme),
            "layout" => Ok(CliCommand::Layout),
            "mcp" => Ok(CliCommand::Mcp),
            "computer" => Ok(CliCommand::Computer),
            "ai" => Ok(CliCommand::Ai),
            "snapshot" => Ok(CliCommand::Snapshot),
            other => Err(format!("unknown osmund command: {other}")),
        }
    }
}

/// Normalizes an `argv[0]` path (handling Unix/Windows paths and `.exe` suffix) into a lowercase
/// command stem and checks whether it is `osmund` or one of the transitional legacy aliases.
pub fn is_canonical_or_legacy_cli(argv0: &str) -> bool {
    let trimmed = argv0.trim();
    if trimmed.is_empty() {
        return false;
    }
    // Handle both `/` and `\` separators regardless of host OS.
    let basename = trimmed
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(trimmed);
    let stem = Path::new(basename)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(basename);
    let lower = stem.to_ascii_lowercase();
    lower == CANONICAL_CLI_NAME || LEGACY_CLI_ALIASES.contains(&lower.as_str())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliInvocation {
    pub invoked_as_legacy_alias: bool,
    pub command: CliCommand,
    pub args: Vec<String>,
}

/// Parses an argv slice (`[binary, command, ...args]`) into a canonical `CliInvocation`.
pub fn parse_cli_invocation<I, S>(argv: I) -> Result<CliInvocation, String>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let mut iter = argv.into_iter().map(Into::into);
    let bin = iter
        .next()
        .ok_or_else(|| "missing binary name in argv".to_string())?;
    let basename = bin.rsplit(['/', '\\']).next().unwrap_or(&bin);
    let stem = Path::new(basename)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(basename)
        .to_ascii_lowercase();
    let invoked_as_legacy_alias = LEGACY_CLI_ALIASES.contains(&stem.as_str());

    let cmd_str = iter
        .next()
        .ok_or_else(|| "missing osmund subcommand (expected status|doctor|audit|theme|layout|mcp|computer|ai|snapshot)".to_string())?;
    let command = CliCommand::from_str(&cmd_str)?;
    let args = iter.collect();
    Ok(CliInvocation {
        invoked_as_legacy_alias,
        command,
        args,
    })
}
