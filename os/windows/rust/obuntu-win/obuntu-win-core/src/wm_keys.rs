#![forbid(unsafe_code)]
//! The shortcut list for the Bloodlang window manager (`osmund-wm-win --keys <file>`).
//!
//! The defaults live in this crate and the user's changes in `keys.json` and `user.conf`, none of
//! which that manager knows. So it gets the finished list, rewritten whenever something changes.

use crate::hotkeys::{
    is_protected_windows_combo, load_keys_state, mods_to_hypr_str, resolve_live_bindings, ResolvedBind,
};
use crate::theme::{default_bin_dir, default_state_root};
use crate::wm_config::WmUserConfig;
use std::path::{Path, PathBuf};

/// Our programs, as the shortcuts start them.
pub struct Programs {
    /// Runs the `obuntu-*` commands that menus and shortcuts share with Linux.
    pub cli: PathBuf,
    pub shell: PathBuf,
}

impl Programs {
    fn installed() -> Self {
        let bin = default_bin_dir();
        Self { cli: bin.join("osmund-win.exe"), shell: bin.join("obuntu-win-shell.exe") }
    }
}

/// Writes the current list and returns its path.
pub fn write_wm_keys() -> Result<PathBuf, String> {
    let current = default_state_root().join("current");
    let user = WmUserConfig::load_or_create(&current);
    let (binds, _) = resolve_live_bindings(&load_keys_state(), &user.custom_unbinds, &user.custom_binds);
    let path = current.join("wm-keys.conf");
    let tmp = current.join("wm-keys.conf.tmp");
    // Renamed into place: the manager must never read half a list.
    std::fs::create_dir_all(&current)
        .and_then(|()| std::fs::write(&tmp, render_wm_keys(&binds, &Programs::installed())))
        .and_then(|()| std::fs::rename(&tmp, &path))
        .map_err(|e| format!("write {}: {e}", path.display()))?;
    Ok(path)
}

/// Hyprland `bind` lines for every shortcut the manager can act on.
pub fn render_wm_keys(binds: &[ResolvedBind], programs: &Programs) -> String {
    let mut out = String::from("# Written by OSmund from your shortcuts. Change them in Settings; edits here are lost.\n");
    for b in binds {
        let Some(vk) = b.vk else { continue };
        if b.mouse || is_protected_windows_combo(b.modmask, vk) {
            continue;
        }
        let arg = if b.dispatcher.trim().eq_ignore_ascii_case("exec") {
            exec_command(b.arg.trim(), programs)
        } else {
            b.arg.trim().to_string()
        };
        // One bind is one line, and `#` starts a comment.
        if arg.contains(['\n', '\r', '#']) || b.dispatcher.contains(['\n', '\r', '#', ',']) {
            continue;
        }
        let kind = if b.repeatable { "binde" } else { "bind" };
        out.push_str(&format!(
            "{kind} = {}, {}, {}, {arg}\n",
            mods_to_hypr_str(b.modmask), b.key.trim(), b.dispatcher.trim()
        ));
    }
    out
}

/// The Linux commands in our shortcuts are not programs on Windows; our CLI runs them.
fn exec_command(command: &str, programs: &Programs) -> String {
    let (name, rest) = command.split_once(char::is_whitespace).unwrap_or((command, ""));
    let quoted = |p: &Path| format!("\"{}\"", p.display());
    let line = match name {
        "obuntu-win-shell" | "osmund-win-shell" => format!("{} {rest}", quoted(&programs.shell)),
        "hyprctl" | "hyprlock" | "qs" | "quickshell" => format!("{} linux cmd {command}", quoted(&programs.cli)),
        n if (n.starts_with("obuntu-") || n.starts_with("osmund-")) && !n.contains('.') => {
            format!("{} linux cmd {command}", quoted(&programs.cli))
        }
        _ => command.to_string(),
    };
    line.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hotkeys::{default_windows_catalog, AddedBind, BindIdent, KeyOverride, KeysState};
    use crate::linux_compat::NATIVE_LINUX_SHIMS;

    fn programs() -> Programs {
        Programs { cli: r"C:\Program Files\OSmund\bin\osmund-win.exe".into(), shell: r"C:\O\shell.exe".into() }
    }
    fn lines(state: &KeysState) -> Vec<String> {
        let (b, _) = resolve_live_bindings(state, &[], &[]);
        render_wm_keys(&b, &programs()).lines().skip(1).map(str::to_string).collect()
    }

    #[test]
    fn every_default_shortcut_reaches_the_window_manager() {
        let l = lines(&KeysState::default());
        let usable = default_windows_catalog()
            .iter()
            .filter(|b| !b.mouse && b.vk.is_some_and(|vk| !is_protected_windows_combo(b.modmask, vk)))
            .count();
        assert_eq!(l.len(), usable);
        assert!(usable > 120, "only {usable} shortcuts");
        for want in [
            "bind = SUPER, W, killactive, ",
            r#"bind = SUPER, Space, exec, "C:\Program Files\OSmund\bin\osmund-win.exe" linux cmd obuntu-menu"#,
            r#"bind = SUPER, grave, exec, "C:\O\shell.exe" --switcher"#,
            "binde = SUPER, minus, resizeactive, -40 0",
            "bind = SUPER SHIFT, 3, movetoworkspace, 3",
        ] {
            assert!(l.iter().any(|x| x == want), "missing: {want}");
        }
        // Win+L locks the PC and stays with Windows; the mouse gestures are not keys.
        assert!(!l.iter().any(|x| x.starts_with("bind = SUPER, L,") || x.contains("mouse")));
    }

    #[test]
    fn every_command_in_the_defaults_exists() {
        for b in default_windows_catalog().iter().filter(|b| b.dispatcher == "exec") {
            let name = b.arg.split_whitespace().next().unwrap();
            let known = matches!(name, "hyprctl" | "hyprlock" | "qs" | "obuntu-win-shell" | "osmund-win-shell")
                || NATIVE_LINUX_SHIMS.iter().any(|(shim, _)| *shim == name);
            assert!(known, "{} runs {name}, which is not a command on Windows", b.desc);
        }
    }

    #[test]
    fn the_users_own_changes_are_in_the_list() {
        let orig = |key: &str, dispatcher: &str| BindIdent {
            flags: String::new(), mods: "SUPER".into(), key: key.into(), dispatcher: dispatcher.into(), arg: String::new(),
        };
        let add = |key: &str, arg: &str| AddedBind {
            mods: "SUPER ALT".into(), key: key.into(), dispatcher: "exec".into(), arg: arg.into(),
            desc: String::new(), category: String::new(),
        };
        let l = lines(&KeysState {
            version: 1,
            overrides: vec![
                KeyOverride { orig: orig("W", "killactive"), to: Some("SUPER+F9".into()), disabled: false },
                KeyOverride { orig: orig("T", "togglefloating"), to: None, disabled: true },
            ],
            added: vec![add("F2", r#""C:\My Apps\x.exe" a"#), add("F3", "one\nbind = SUPER, Q, exec, two"), add("F4", "x # y")],
        });
        let has = |s: &str| l.iter().any(|x| x == s);
        assert!(has("bind = SUPER, F9, killactive, ") && !has("bind = SUPER, W, killactive, "));
        assert!(!has("bind = SUPER, T, togglefloating, "));
        assert!(has(r#"bind = SUPER ALT, F2, exec, "C:\My Apps\x.exe" a"#));
        // A line break must not add a second shortcut, and a comment sign must not cut a command short.
        assert!(!l.iter().any(|x| {
            x.contains("exec, two")
                || x.contains("x # y")
                || x.starts_with("bind = SUPER ALT, F3,")
                || x.starts_with("bind = SUPER ALT, F4,")
        }));
    }
}
