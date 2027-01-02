//! What your own tools' settings, outside the project, say about files in it: a global git setting or a hook in your AI
//! tool's own settings may name a file by a path that starts in whatever project is open. Then that project is for the
//! computer only.
//!
//! Only which settings file it is ever leaves here, never what is in it. What can't be worked out counts as naming one.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

/// Where the project is, and what is about to change in it.
pub struct Project<'a> {
    pub root: &'a Path,
    pub home: &'a Path,
    pub changed: Vec<&'a str>,
    /// Where git runs things: the top of the repository, or the project
    pub top: PathBuf,
}

/// The first setting of your own that names a file of this project, for a person to find.
pub fn names_a_file(root: &Path, home: &Path, changed: Vec<&str>) -> Result<Option<String>, String> {
    let git = |args: &[&str]| {
        Command::new("git").arg("-C").arg(root).args(args).stdin(Stdio::null()).output().map_err(|e| format!("git didn't start: {e}"))
    };
    let top = git(&["rev-parse", "--show-toplevel"])?;
    let top = Some(String::from_utf8_lossy(&top.stdout).trim_end_matches('\n').to_string()).filter(|t| !t.is_empty()).map(PathBuf::from);
    let p = Project { root, home, changed, top: top.unwrap_or_else(|| root.to_path_buf()) };
    let set = git(&["config", "--null", "--show-scope", "--list"])?;
    if !set.status.success() {
        return Err("git's settings can't be read, so nobody can say what they run".into());
    }
    let set = String::from_utf8_lossy(&set.stdout).into_owned();
    let mut set = set.split('\0');
    while let (Some(scope), Some(pair)) = (set.next(), set.next()) {
        let (key, value) = pair.split_once('\n').unwrap_or((pair, ""));
        if !matches!(scope, "local" | "worktree") && runs(key) && p.named_by(command_of(key, value)) {
            return Ok(Some(format!("git's {scope} setting {key}")));
        }
    }
    for f in files(home) {
        if p.named_in(&f) {
            let f = f.strip_prefix(home).map(|r| format!("~/{}", r.display())).unwrap_or_else(|_| f.display().to_string());
            return Ok(Some(f));
        }
    }
    Ok(None)
}

/// A git setting whose value is a program, or a place with programs.
fn runs(key: &str) -> bool {
    const LAST: [&str; 34] = [
        "command", "cmd", "driver", "clean", "smudge", "process", "textconv", "external", "helper", "program", "defaultkeycommand", "editor", "pager",
        "askpass", "sshcommand", "gitproxy", "fsmonitor", "hookspath", "attributesfile", "alternaterefscommand", "difffilter", "path", "update", "templatedir",
        "packobjectshook", "uploadpack", "receivepack", "browser", "sendmailcmd", "tocmd", "cccmd", "headercmd", "smtpserver", "postimagecommand",
    ];
    let key = key.to_lowercase();
    let (first, last) = (key.split('.').next().unwrap_or(""), key.rsplit('.').next().unwrap_or(""));
    // An `include` starts from the settings file it is in
    matches!(first, "alias" | "pager") || (LAST.contains(&last) && !first.starts_with("include"))
}

/// An alias is a git command, unless it starts with `!`. In `git add .` the dot isn't a program.
fn command_of<'a>(key: &str, value: &'a str) -> &'a str {
    if key.to_lowercase().starts_with("alias.") && !value.starts_with('!') { "" } else { value }
}

impl Project<'_> {
    /// Does this command, as a shell or a program would read it, name something in the project?
    fn named_by(&self, command: &str) -> bool {
        // Variables whose place we know: not in the project, or the home folder
        let mut text = command.replace('\\', "");
        for (name, is) in [("HOME", self.home.to_string_lossy().as_ref()), ("CLAUDE_PLUGIN_ROOT", "/-"), ("CLAUDE_CONFIG_DIR", "/-"), ("XDG_CONFIG_HOME", "/-"), ("XDG_DATA_HOME", "/-"),
                           ("XDG_CACHE_HOME", "/-"), ("XDG_RUNTIME_DIR", "/-"), ("extensionPath", "/-"), ("USER", "-")] {
            text = text.replace(&format!("${{{name}}}"), is).replace(&format!("${name}/"), &format!("{is}/")).replace(&format!("${name}\""), &format!("{is}\""));
        }
        // Quotes join what is beside them: "$X"/y is one word
        let text: String = text.trim_start_matches('!').chars().filter(|c| !matches!(c, '"' | '\'')).collect();
        // A place that is worked out when it runs
        let mut last = ' ';
        for c in text.chars() {
            if c == '/' && matches!(last, ')' | '}' | '`') {
                return true;
            }
            last = c;
        }
        let git = text.trim_start().starts_with("git ");
        text.split(|c: char| c.is_whitespace() || ";|&<>(){}=,`".contains(c)).any(|w| !(w.is_empty() || (git && matches!(w, "." | ".."))) && self.names(w))
    }

    fn names(&self, word: &str) -> bool {
        if word.contains("://") {
            return false;
        }
        if let Some(rest) = word.strip_prefix("~/") {
            return self.holds(&self.home.join(rest));
        }
        if word.starts_with('/') {
            return self.holds(Path::new(word));
        }
        // `$DIR/x`, where nobody knows what DIR is
        if word.contains('$') && word.contains('/') {
            return true;
        }
        if let Some(i) = word.find(['*', '?', '[']) {
            return word.contains(['.', '/']) || (i > 0 && self.names(&word[..i]));
        }
        let mut w = word;
        while let Some(rest) = w.strip_prefix("./").or_else(|| w.strip_prefix("../")) {
            w = rest;
        }
        let w = w.trim_end_matches('/');
        if w.is_empty() {
            return true;
        }
        // -fFILE, as well as FILE
        let joined = w.strip_prefix('-').and_then(|r| r.char_indices().nth(1).map(|(i, _)| &r[i..]));
        [Some(w), joined].into_iter().flatten().any(|w| {
            self.changed.iter().any(|c| *c == w || c.ends_with(&format!("/{w}")) || c.starts_with(&format!("{w}/")) || c.contains(&format!("/{w}/")))
                || [self.root, &self.top].iter().any(|d| fs::symlink_metadata(d.join(w)).is_ok())
        })
    }

    /// A full path that lies in the project, also by a link.
    fn holds(&self, path: &Path) -> bool {
        let inside = |p: &Path| p.starts_with(self.root) || p.starts_with(&self.top);
        // The home folder itself may be a repository, for settings files. That doesn't make everything in it this project's
        if self.home.starts_with(&self.top) && self.top != self.root {
            return path.starts_with(self.root) || fs::canonicalize(path).is_ok_and(|p| p.starts_with(self.root));
        }
        inside(path) || fs::canonicalize(path).is_ok_and(|p| inside(&p))
    }

    fn named_in(&self, file: &Path) -> bool {
        const MOST: u64 = 64 * 1024 * 1024;
        match fs::metadata(file) {
            Ok(m) if m.is_file() && m.len() <= MOST => {}
            Ok(m) => return m.is_file(),
            Err(e) => return e.kind() != std::io::ErrorKind::NotFound && e.kind() != std::io::ErrorKind::NotADirectory,
        }
        let mut text = String::new();
        let Ok(mut f) = fs::File::open(file) else { return true };
        if f.by_ref().take(MOST).read_to_string(&mut text).is_err() {
            return true;
        }
        match file.extension().and_then(|e| e.to_str()) {
            // No need to understand the rest of it: every text in it counts
            Some("toml") => strings(&text).iter().any(|s| self.named_by(s)),
            Some("md") => text.lines().filter_map(|l| l.trim_start_matches([' ', '-', '\t']).strip_prefix("command:")).any(|c| self.named_by(c)),
            _ if text.trim().is_empty() => false,
            _ => match serde_json::from_str::<Value>(&plain_json(&text)) {
                Ok(v) => self.json(&v, false),
                Err(_) => true,
            },
        }
    }

    /// `says`: what is here belongs to a name that stands for something to run or to read.
    fn json(&self, v: &Value, says: bool) -> bool {
        match v {
            Value::String(s) => says && self.named_by(s),
            Value::Array(a) => a.iter().any(|v| self.json(v, says && !v.is_object())),
            Value::Object(o) => o.iter().any(|(k, v)| match (k.as_str(), v) {
                // Claude Code keeps what you set for each project in one file
                ("projects", Value::Object(all)) => all.iter().any(|(at, v)| self.root.starts_with(at) && self.json(v, false)),
                ("env" | "environment", Value::Object(all)) => all.values().any(|v| self.json(v, true)),
                _ => self.json(v, tells(k)),
            }),
            _ => false,
        }
    }
}

fn tells(key: &str) -> bool {
    const ENDS: [&str; 20] = [
        "command", "commands", "args", "cmd", "script", "helper", "refresh", "export", "program", "exec", "run", "entry", "bash", "powershell", "notify", "plugin", "plugins",
        "instructions", "filename", "path",
    ];
    let key = key.to_lowercase();
    ENDS.iter().any(|e| key.ends_with(e))
}

/// Without comments, and without a comma before a closing bracket: editors allow both.
fn plain_json(text: &str) -> String {
    let (mut out, mut it, mut quoted) = (String::with_capacity(text.len()), text.trim_start_matches('\u{feff}').chars().peekable(), false);
    while let Some(c) = it.next() {
        if quoted {
            out.push(c);
            match c {
                '\\' => out.extend(it.next()),
                '"' => quoted = false,
                _ => {}
            }
            continue;
        }
        match (c, it.peek()) {
            ('/', Some('/')) => while it.next_if(|c| *c != '\n').is_some() {},
            ('/', Some('*')) => {
                it.next();
                let mut last = ' ';
                for c in it.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
            }
            (']' | '}', _) => {
                let end = out.trim_end().len();
                if out[..end].ends_with(',') {
                    out.truncate(end - 1);
                }
                out.push(c);
            }
            _ => {
                quoted = c == '"';
                out.push(c);
            }
        }
    }
    out
}

/// Every quoted text in a TOML file.
fn strings(text: &str) -> Vec<String> {
    let (mut out, mut it) = (Vec::new(), text.chars().peekable());
    while let Some(c) = it.next() {
        match c {
            '#' => while it.next_if(|c| *c != '\n').is_some() {},
            '"' | '\'' => {
                let mut s = String::new();
                let mut n = 1;
                while n < 3 && it.next_if_eq(&c).is_some() {
                    n += 1;
                }
                if n == 2 {
                    continue;
                }
                let mut end = 0;
                while let Some(d) = it.next() {
                    if d == c {
                        end += 1;
                        if end == n {
                            break;
                        }
                        continue;
                    }
                    end = 0;
                    s.push(d);
                    if d == '\\' && c == '"' {
                        s.extend(it.next());
                    }
                }
                out.push(s);
            }
            _ => {}
        }
    }
    out
}

/// Your AI tools' and editors' own settings, for each account.
fn files(home: &Path) -> Vec<PathBuf> {
    const CLAUDE: [&str; 3] = ["settings.json", "settings.local.json", ".claude.json"];
    const HOME: [&str; 31] = [
        ".claude.json", ".codex/config.toml", ".codex/hooks.json", ".gemini/settings.json", ".gemini/antigravity/mcp_config.json", ".cursor/hooks.json", ".cursor/mcp.json",
        ".config/opencode/opencode.json", ".config/opencode/opencode.jsonc", ".config/opencode/config.json", ".grok/config.toml", ".grok/user-settings.json", ".grok/settings.json",
        ".kiro/settings/mcp.json", ".codeium/windsurf/mcp_config.json", ".codeium/windsurf/hooks.json", ".config/zed/settings.json", ".config/zed/tasks.json", ".config/mise/config.toml",
        ".config/Code/User/settings.json", ".config/Code/User/tasks.json", ".config/Code/User/mcp.json", ".config/VSCodium/User/settings.json", ".config/VSCodium/User/tasks.json",
        ".config/VSCodium/User/mcp.json", ".config/Cursor/User/settings.json", ".config/Cursor/User/tasks.json", ".config/Cursor/User/mcp.json", ".config/Windsurf/User/settings.json",
        ".config/Windsurf/User/tasks.json", ".config/Windsurf/User/mcp.json",
    ];
    let mut out: Vec<PathBuf> = ["claude-code/managed-settings.json", "claude-code/managed-mcp.json", "codex/config.toml", "gemini-cli/settings.json"].iter().map(|f| Path::new("/etc").join(f)).collect();
    below(Path::new("/etc/claude-code/managed-settings.d"), 1, &["json"], &mut out);
    let mut claude = vec![home.join(".claude")];
    claude.extend(std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from));
    let mut homes = vec![home.to_path_buf()];
    // The hub's further accounts have a folder each: a tool's settings folder, or a home folder for it
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".local/share"));
    for ours in ["obuntu", "osmund"] {
        for one in fs::read_dir(data.join(ours).join("ai-accounts")).into_iter().flatten().flatten().map(|e| e.path()) {
            let inner: Vec<PathBuf> = fs::read_dir(&one).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
            for d in inner.into_iter().chain([one]) {
                out.extend(["config.toml", "hooks.json"].map(|f| d.join(f)));
                claude.push(d.clone());
                claude.push(d.join(".claude"));
                homes.push(d);
            }
        }
    }
    for h in &homes {
        out.extend(HOME.iter().map(|f| h.join(f)));
        below(&h.join(".gemini/extensions"), 2, &["json"], &mut out);
        below(&h.join(".kiro/agents"), 1, &["json"], &mut out);
    }
    for c in &claude {
        out.extend(CLAUDE.iter().map(|f| c.join(f)));
        for d in ["agents", "commands", "skills", "rules"] {
            below(&c.join(d), 4, &["md"], &mut out);
        }
        // Of a plugin, what says what it runs
        let mut all = Vec::new();
        below(&c.join("plugins"), 8, &["json"], &mut all);
        out.extend(all.into_iter().filter(|f| f.file_name().is_some_and(|n| ["hooks.json", "plugin.json", ".mcp.json", ".lsp.json"].iter().any(|w| n == *w))));
    }
    out
}

fn below(dir: &Path, deep: usize, ends: &[&str], out: &mut Vec<PathBuf>) {
    for p in fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
        if p.is_dir() {
            if deep > 1 && !p.ends_with("node_modules") {
                below(&p, deep - 1, ends, out);
            }
        } else if p.extension().is_some_and(|e| ends.iter().any(|w| e == *w)) {
            out.push(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn project<R>(f: impl FnOnce(&Project) -> R) -> R {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let t = std::env::temp_dir().join(format!("osmund-own-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
        fs::create_dir_all(t.join("code/shop/docs")).unwrap();
        let t = fs::canonicalize(t).unwrap();
        fs::write(t.join("code/shop/docs/a"), "").unwrap();
        let root = t.join("code/shop");
        let r = f(&Project { root: &root, home: &t, changed: vec!["lib/new.py"], top: root.clone() });
        fs::remove_dir_all(t).unwrap();
        r
    }

    #[test]
    fn commands_that_name_a_file_here() {
        project(|p| {
            for yes in ["sh docs/a", "./docs/a", "python3 lib/new.py", "cd lib && python3 new.py", "x --config=docs/a", "x -fdocs/a", "sh \"docs\"/a", "$DIR/a", "$(pwd)/a", "${X}/a", "\"$X\"/a",
                        "`pwd`/a", "sh *.sh", "node .", "~/code/shop/docs/a", "$HOME/code/shop/docs/a", "sh docs\\/a", "true;docs/a"] {
                assert!(p.named_by(yes), "{yes}");
            }
            for no in ["", "git-lfs filter-process", "git-lfs smudge -- %f", "less -FRX", "~/.claude/line.sh", "$HOME/bin/x y", "/usr/bin/gh auth git-credential", "!git add . && git commit", "npx -y @org/server",
                       "${CLAUDE_PLUGIN_ROOT}/docs/a", "\"$HOME\"/bin/x", "curl https://x.test/docs/a", "delta --dark"] {
                assert!(!p.named_by(no), "{no}");
            }
        });
    }

    #[test]
    fn settings_of_tools() {
        project(|p| {
            let root = p.root.display().to_string();
            for (v, yes) in [
                (json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": "sh docs/a"}]}]}}), true),
                (json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": "~/.claude/a.sh"}]}]}, "note": "docs/a"}), false),
                (json!({"mcpServers": {"x": {"command": "node", "args": ["docs/a"]}}}), true),
                (json!({"env": {"X": "docs/a"}}), true),
                (json!({"apiKeyHelper": "docs/a"}), true),
                (json!({"projects": {(root): {"mcpServers": {"x": {"command": "docs/a"}}}, "/other": {}}}), true),
                (json!({"projects": {"/other": {"mcpServers": {"x": {"command": "docs/a"}}}}}), false),
            ] {
                assert_eq!(p.json(&v, false), yes, "{v}");
            }
            let f = p.home.join("x.json");
            for (text, yes) in [("// c\n{\"a\": \"//\", /* x */ \"b\": [1,],}", false), ("{\"command\": \"docs/a\",}", true), ("{", true), ("", false)] {
                fs::write(&f, text).unwrap();
                assert_eq!(p.named_in(&f), yes, "{text}");
            }
            let f = p.home.join("x.toml");
            for (text, yes) in [("model = \"m\" # \"docs/a\"\nnotify = [\"python3\", 'docs/a']", true), ("a = \"\"\nb = \"\"\"\nx docs/a\"\"\"", true), ("a = \"\"\nb = 'c'", false)] {
                fs::write(&f, text).unwrap();
                assert_eq!(p.named_in(&f), yes, "{text}");
            }
            assert!(!p.named_in(&p.home.join("none.json")));
        });
    }
}
