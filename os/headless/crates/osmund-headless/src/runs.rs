//! What a project's files can do by themselves, and which folders can't be looked through.
//!
//! One list, for the sandbox ([`crate::dev`]) and for changes an AI made that are about to go into your
//! folder (`osmund-hub-link`). No such list is ever complete: it says what to look at first.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

/// What your own tools read and run without asking when you next open the project. At the top of a project,
/// those that exist are read-only in the sandbox; new ones are named when it ends.
pub const GUARDED: [&str; 36] = [
    ".kiro",
    ".vimrc",
    "mise.local.toml",
    ".mise.local.toml",
    "lefthook-local.yml",
    ".git/hooks",
    ".git/config",
    ".git/info/attributes",
    ".claude/settings.json",
    ".claude/settings.local.json",
    ".claude/hooks",
    ".mcp.json",
    ".codex",
    ".cursor",
    ".gemini",
    ".opencode",
    "opencode.json",
    "opencode.jsonc",
    ".grok",
    ".zed",
    ".vscode",
    ".idea",
    ".devcontainer",
    ".envrc",
    ".mise",
    ".mise.toml",
    "mise.toml",
    ".husky",
    ".githooks",
    ".pre-commit-config.yaml",
    "lefthook.yml",
    ".cargo",
    ".npmrc",
    ".yarnrc",
    ".yarnrc.yml",
    ".exrc",
];

/// Folders whose every file counts, at any depth.
const FOLDERS: [&str; 51] = [
    ".kiro",
    ".agent",
    ".antigravity",
    ".claude-plugin",
    ".gemini-plugin",
    ".antigravity-plugin",
    ".codex-plugin",
    ".git",
    ".claude",
    ".codex",
    ".cursor",
    ".gemini",
    ".opencode",
    ".grok",
    ".agents",
    ".aider",
    ".continue",
    ".windsurf",
    ".roo",
    ".cline",
    ".zed",
    ".fleet",
    ".vscode",
    ".idea",
    ".vim",
    ".nvim",
    ".devcontainer",
    ".mise",
    ".direnv",
    ".husky",
    ".githooks",
    ".lefthook",
    ".hooks",
    ".cargo",
    ".yarn",
    ".pnpm",
    ".bundle",
    ".mvn",
    ".gradle",
    ".github",
    ".gitlab",
    ".gitea",
    ".forgejo",
    ".circleci",
    ".buildkite",
    ".woodpecker",
    ".tekton",
    ".config",
    ".local",
    ".ssh",
    ".docker",
];

/// Files that run something, or say what to run, when a project is opened, installed, built or tested, and the
/// files that tell an AI outside any sandbox what to do.
const FILES: [&str; 119] = [
    "agents.override.md",
    ".lsp.json",
    ".pnp.cjs",
    ".pnp.loader.mjs",
    "commondir",
    "config.worktree",
    "head",
    "packed-refs",
    "sconstruct",
    "sconscript",
    "build.xml",
    "dodo.py",
    "fabfile.py",
    "wscript",
    ".devcontainer.json",
    ".mcp.json",
    "opencode.json",
    "opencode.jsonc",
    "claude.md",
    "claude.local.md",
    "agents.md",
    "gemini.md",
    "copilot-instructions.md",
    ".cursorrules",
    ".windsurfrules",
    ".clinerules",
    ".envrc",
    ".env",
    ".mise.toml",
    "mise.toml",
    ".tool-versions",
    ".pre-commit-config.yaml",
    ".pre-commit-hooks.yaml",
    "lefthook.yml",
    "lefthook.yaml",
    ".lintstagedrc",
    ".huskyrc",
    ".gitattributes",
    ".gitmodules",
    ".gitconfig",
    ".gitlab-ci.yml",
    ".travis.yml",
    "azure-pipelines.yml",
    "jenkinsfile",
    "package.json",
    "package-lock.json",
    "npm-shrinkwrap.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "pnpm-workspace.yaml",
    "bun.lock",
    "bun.lockb",
    "bunfig.toml",
    "deno.json",
    "deno.jsonc",
    "deno.lock",
    ".npmrc",
    ".pnpmfile.cjs",
    "makefile",
    "gnumakefile",
    "bsdmakefile",
    "justfile",
    ".justfile",
    "tasks.json",
    "launch.json",
    "tasks.py",
    "rakefile",
    "gemfile",
    "gemfile.lock",
    "build.rs",
    "cargo.toml",
    "cargo.lock",
    "rust-toolchain",
    "rust-toolchain.toml",
    "setup.py",
    "setup.cfg",
    "pyproject.toml",
    "conftest.py",
    "noxfile.py",
    "tox.ini",
    "pytest.ini",
    "sitecustomize.py",
    "usercustomize.py",
    "pipfile",
    "pipfile.lock",
    "poetry.lock",
    "uv.lock",
    "cmakelists.txt",
    "cmakepresets.json",
    "cmakeuserpresets.json",
    "configure",
    "configure.ac",
    "meson.build",
    "workspace",
    "build",
    "build.bazel",
    "module.bazel",
    "workspace.bazel",
    ".bazelrc",
    "gradlew",
    "mvnw",
    "pom.xml",
    "gradle.properties",
    "composer.json",
    "composer.lock",
    "vagrantfile",
    "procfile",
    "tiltfile",
    "flake.nix",
    "flake.lock",
    "go.work",
    "directory.build.props",
    "directory.build.targets",
    "nuget.config",
    ".exrc",
    ".vimrc",
    ".nvimrc",
    ".nvim.lua",
    ".dir-locals.el",
];

/// Starts and ends of names that come in many spellings.
const STARTS: [&str; 24] = [
    "mise.",
    ".mise.",
    "lefthook",
    ".lefthook",
    ".env.",
    ".yarnrc",
    ".eslintrc",
    ".prettierrc",
    ".babelrc",
    ".stylelintrc",
    ".mocharc",
    ".bash",
    ".zsh",
    ".profile",
    "gulpfile.",
    "gruntfile.",
    "jakefile",
    "taskfile.",
    "dockerfile",
    "containerfile",
    "docker-compose",
    "compose.",
    "requirements",
    ".aider",
];
const ENDS: [&str; 48] = [
    ".instructions.md",
    ".sh",
    ".bash",
    ".zsh",
    ".fish",
    ".ps1",
    ".bat",
    ".cmd",
    ".command",
    ".mk",
    ".mak",
    ".cmake",
    ".bzl",
    ".bazel",
    ".gradle",
    ".gradle.kts",
    ".nix",
    ".gemspec",
    ".podspec",
    ".csproj",
    ".vbproj",
    ".fsproj",
    ".vcxproj",
    ".sln",
    ".props",
    ".targets",
    ".config.js",
    ".config.cjs",
    ".config.mjs",
    ".config.ts",
    ".config.mts",
    ".config.cts",
    "rc.js",
    "rc.cjs",
    "rc.mjs",
    "rc.ts",
    ".code-workspace",
    ".desktop",
    ".service",
    ".timer",
    ".socket",
    ".path",
    ".pth",
    ".reg",
    ".terraformrc",
    ".mdc",
    ".exe",
    ".dll",
];

/// Can this file, somewhere in a project, run something by itself or when the project is used?
pub fn can_run(path: &str) -> bool {
    let low = path.to_lowercase();
    let mut parts = low.split('/').rev();
    let name = parts.next().unwrap_or("");
    FILES.contains(&name)
        || FOLDERS.contains(&name)
        || STARTS.iter().any(|s| name.starts_with(s))
        || ENDS.iter().any(|e| name.ends_with(e))
        || parts.any(|p| FOLDERS.contains(&p))
}

/// `.git` in any spelling some file system or git itself takes for it.
pub fn is_git_name(name: &OsStr) -> bool {
    let text = String::from_utf8_lossy(name.as_bytes());
    let text = text.split(':').next().unwrap_or("");
    // Characters that macOS leaves out when it compares names
    let plain: String = text
        .chars()
        .filter(|c| !matches!(*c, '\u{200c}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{206a}'..='\u{206f}' | '\u{feff}' | '\u{200b}' | '\u{2060}'))
        .collect::<String>()
        .to_lowercase();
    let plain = plain.trim_end_matches([' ', '.']);
    plain == ".git"
        || plain
            .strip_prefix("git~")
            .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
}

/// Goes through everything below `root`, without following a link. What can't be read is an error: what can't be seen
/// can't be called safe.
fn walk(
    root: &Path,
    see: &mut dyn FnMut(&Path, &str, &fs::Metadata) -> bool,
) -> Result<(), String> {
    const MOST: usize = 3_000_000;
    let me = fs::metadata("/proc/self").map_err(|e| e.to_string())?.uid();
    let rel = |p: &Path| {
        p.strip_prefix(root)
            .unwrap_or(p)
            .to_string_lossy()
            .into_owned()
    };
    let shut = |p: &Path| {
        let name = rel(p);
        let name = if name.is_empty() { "." } else { &name };
        format!("{} can't be read, so nobody can say what is in it. Make it readable (chmod u+rX) or remove it", name.escape_default())
    };
    let (mut todo, mut seen) = (vec![root.to_path_buf()], 0);
    while let Some(dir) = todo.pop() {
        let meta = fs::symlink_metadata(&dir).map_err(|_| shut(&dir))?;
        if !meta.is_dir() || (meta.uid() == me && meta.mode() & 0o500 != 0o500) {
            return Err(shut(&dir));
        }
        for entry in fs::read_dir(&dir).map_err(|_| shut(&dir))? {
            let path = entry.map_err(|_| shut(&dir))?.path();
            let meta = fs::symlink_metadata(&path).map_err(|_| shut(&dir))?;
            seen += 1;
            if seen > MOST {
                return Err("there are more than 3 million files in it".into());
            }
            if meta.is_file() {
                let open = if meta.uid() == me {
                    meta.mode() & 0o400 != 0
                } else {
                    fs::File::open(&path).is_ok()
                };
                if !open {
                    return Err(shut(&path));
                }
            }
            if see(&path, &rel(&path), &meta) && meta.is_dir() {
                todo.push(path);
            }
        }
    }
    Ok(())
}

/// Can everything in this project be read?
pub fn check_tree(root: &Path) -> Result<(), String> {
    walk(root, &mut |_, _, _| true)
}

/// What a project has that makes files with harmless names matter.
#[derive(Debug, Default, PartialEq)]
pub struct Watched {
    /// Something that is run or read by itself, and may name any other file: settings of AI tools, hooks, servers
    pub by_itself: Option<String>,
    /// Files and folders that a link with a name that counts leads to, and what files for AIs take in
    pub behind: BTreeSet<String>,
}

/// Names that by themselves make a program run others, at any depth in a project.
const BY_THEMSELVES: [&str; 34] = [
    ".kiro",
    ".vscode",
    ".vimrc",
    ".claude",
    ".claude-plugin",
    ".mcp.json",
    ".lsp.json",
    ".codex",
    ".cursor",
    ".gemini",
    ".gemini-plugin",
    ".opencode",
    "opencode.json",
    "opencode.jsonc",
    ".grok",
    ".agents",
    ".agent",
    ".antigravity",
    ".antigravity-plugin",
    ".continue",
    ".windsurf",
    ".zed",
    ".devcontainer",
    ".devcontainer.json",
    ".envrc",
    ".mise",
    ".husky",
    ".githooks",
    ".pre-commit-config.yaml",
    ".exrc",
    ".nvim.lua",
    ".nvimrc",
    ".dir-locals.el",
    ".idea",
];

/// Those, and the ones that come in many spellings (`mise.local.toml`, `lefthook-local.yml`).
fn acts_by_itself(low: &str) -> bool {
    let mise = low.strip_prefix('.').unwrap_or(low);
    BY_THEMSELVES.contains(&low)
        || (mise.starts_with("mise.") && mise.ends_with(".toml"))
        || mise.starts_with("lefthook")
}

/// Files that tell an AI what to do, and may take in others with `@path`.
const TELLS: [&str; 11] = [
    "claude.md",
    "claude.local.md",
    "agents.md",
    "agents.override.md",
    "gemini.md",
    "qwen.md",
    "grok.md",
    "copilot-instructions.md",
    ".cursorrules",
    ".windsurfrules",
    ".clinerules",
];

fn tells(low: &str) -> bool {
    TELLS.contains(&low) || low.ends_with(".mdc") || low.ends_with(".instructions.md")
}

/// Looks for those in a project, and follows the links whose names count and what the files for AIs take in.
pub fn watch(root: &Path, home: &Path) -> Result<Watched, String> {
    let mut w = Watched::default();
    let (mut links, mut told) = (Vec::new(), Vec::new());
    walk(root, &mut |path, rel, meta| {
        let low = rel.to_lowercase();
        let name = low.rsplit('/').next().unwrap_or("");
        if w.by_itself.is_none() && acts_by_itself(name) {
            w.by_itself = Some(rel.to_string());
        }
        if meta.file_type().is_symlink() && can_run(rel) {
            links.push(path.to_path_buf());
        }
        if tells(name) {
            told.push(path.to_path_buf());
        }
        // Packages that were fetched have their own, for their own makers; git's data isn't the project
        name != "node_modules" && name != ".git"
    })?;
    for l in links {
        w.add(root, &trail(&l)[1..]);
    }
    // An AI at the desk reads those of the folders above and your own as well
    for dir in root.ancestors().skip(1).take_while(|d| d.starts_with(home)) {
        let names = fs::read_dir(dir).into_iter().flatten().flatten();
        told.extend(
            names
                .filter(|e| tells(&e.file_name().to_string_lossy().to_lowercase()))
                .map(|e| e.path()),
        );
    }
    for own in [
        ".claude/CLAUDE.md",
        ".codex/AGENTS.md",
        ".codex/AGENTS.override.md",
        ".gemini/GEMINI.md",
        ".config/opencode/AGENTS.md",
    ] {
        told.push(home.join(own));
    }
    follow(root, home, told, &mut w)?;
    Ok(w)
}

/// A name, and everything it leads to as a link. Folders are resolved for real, where there are any yet.
fn trail(start: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut at = start.to_path_buf();
    for _ in 0..40 {
        let here = match (at.parent().map(fs::canonicalize), at.file_name()) {
            (Some(Ok(dir)), Some(name)) => dir.join(name),
            _ => plain(&at),
        };
        let next = fs::read_link(&here);
        let dir = here.parent().unwrap_or(Path::new("/")).to_path_buf();
        out.push(here);
        let Ok(to) = next else { break };
        at = dir.join(to);
    }
    out
}

/// What these files take in, and what that takes in, to the end.
fn follow(root: &Path, home: &Path, mut todo: Vec<PathBuf>, w: &mut Watched) -> Result<(), String> {
    const MOST: u64 = 16 * 1024 * 1024;
    let mut seen = BTreeSet::new();
    while let Some(file) = todo.pop() {
        if !seen.insert(file.clone()) || !fs::metadata(&file).is_ok_and(|m| m.is_file()) {
            continue;
        }
        let much = || format!("{} takes in too much to look through", file.display());
        if seen.len() > 20_000 || fs::metadata(&file).is_ok_and(|m| m.len() > MOST) {
            return Err(much());
        }
        let text = fs::read(&file).map_err(|e| format!("{} can't be read: {e}", file.display()))?;
        for name in taken_in(&String::from_utf8_lossy(&text)) {
            let places = match name.strip_prefix("~/") {
                Some(rest) => vec![home.join(rest)],
                None => {
                    let real = fs::canonicalize(&file).unwrap_or_else(|_| file.clone());
                    [file.parent(), real.parent(), Some(root)]
                        .into_iter()
                        .flatten()
                        .map(|d| d.join(&name))
                        .collect()
                }
            };
            for place in places {
                // `@folder` takes nothing in, and would stand for all that is in it
                if fs::metadata(&place).is_ok_and(|m| m.is_dir()) {
                    continue;
                }
                let t = trail(&place);
                w.add(root, &t);
                todo.extend(t.last().cloned());
            }
        }
    }
    Ok(())
}

/// Every `@path` in a text, with and without the marks that may end a sentence or a quote.
fn taken_in(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for (i, _) in text.match_indices('@') {
        let (mut name, mut it) = (String::new(), text[i + 1..].chars().peekable());
        let quote = it.next_if(|c| matches!(c, '"' | '\'' | '<'));
        while let Some(c) = it.next() {
            match c {
                '\\' if it.peek() == Some(&' ') => name.extend(it.next()),
                '"' | '\'' | '>' if quote.is_some() => break,
                c if c.is_whitespace() && (quote.is_none() || c == '\n') => break,
                c => name.push(c),
            }
        }
        let short =
            name.trim_end_matches(|c: char| c.is_ascii_punctuation() && c != '/' && c != '_');
        let cut = name
            .split(['#', '`', ')', ']', ',', ';'])
            .next()
            .unwrap_or("");
        out.extend(
            [name.as_str(), short, cut]
                .into_iter()
                .filter(|n| !n.is_empty())
                .map(str::to_string),
        );
    }
    out
}

/// The same in the folders above the project, up to your home folder: AI tools look there as well.
pub fn by_itself_above(root: &Path, home: &Path) -> Option<String> {
    root.ancestors()
        .skip(1)
        .take_while(|d| d.starts_with(home) && *d != home)
        .flat_map(|d| fs::read_dir(d).into_iter().flatten().flatten())
        .find(|e| acts_by_itself(&e.file_name().to_string_lossy().to_lowercase()))
        .map(|e| e.path())
        .map(|p| p.display().to_string())
}

/// Without `.` and `..`, for a place that isn't there yet.
fn plain(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            c => out.push(c),
        }
    }
    out
}

impl Watched {
    fn add(&mut self, root: &Path, places: &[PathBuf]) {
        for rel in places.iter().filter_map(|p| p.strip_prefix(root).ok()) {
            self.behind.insert(rel.to_string_lossy().into_owned());
        }
    }

    /// Is this file, or a folder it is in, behind one of those links? Or does one lead to somewhere below it?
    pub fn leads_to(&self, path: &str) -> bool {
        self.behind.iter().any(|b| {
            b.is_empty()
                || b == path
                || path
                    .strip_prefix(b.as_str())
                    .is_some_and(|r| r.starts_with('/'))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn files_that_run_something() {
        for yes in [
            ".gemini/settings.json",
            ".opencode/plugin/x.js",
            "opencode.json",
            ".mise.toml",
            ".pre-commit-config.yaml",
            "package.json",
            "web/app/package.json",
            "Makefile",
            "build.rs",
            "crates/a/build.rs",
            "setup.py",
            "CMakeLists.txt",
            ".npmrc",
            ".yarnrc.yml",
            ".yarnrc",
            ".gitattributes",
            "a/b/.gitattributes",
            ".github/workflows/ci.yml",
            "justfile",
            "Justfile",
            ".vscode/tasks.json",
            "tests/conftest.py",
            "CLAUDE.md",
            "docs/AGENTS.md",
            "run.sh",
            "vite.config.ts",
            ".envrc",
            ".env.local",
            "Dockerfile.dev",
            "x/.git/config",
            "a.desktop",
            ".eslintrc.cjs",
        ] {
            assert!(can_run(yes), "{yes}");
        }
        for g in GUARDED {
            assert!(
                can_run(g),
                "{g} is guarded in the sandbox, so it has to be marked here too"
            );
        }
        for no in [
            "src/main.rs",
            "README.md",
            "app.py",
            "a/b/c.css",
            "docs/git.md",
            "photo.png",
            "makefile.txt",
        ] {
            assert!(!can_run(no), "{no}");
        }
    }

    #[test]
    fn spellings_of_git() {
        for yes in [
            ".git",
            ".GIT",
            ".Git",
            ".git ",
            ".git.",
            ".git. .",
            "git~1",
            "GIT~2",
            ".g\u{200c}it",
            ".git::$INDEX_ALLOCATION",
            ".git\u{feff}",
        ] {
            assert!(is_git_name(OsStr::new(yes)), "{yes:?}");
        }
        for no in [
            ".gitignore",
            "git",
            ".github",
            "x.git",
            "git~x",
            ".gitattributes",
        ] {
            assert!(!is_git_name(OsStr::new(no)), "{no:?}");
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let t = std::env::temp_dir().join(format!("osmund-runs-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&t);
        fs::create_dir_all(&t).unwrap();
        fs::canonicalize(t).unwrap()
    }

    #[test]
    fn what_cannot_be_read_is_refused() {
        let t = scratch("read");
        fs::create_dir_all(t.join("lib/inner")).unwrap();
        fs::write(t.join("lib/a"), "").unwrap();
        assert_eq!(check_tree(&t), Ok(()));
        for p in ["lib", "lib/inner", "lib/a"] {
            let was = fs::metadata(t.join(p)).unwrap().permissions();
            fs::set_permissions(t.join(p), fs::Permissions::from_mode(0o000)).unwrap();
            assert!(check_tree(&t).is_err() && watch(&t, &t).is_err(), "{p}");
            fs::set_permissions(t.join(p), was).unwrap();
        }
        fs::remove_dir_all(t).unwrap();
    }

    #[test]
    fn what_files_for_ais_take_in() {
        let t = scratch("told");
        let root = t.join("code/shop");
        fs::create_dir_all(root.join("docs/in")).unwrap();
        fs::create_dir_all(root.join("src")).unwrap();
        for (f, text) in [
            ("CLAUDE.md", "See @docs/style.md, `@docs/b.md` and @docs/with\\ space.md.\n@src me@example.test @~/mine.md"),
            ("docs/style.md", "@in/deep.txt\n@CLAUDE.md"),
            ("docs/in/deep.txt", "@./link"),
            ("README.md", "@docs/not.md"),
        ] {
            fs::write(root.join(f), text).unwrap();
        }
        std::os::unix::fs::symlink("end.txt", root.join("docs/in/link")).unwrap();
        fs::write(t.join("mine.md"), "@code/shop/docs/mine.md").unwrap();
        fs::write(t.join("code/AGENTS.md"), "@shop/docs/above.md").unwrap();
        let w = watch(&root, &t).unwrap();
        for yes in [
            "style.md",
            "b.md",
            "with space.md",
            "in/deep.txt",
            "in/link",
            "in/end.txt",
            "mine.md",
            "above.md",
        ] {
            assert!(w.leads_to(&format!("docs/{yes}")), "{yes} {:?}", w.behind);
        }
        for no in ["docs/not.md", "src/main.rs", "README.md"] {
            assert!(!w.leads_to(no), "{no} {:?}", w.behind);
        }
        fs::remove_dir_all(t).unwrap();
    }

    #[test]
    fn what_acts_by_itself() {
        for yes in [
            "mise.local.toml",
            ".mise.toml",
            "mise.dev.toml",
            "lefthook-local.yml",
            ".lefthook.yaml",
            ".vimrc",
            ".kiro",
            ".vscode",
            ".claude",
        ] {
            assert!(acts_by_itself(yes) && can_run(yes), "{yes}");
        }
        assert!(!acts_by_itself("misery.toml") && !acts_by_itself("readme.md"));
    }

    #[test]
    fn what_a_project_watches() {
        let t = scratch("watch");
        fs::create_dir_all(t.join("a/b")).unwrap();
        fs::create_dir_all(t.join("node_modules/x/.claude")).unwrap();
        fs::write(t.join("a/b/plain.txt"), "").unwrap();
        assert_eq!(watch(&t, &t), Ok(Watched::default()));
        let link = |to: &str, at: &str| std::os::unix::fs::symlink(to, t.join(at)).unwrap();
        link("a/b/one", "Makefile");
        link("../a/b/../c/two", "a/.envrc");
        link("a/b", ".github");
        link("a/plain", "notes");
        let w = watch(&t, &t).unwrap();
        assert_eq!(w.by_itself.as_deref(), Some("a/.envrc"));
        for (p, yes) in [
            ("a/b/one", true),
            ("a/b/other/x", true),
            ("a/c/two", true),
            ("a/plain", false),
            ("a/bb", false),
        ] {
            assert_eq!(w.leads_to(p), yes, "{p} {:?}", w.behind);
        }
        fs::remove_dir_all(t).unwrap();
    }
}
