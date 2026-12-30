//! Fast fuzzy launcher scoring, comprehensive Windows app indexing models,
//! launch frecency, built-in OSmund actions, and safe expression calculator
//! (`= 12 * 34 + 5`) for `obuntu-win-shell.exe`'s native `Alt+Space` command palette
//! and shared Quickshell `MenuOverlay.qml`.

use crate::theme::ThemeCatalog;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

pub const INSTALLED_APPS_SCHEMA: &str = "osmund.installed-apps/v1";
pub const LAUNCHER_FRECENCY_SCHEMA: &str = "osmund.launcher-frecency/v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppLaunchKind {
    File,
    Aumid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppIndexSource {
    StartMenu,
    AppsFolder,
    AppPaths,
    LocalPrograms,
    Desktop,
    PathBin,
}

impl AppIndexSource {
    /// Higher value wins when deduplicating the same app across multiple Windows sources.
    #[inline]
    pub const fn priority(self) -> u8 {
        match self {
            Self::StartMenu => 60,
            Self::AppsFolder => 50,
            Self::AppPaths => 40,
            Self::LocalPrograms => 30,
            Self::Desktop => 20,
            Self::PathBin => 10,
        }
    }

    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::StartMenu => "Start Menu",
            Self::AppsFolder => "Store / MSIX App",
            Self::AppPaths => "Installed App",
            Self::LocalPrograms => "User Program",
            Self::Desktop => "Desktop Shortcut",
            Self::PathBin => "CLI / Tool",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexedApp {
    pub id: String,
    pub name: String,
    pub exec: String,
    pub launch_kind: AppLaunchKind,
    pub source: AppIndexSource,
    #[serde(default)]
    pub subtitle: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub category: String,
}

impl IndexedApp {
    pub fn to_palette_item(&self) -> PaletteItem {
        let action = match self.launch_kind {
            AppLaunchKind::File => PaletteAction::LaunchFile(self.exec.clone()),
            AppLaunchKind::Aumid => PaletteAction::LaunchAumid(self.exec.clone()),
        };
        let subtitle = if !self.subtitle.is_empty() {
            self.subtitle.clone()
        } else {
            self.source.label().to_string()
        };
        PaletteItem {
            title: self.name.clone(),
            subtitle,
            category: "App".into(),
            action,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledAppIndex {
    pub schema: String,
    pub updated_unix: u64,
    pub apps: Vec<IndexedApp>,
}

impl Default for InstalledAppIndex {
    fn default() -> Self {
        Self {
            schema: INSTALLED_APPS_SCHEMA.into(),
            updated_unix: 0,
            apps: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrecencyEntry {
    pub count: u32,
    pub last_unix: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchFrecency {
    pub schema: String,
    #[serde(default)]
    pub entries: BTreeMap<String, FrecencyEntry>,
}

impl Default for LaunchFrecency {
    fn default() -> Self {
        Self {
            schema: LAUNCHER_FRECENCY_SCHEMA.into(),
            entries: BTreeMap::new(),
        }
    }
}

impl LaunchFrecency {
    pub fn record_launch(&mut self, id: &str, now_unix: u64) {
        let key = id.trim().to_ascii_lowercase();
        if key.is_empty() {
            return;
        }
        let entry = self.entries.entry(key).or_insert(FrecencyEntry {
            count: 0,
            last_unix: now_unix,
        });
        entry.count = entry.count.saturating_add(1);
        entry.last_unix = now_unix;
    }

    /// Returns a bounded frecency tie-breaker/boost (`0..=1_500`) using time-decayed launch count.
    pub fn bonus(&self, id: &str, now_unix: u64) -> i32 {
        let key = id.trim().to_ascii_lowercase();
        let Some(entry) = self.entries.get(&key) else {
            return 0;
        };
        let age_days = now_unix.saturating_sub(entry.last_unix) as f64 / 86_400.0;
        let decayed = (entry.count as f64) / (1.0 + age_days * 0.35);
        ((decayed * 180.0).round() as i32).clamp(0, 1_500)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteAction {
    LaunchFile(String),
    LaunchAumid(String),
    SwitchTheme(String),
    BuiltIn(String),
    CopyCalcResult(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteItem {
    pub title: String,
    pub subtitle: String,
    pub category: String,
    pub action: PaletteAction,
}

impl PaletteItem {
    /// Stable identifier used for frecency persistence.
    pub fn frecency_key(&self) -> String {
        match &self.action {
            PaletteAction::LaunchFile(p) => format!("file:{}", p.to_ascii_lowercase()),
            PaletteAction::LaunchAumid(a) => format!("aumid:{}", a.to_ascii_lowercase()),
            PaletteAction::SwitchTheme(id) => format!("theme:{}", id.to_ascii_lowercase()),
            PaletteAction::BuiltIn(id) => format!("builtin:{}", id.to_ascii_lowercase()),
            PaletteAction::CopyCalcResult(_) => "calc".into(),
        }
    }
}

/// Returns `true` for Windows noise executables/shortcuts (uninstallers, updaters,
/// crash handlers, helper binaries, and redistributables) that should never clutter app search.
pub fn is_noise_app_name(name: &str, exec: &str) -> bool {
    let n = name.trim().to_ascii_lowercase();
    let e = exec.trim().to_ascii_lowercase();
    if n.is_empty() {
        return true;
    }
    let noise_terms = [
        "uninstall",
        "unins0",
        "squirrel",
        "crashpad",
        "breakpad",
        "vcredist",
        "vc_redist",
        "dxsetup",
        "directx",
        "elevate",
        "crashreporter",
        "crash_reporter",
        "bugreport",
        "updater",
        "autoupdate",
        "notification_helper",
        "chrome_proxy",
        "chrome_pwa_launcher",
        "edge_proxy",
    ];
    for term in noise_terms {
        if n.contains(term) || e.contains(term) {
            return true;
        }
    }
    let file_name = e.rsplit(['\\', '/']).next().unwrap_or(&e);
    let exe_stem = file_name
        .strip_suffix(".exe")
        .or_else(|| file_name.strip_suffix(".lnk"))
        .or_else(|| file_name.strip_suffix(".url"))
        .unwrap_or(file_name);
    matches!(
        exe_stem,
        "update" | "setup" | "installer" | "helper" | "maintenancetool" | "stub"
    ) || exe_stem.ends_with("helper")
        || exe_stem.ends_with("_helper")
        || exe_stem.ends_with("-helper")
}

/// Normalizes an app display name for deduplication (strips trailing version numbers,
/// architecture tags like `(x64)`, and punctuation).
pub fn normalize_app_key(name: &str) -> String {
    let mut s = name.trim().to_ascii_lowercase();
    for suffix in [" (x64)", " (64-bit)", " (x86)", " (32-bit)", " (user)", " (system)"] {
        if let Some(stripped) = s.strip_suffix(suffix) {
            s = stripped.trim().to_string();
        }
    }
    s.chars().filter(|c| c.is_ascii_alphanumeric()).collect()
}

/// Filters noise entries and deduplicates apps across all Windows sources,
/// preferring `StartMenu > AppsFolder > AppPaths > LocalPrograms > Desktop > PathBin`.
pub fn deduplicate_and_filter_apps(apps: Vec<IndexedApp>) -> Vec<IndexedApp> {
    let mut by_name: HashMap<String, IndexedApp> = HashMap::with_capacity(apps.len());
    let mut seen_exec: HashMap<String, String> = HashMap::with_capacity(apps.len());

    for app in apps {
        if is_noise_app_name(&app.name, &app.exec) {
            continue;
        }
        let name_key = normalize_app_key(&app.name);
        if name_key.is_empty() {
            continue;
        }
        let exec_key = app.exec.trim().to_ascii_lowercase();

        // If another entry already points to the exact same executable/AUMID, keep the higher-priority one.
        if let Some(existing_name_key) = seen_exec.get(&exec_key).cloned() {
            if let Some(existing) = by_name.get(&existing_name_key) {
                if app.source.priority() <= existing.source.priority() {
                    continue;
                }
            }
            by_name.remove(&existing_name_key);
        }

        let replace = match by_name.get(&name_key) {
            None => true,
            Some(existing) => app.source.priority() > existing.source.priority(),
        };
        if replace {
            seen_exec.insert(exec_key, name_key.clone());
            by_name.insert(name_key, app);
        }
    }

    let mut out: Vec<IndexedApp> = by_name.into_values().collect();
    out.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| b.source.priority().cmp(&a.source.priority()))
    });
    out
}

/// Extracts launchable `(display_name, aumid)` pairs from a UWP/MSIX `AppxManifest.xml`.
/// Pure Rust parser (zero PowerShell startup latency, unit-tested on Linux & Windows).
pub fn parse_appx_manifest_apps(xml: &str, package_family_name: &str) -> Vec<(String, String)> {
    if package_family_name.trim().is_empty() {
        return Vec::new();
    }
    let pkg_display = extract_xml_tag_text(xml, "DisplayName")
        .filter(|s| !s.starts_with("ms-resource:"))
        .unwrap_or_default();

    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<Application ") {
        rest = &rest[start..];
        let end = rest
            .find("</Application>")
            .map(|i| i + "</Application>".len())
            .or_else(|| rest.find("/>").map(|i| i + 2))
            .unwrap_or(rest.len());
        let block = &rest[..end];
        rest = &rest[end..];

        // Skip hidden background/protocol-only entries
        if block.contains("AppListEntry=\"none\"") || block.contains("AppListEntry='none'") {
            continue;
        }
        let Some(app_id) = extract_xml_attr(block, "Id") else {
            continue;
        };
        if app_id.trim().is_empty() {
            continue;
        }
        let visual_name = extract_xml_attr(block, "DisplayName")
            .filter(|s| !s.starts_with("ms-resource:"))
            .or_else(|| {
                extract_xml_attr(block, "ShortName").filter(|s| !s.starts_with("ms-resource:"))
            });
        let display_name = visual_name
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                if !pkg_display.trim().is_empty() {
                    Some(pkg_display.clone())
                } else {
                    None
                }
            })
            .unwrap_or_else(|| friendly_package_name(package_family_name));

        if !display_name.trim().is_empty() {
            out.push((
                display_name.trim().to_string(),
                format!("{package_family_name}!{app_id}"),
            ));
        }
    }
    out
}

fn extract_xml_tag_text(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)?;
    Some(xml[start..start + end].trim().to_string())
}

fn extract_xml_attr(block: &str, attr: &str) -> Option<String> {
    for quote in ['"', '\''] {
        let needle = format!("{attr}={quote}");
        if let Some(pos) = block.find(&needle) {
            let after = &block[pos + needle.len()..];
            if let Some(end) = after.find(quote) {
                return Some(after[..end].to_string());
            }
        }
    }
    None
}

fn friendly_package_name(package_family_name: &str) -> String {
    let base = package_family_name
        .split('_')
        .next()
        .unwrap_or(package_family_name);
    let last_seg = base.rsplit('.').next().unwrap_or(base);
    let mut out = String::with_capacity(last_seg.len() + 4);
    for (i, ch) in last_seg.chars().enumerate() {
        if i > 0 && ch.is_uppercase() {
            out.push(' ');
        }
        out.push(ch);
    }
    out
}

/// Returns `true` if a query explicitly asks to install or get new apps.
pub fn has_install_intent(query: &str) -> bool {
    let ql = query.trim().to_ascii_lowercase();
    if ql.is_empty() {
        return false;
    }
    ql.starts_with("install ")
        || ql == "install"
        || ql.contains(" install")
        || ql.contains("get app")
        || ql.contains("winget")
        || ql.contains("download ")
        || ql.contains("choose browser")
}

/// Returns `true` if a palette item is an install/browser-picker action that should stay
/// hidden during normal app searches (unless the user explicitly types `install ...`).
pub fn is_install_palette_item(item: &PaletteItem) -> bool {
    if item.category == "App" {
        return false;
    }
    match &item.action {
        PaletteAction::BuiltIn(cmd) if matches!(cmd.as_str(), "browser_pick" | "install_apps") => {
            true
        }
        _ => {
            let tl = item.title.trim().to_ascii_lowercase();
            tl.starts_with("install ") || tl.starts_with("get apps")
        }
    }
}

pub fn load_app_index(path: &Path) -> Option<InstalledAppIndex> {
    let raw = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

pub fn save_app_index(path: &Path, index: &InstalledAppIndex) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(index).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })
}

pub fn load_frecency(path: &Path) -> LaunchFrecency {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_frecency(path: &Path, frecency: &LaunchFrecency) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(frecency).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })
}

/// Returns the canonical `installed-apps.json` paths (state root + `~/.config/osmund/` for QML).
pub fn canonical_app_index_paths(state_root: &Path) -> Vec<PathBuf> {
    let mut paths = vec![state_root.join("current").join("installed-apps.json")];
    if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
        let qml_path = PathBuf::from(home)
            .join(".config")
            .join("osmund")
            .join("installed-apps.json");
        if qml_path != paths[0] {
            paths.push(qml_path);
        }
    }
    paths
}

/// Zero-allocation ASCII subsequence fuzzy scorer given a pre-lowercased query slice.
/// Uses single-pass first-char rejection so non-matching candidates bail in ~15 ns.
#[inline]
fn fuzzy_score_ascii_lower(q: &[u8], candidate: &str) -> Option<i32> {
    if q.is_empty() {
        return Some(1);
    }
    let cb = candidate.as_bytes();
    let clen = cb.len();
    let qlen = q.len();
    if qlen > clen {
        return None;
    }

    let first = q[0];
    let first_upper = first.to_ascii_uppercase();
    let limit = clen - qlen;

    // Fast locate first occurrence of q[0]; if absent in [0..=limit], impossible to match!
    let mut first_pos = None;
    let mut i = 0usize;
    while i <= limit {
        let b = cb[i];
        if b == first || b == first_upper {
            first_pos = Some(i);
            break;
        }
        i += 1;
    }
    let first_pos = first_pos?;

    // Check exact & prefix ONLY when first_pos == 0
    if first_pos == 0 && cb[..qlen].iter().zip(q.iter()).all(|(&a, &b)| a.to_ascii_lowercase() == b) {
        if clen == qlen {
            return Some(10_000);
        }
        return Some(5_000 - clen as i32);
    }

    // Dual-anchor contiguous substring search starting at first_pos
    let last_idx = qlen - 1;
    let last = q[last_idx];
    let last_upper = last.to_ascii_uppercase();
    let mut pos = first_pos;
    while pos <= limit {
        let b0 = cb[pos];
        if b0 == first || b0 == first_upper {
            let bl = cb[pos + last_idx];
            if bl == last || bl == last_upper {
                let mut ok = true;
                let mut j = 1;
                while j < last_idx {
                    if cb[pos + j].to_ascii_lowercase() != q[j] {
                        ok = false;
                        break;
                    }
                    j += 1;
                }
                if ok {
                    return Some(2_500 - pos as i32 * 10 - clen as i32);
                }
            }
        }
        pos += 1;
    }

    // Subsequence match starting directly from first_pos
    let mut score = 10i32;
    if first_pos == 0 || matches!(cb[first_pos - 1], b' ' | b'-' | b'_' | b':') {
        score += 20;
    }
    let mut prev_match = first_pos;
    let mut ci = first_pos + 1;
    for &qb in &q[1..] {
        let qb_up = qb.to_ascii_uppercase();
        let mut found = None;
        while ci < clen {
            let idx = ci;
            ci += 1;
            let b = cb[idx];
            if b == qb || b == qb_up {
                found = Some(idx);
                break;
            }
        }
        let idx = found?;
        score += 10;
        if idx == prev_match + 1 {
            score += 15;
        }
        if matches!(cb[idx - 1], b' ' | b'-' | b'_' | b':') {
            score += 20;
        }
        prev_match = idx;
    }
    Some(score - clen as i32)
}

/// Returns a subsequence fuzzy score (higher is better), or `None` if no match.
pub fn fuzzy_score(query: &str, candidate: &str) -> Option<i32> {
    let qt = query.trim();
    if qt.is_empty() {
        return Some(1);
    }
    if qt.is_ascii() && candidate.is_ascii() {
        let mut stack_q = [0u8; 128];
        if qt.len() <= stack_q.len() {
            for (dst, &src) in stack_q.iter_mut().zip(qt.as_bytes().iter()) {
                *dst = src.to_ascii_lowercase();
            }
            return fuzzy_score_ascii_lower(&stack_q[..qt.len()], candidate);
        }
        let owned = qt.to_ascii_lowercase();
        return fuzzy_score_ascii_lower(owned.as_bytes(), candidate);
    }

    let q = qt.to_ascii_lowercase();
    let c = candidate.to_ascii_lowercase();
    if c == q {
        return Some(10_000);
    }
    if c.starts_with(&q) {
        return Some(5_000 - c.len() as i32);
    }
    if let Some(pos) = c.find(&q) {
        return Some(2_500 - pos as i32 * 10 - c.len() as i32);
    }

    let mut score = 0i32;
    let mut prev_match: Option<usize> = None;
    let mut c_chars = c.char_indices();
    for qc in q.chars() {
        let mut found = None;
        for (idx, cc) in c_chars.by_ref() {
            if cc == qc {
                found = Some(idx);
                break;
            }
        }
        let idx = found?;
        score += 10;
        if let Some(prev) = prev_match {
            if idx == prev + 1 {
                score += 15; // consecutive run bonus
            }
        }
        if idx == 0 || matches!(c.as_bytes().get(idx.wrapping_sub(1)), Some(b' ' | b'-' | b'_' | b':')) {
            score += 20; // word boundary bonus
        }
        prev_match = Some(idx);
    }
    Some(score - c.len() as i32)
}

/// Safe recursive-descent arithmetic evaluator for `=2+2*10` calculator queries.
pub fn eval_calc(expr: &str) -> Option<f64> {
    let s = expr.trim().strip_prefix('=').unwrap_or(expr.trim());
    if s.is_empty() {
        return None;
    }
    let tokens = tokenize(s)?;
    let mut pos = 0usize;
    let val = parse_expr(&tokens, &mut pos)?;
    if pos == tokens.len() && val.is_finite() {
        Some(val)
    } else {
        None
    }
}

#[derive(Debug, Clone, Copy)]
enum Tok {
    Num(f64),
    Plus,
    Minus,
    Star,
    Slash,
    LParen,
    RParen,
}

fn tokenize(s: &str) -> Option<Vec<Tok>> {
    let bytes = s.as_bytes();
    let mut i = 0;
    let mut out = Vec::new();
    while i < bytes.len() {
        match bytes[i] {
            b' ' | b'\t' => i += 1,
            b'+' => {
                out.push(Tok::Plus);
                i += 1;
            }
            b'-' => {
                out.push(Tok::Minus);
                i += 1;
            }
            b'*' => {
                out.push(Tok::Star);
                i += 1;
            }
            b'/' => {
                out.push(Tok::Slash);
                i += 1;
            }
            b'(' => {
                out.push(Tok::LParen);
                i += 1;
            }
            b')' => {
                out.push(Tok::RParen);
                i += 1;
            }
            b'0'..=b'9' | b'.' => {
                let start = i;
                while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                    i += 1;
                }
                let n: f64 = s[start..i].parse().ok()?;
                out.push(Tok::Num(n));
            }
            _ => return None,
        }
    }
    Some(out)
}

fn parse_expr(t: &[Tok], pos: &mut usize) -> Option<f64> {
    let mut left = parse_term(t, pos)?;
    while let Some(tok) = t.get(*pos) {
        match tok {
            Tok::Plus => {
                *pos += 1;
                left += parse_term(t, pos)?;
            }
            Tok::Minus => {
                *pos += 1;
                left -= parse_term(t, pos)?;
            }
            _ => break,
        }
    }
    Some(left)
}

fn parse_term(t: &[Tok], pos: &mut usize) -> Option<f64> {
    let mut left = parse_factor(t, pos)?;
    while let Some(tok) = t.get(*pos) {
        match tok {
            Tok::Star => {
                *pos += 1;
                left *= parse_factor(t, pos)?;
            }
            Tok::Slash => {
                *pos += 1;
                let rhs = parse_factor(t, pos)?;
                if rhs == 0.0 {
                    return None;
                }
                left /= rhs;
            }
            _ => break,
        }
    }
    Some(left)
}

fn parse_factor(t: &[Tok], pos: &mut usize) -> Option<f64> {
    match t.get(*pos)? {
        Tok::Minus => {
            *pos += 1;
            Some(-parse_factor(t, pos)?)
        }
        Tok::Plus => {
            *pos += 1;
            parse_factor(t, pos)
        }
        Tok::Num(n) => {
            *pos += 1;
            Some(*n)
        }
        Tok::LParen => {
            *pos += 1;
            let v = parse_expr(t, pos)?;
            match t.get(*pos) {
                Some(Tok::RParen) => {
                    *pos += 1;
                    Some(v)
                }
                _ => None,
            }
        }
        _ => None,
    }
}

/// Returns built-in Obuntu system & theme actions for the native command palette.
pub fn builtin_palette_items() -> Vec<PaletteItem> {
    let mut items = vec![
        PaletteItem {
            title: "Web Browser (Obuntu Choice)".into(),
            subtitle: "Launch your chosen non-Edge browser (Alt+B)".into(),
            category: "Apps".into(),
            action: PaletteAction::BuiltIn("browser".into()),
        },
        PaletteItem {
            title: "Files (Obuntu Flea)".into(),
            subtitle: "Open native Rust file manager & image viewer (Alt+E)".into(),
            category: "Apps".into(),
            action: PaletteAction::BuiltIn("files".into()),
        },
        PaletteItem {
            title: "Notes & Scratchpad (Obuntu)".into(),
            subtitle: "Native Rust text/Markdown editor — replaces Notepad (Alt+Shift+N)".into(),
            category: "Apps".into(),
            action: PaletteAction::BuiltIn("notes".into()),
        },
        PaletteItem {
            title: "Terminal".into(),
            subtitle: "Open terminal window (Alt+Enter)".into(),
            category: "Apps".into(),
            action: PaletteAction::BuiltIn("terminal".into()),
        },
        PaletteItem {
            title: "Performance & Process Killer (Obuntu)".into(),
            subtitle: "Native Rust live RAM/process monitor — replaces Task Manager (Alt+Shift+P)".into(),
            category: "System".into(),
            action: PaletteAction::BuiltIn("perf".into()),
        },
        PaletteItem {
            title: "Shortcut Cheat Sheet (Obuntu)".into(),
            subtitle: "Live keybinding reference overlay (Alt+K)".into(),
            category: "Help".into(),
            action: PaletteAction::BuiltIn("cheatsheet".into()),
        },
        PaletteItem {
            title: "Power & Session Menu (Obuntu)".into(),
            subtitle: "Lock, Sleep, Sign Out, Restart, Shut Down, Restore Explorer (Alt+Shift+E)".into(),
            category: "Session".into(),
            action: PaletteAction::BuiltIn("power".into()),
        },
        PaletteItem {
            title: "AI Control, Pilot & Local MCP (Obuntu)".into(),
            subtitle: "Toggle Computer Control, pause/stop agents, purge Windows AI (Alt+Shift+A)".into(),
            category: "AI".into(),
            action: PaletteAction::BuiltIn("ai_control".into()),
        },
        PaletteItem {
            title: "AI Crash & System Diagnostic (Obuntu Diagnose)".into(),
            subtitle: "Inspect redacted Windows Event Log crashes, shell/watchdog health & RAM".into(),
            category: "AI".into(),
            action: PaletteAction::BuiltIn("ai_diagnose".into()),
        },
        PaletteItem {
            title: "Purge Windows Built-in AI (Copilot/Recall/ClickToDo)".into(),
            subtitle: "Strip all Microsoft AI bloat while keeping Defender & updates intact".into(),
            category: "AI".into(),
            action: PaletteAction::BuiltIn("purge_windows_ai".into()),
        },
        PaletteItem {
            title: "Portable Top Bar Plugins (List / Scaffold)".into(),
            subtitle: "Manage Linux-compatible Obuntu plugins in %LOCALAPPDATA%\\Obuntu\\plugins".into(),
            category: "Plugins".into(),
            action: PaletteAction::BuiltIn("plugins".into()),
        },
        PaletteItem {
            title: "Security Center (Obuntu)".into(),
            subtitle: "Defender, Firewall, Updates, Privacy & Integrity status popup".into(),
            category: "Security".into(),
            action: PaletteAction::BuiltIn("security_center".into()),
        },
        PaletteItem {
            title: "Obuntu Doctor (Health & Bloat Check)".into(),
            subtitle: "Security, RAM, browser & bloat report — replaces Get Help".into(),
            category: "Security".into(),
            action: PaletteAction::BuiltIn("doctor".into()),
        },
        PaletteItem {
            title: "Security & Live-Patch Center (Obuntu)".into(),
            subtitle: "Zero-reboot layers, running-app patching, staged KBs & CE+ SLA (Alt+Shift+U)".into(),
            category: "Security".into(),
            action: PaletteAction::BuiltIn("updates_center".into()),
        },
        PaletteItem {
            title: "Live-Patch All Now — 0 Reboots (Defender, Apps, Obuntu)".into(),
            subtitle: "Apply every zero-reboot layer + stage running apps & Windows Updates".into(),
            category: "Updates".into(),
            action: PaletteAction::BuiltIn("live_patch_now".into()),
        },
        PaletteItem {
            title: "Hot-Swap Obuntu & Flea Binaries (No Reboot)".into(),
            subtitle: "Atomic NTFS rename-in-place upgrade + live WM reload".into(),
            category: "Updates".into(),
            action: PaletteAction::BuiltIn("hotswap_obuntu".into()),
        },
        PaletteItem {
            title: "Choose Browser & Purge Microsoft Edge".into(),
            subtitle: "Interactive browser selector (Zen/Brave/Firefox/LibreWolf/Chromium)".into(),
            category: "Apps".into(),
            action: PaletteAction::BuiltIn("browser_pick".into()),
        },
        PaletteItem {
            title: "Clipboard Privacy & Redactor (RAM-only)".into(),
            subtitle: "Inspect, redact secrets, or wipe clipboard (Alt+Shift+V)".into(),
            category: "Security".into(),
            action: PaletteAction::BuiltIn("clipboard".into()),
        },
        PaletteItem {
            title: "Screenshot to Clipboard (RAM-only)".into(),
            subtitle: "Capture full screen directly to RAM (replaces Snipping Tool)".into(),
            category: "Capture".into(),
            action: PaletteAction::BuiltIn("capture".into()),
        },
        PaletteItem {
            title: "Window Switcher (All Workspaces)".into(),
            subtitle: "Jump to any window across workspaces 1-9 (Alt+Tab)".into(),
            category: "Windows".into(),
            action: PaletteAction::BuiltIn("switcher".into()),
        },
        PaletteItem {
            title: "Trim Idle RAM (EmptyWorkingSet)".into(),
            subtitle: "Reclaim standby working-set RAM immediately".into(),
            category: "System".into(),
            action: PaletteAction::BuiltIn("trim_ram".into()),
        },
        PaletteItem {
            title: "Purge Replaced Windows Bloat & Caches".into(),
            subtitle: "Remove replaced Windows apps & reclaim temp/thumb caches".into(),
            category: "System".into(),
            action: PaletteAction::BuiltIn("purge_replaced".into()),
        },
        PaletteItem {
            title: "Audit: RAM Footprint & CE+ Security".into(),
            subtitle: "Run obuntu-win audit in terminal".into(),
            category: "Security".into(),
            action: PaletteAction::BuiltIn("audit".into()),
        },
        PaletteItem {
            title: "Cycle Window Layout (Dwindle / Master / Float)".into(),
            subtitle: "Switch active tiling layout".into(),
            category: "Windows".into(),
            action: PaletteAction::BuiltIn("cycle_layout".into()),
        },
        PaletteItem {
            title: "Restore Windows Explorer Shell".into(),
            subtitle: "Immediately restore explorer.exe as shell".into(),
            category: "Recovery".into(),
            action: PaletteAction::BuiltIn("restore_shell".into()),
        },
        PaletteItem {
            title: "Preview OSmund Login Greeter".into(),
            subtitle: "Launch instant native Win32/DWM OSmund login greeter preview".into(),
            category: "Session".into(),
            action: PaletteAction::BuiltIn("greeter_preview".into()),
        },
        PaletteItem {
            title: "Optimize Login & Fast Boot".into(),
            subtitle: "Apply OSmund lockscreen, theme.ini, fast-login Winlogon policies & boot tune".into(),
            category: "System".into(),
            action: PaletteAction::BuiltIn("login_setup".into()),
        },
        PaletteItem {
            title: "Lock Screen".into(),
            subtitle: "Lock workstation immediately".into(),
            category: "Session".into(),
            action: PaletteAction::BuiltIn("lock".into()),
        },
        PaletteItem {
            title: "Sign Out".into(),
            subtitle: "Log off current Windows session".into(),
            category: "Session".into(),
            action: PaletteAction::BuiltIn("logoff".into()),
        },
        PaletteItem {
            title: "Restart".into(),
            subtitle: "Reboot Windows".into(),
            category: "Session".into(),
            action: PaletteAction::BuiltIn("reboot".into()),
        },
        PaletteItem {
            title: "Shut Down".into(),
            subtitle: "Power off computer".into(),
            category: "Session".into(),
            action: PaletteAction::BuiltIn("shutdown".into()),
        },
    ];

    if let Ok(catalog) = ThemeCatalog::shared() {
        for (id, t) in &catalog.themes {
            items.push(PaletteItem {
                title: format!("Theme: {}", t.name),
                subtitle: format!("Switch live OSmund theme ({id}, {})", t.mode),
                category: "Theme".into(),
                action: PaletteAction::SwitchTheme(id.clone()),
            });
        }
    }
    items
}

/// Queries `items` and prepends a live calculator result when `query` starts with `=`.
/// Installed apps (`category == "App"`) always rank #1 ahead of built-in actions, and
/// install/get-apps items stay hidden unless the query explicitly asks to install.
pub fn search_palette(query: &str, items: &[PaletteItem], limit: usize) -> Vec<PaletteItem> {
    search_palette_with_frecency(query, items, limit, None, 0)
}

/// Queries `items` with optional persisted launch frecency weighting.
pub fn search_palette_with_frecency(
    query: &str,
    items: &[PaletteItem],
    limit: usize,
    frecency: Option<&LaunchFrecency>,
    now_unix: u64,
) -> Vec<PaletteItem> {
    let mut results = Vec::new();
    let trimmed = query.trim();
    if trimmed.starts_with('=') {
        if let Some(val) = eval_calc(trimmed) {
            let formatted = if (val.fract()).abs() < 1e-9 {
                format!("{}", val as i64)
            } else {
                format!("{:.6}", val)
                    .trim_end_matches('0')
                    .trim_end_matches('.')
                    .to_string()
            };
            results.push(PaletteItem {
                title: format!("= {formatted}"),
                subtitle: "Calculator result (Enter to copy)".into(),
                category: "Calc".into(),
                action: PaletteAction::CopyCalcResult(formatted),
            });
        }
    }

    let allow_install = has_install_intent(trimmed);
    let q_lower = trimmed.to_ascii_lowercase();
    let q_ascii = trimmed.is_ascii();
    let q_bytes = q_lower.as_bytes();

    let mut scored: Vec<(i32, &PaletteItem)> = items
        .iter()
        .filter(|item| allow_install || !is_install_palette_item(item))
        .filter_map(|item| {
            let s_title = if q_ascii && item.title.is_ascii() {
                fuzzy_score_ascii_lower(q_bytes, &item.title)
            } else {
                fuzzy_score(trimmed, &item.title)
            };
            let s_sub = if q_ascii && item.subtitle.is_ascii() {
                fuzzy_score_ascii_lower(q_bytes, &item.subtitle).map(|s| s - 50)
            } else {
                fuzzy_score(trimmed, &item.subtitle).map(|s| s - 50)
            };
            let s_cat = if q_ascii && item.category.is_ascii() {
                fuzzy_score_ascii_lower(q_bytes, &item.category).map(|s| s - 80)
            } else {
                fuzzy_score(trimmed, &item.category).map(|s| s - 80)
            };
            let mut best = s_title.into_iter().chain(s_sub).chain(s_cat).max()?;

            // Installed apps ALWAYS rank #1 ahead of built-ins / themes / actions
            if item.category == "App" && !trimmed.is_empty() {
                best += 20_000;
            }
            if let Some(freq) = frecency {
                best += freq.bonus(&item.frecency_key(), now_unix);
            }
            Some((best, item))
        })
        .collect();

    let need = limit.saturating_sub(results.len());
    if need == 0 {
        return results;
    }
    if scored.len() > need {
        scored.select_nth_unstable_by(need, |a, b| {
            b.0.cmp(&a.0).then_with(|| a.1.title.cmp(&b.1.title))
        });
        scored.truncate(need);
    }
    scored.sort_unstable_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.title.cmp(&b.1.title)));
    for (_, item) in scored {
        results.push(item.clone());
    }
    results
}
