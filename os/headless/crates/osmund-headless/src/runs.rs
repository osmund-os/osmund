//! What a project's files can do by themselves, and which folders can't be looked through.
//!
//! One list, for the sandbox ([`crate::dev`]) and for changes an AI made that are about to go into your
//! folder (`osmund-hub-link`). No such list is ever complete: it says what to look at first.

use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::Path;

/// What your own tools read and run without asking when you next open the project. At the top of a project,
/// those that exist are read-only in the sandbox; new ones are named when it ends.
pub const GUARDED: [&str; 31] = [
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
const FOLDERS: [&str; 44] = [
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
const FILES: [&str; 104] = [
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
const STARTS: [&str; 20] = [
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
const ENDS: [&str; 47] = [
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

/// Looks at every folder below `root`. Any that can't be listed and entered is an error: what can't be seen can't be
/// called safe. With `written_by_an_ai` so is everything that isn't a plain file, folder or link, and every `.git`
/// but one at the top, which the caller has to leave out.
pub fn check_tree(root: &Path, written_by_an_ai: bool) -> Result<(), String> {
    const MOST: usize = 3_000_000;
    let me = fs::metadata("/proc/self").map_err(|e| e.to_string())?.uid();
    let say = |p: &Path, what: &str| {
        let p = p.strip_prefix(root).unwrap_or(p).display().to_string();
        let p = if p.is_empty() { ".".into() } else { p };
        format!("{} {what}", p.escape_default())
    };
    let shut = "is a folder that can't be looked into, so nobody can say what is in it. Make it readable (chmod u+rx) or remove it";
    let (mut todo, mut seen) = (vec![root.to_path_buf()], 0);
    while let Some(dir) = todo.pop() {
        let meta = fs::symlink_metadata(&dir).map_err(|_| say(&dir, shut))?;
        if !meta.is_dir() || (meta.uid() == me && meta.mode() & 0o500 != 0o500) {
            return Err(say(&dir, shut));
        }
        for entry in fs::read_dir(&dir).map_err(|_| say(&dir, shut))? {
            let entry = entry.map_err(|_| say(&dir, shut))?;
            let path = entry.path();
            let meta = fs::symlink_metadata(&path).map_err(|_| say(&dir, shut))?;
            let kind = meta.file_type();
            seen += 1;
            if seen > MOST {
                return Err("there are more than 3 million files in it".into());
            }
            if kind.is_dir() {
                todo.push(path.clone());
            }
            if !written_by_an_ai {
                continue;
            }
            if is_git_name(&entry.file_name()) {
                if dir == root && kind.is_dir() && entry.file_name() == ".git" {
                    todo.pop();
                    continue;
                }
                return Err(say(&path, "is a git repository of its own inside the project, so changes can't be worked out safely. Remove it"));
            }
            if kind.is_fifo() || kind.is_socket() || kind.is_char_device() || kind.is_block_device()
            {
                return Err(say(&path, "is not a file, a folder or a link. Remove it"));
            }
        }
    }
    Ok(())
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

    #[test]
    fn what_cannot_be_seen_is_refused() {
        let t = std::env::temp_dir().join(format!("osmund-tree-{}", std::process::id()));
        fs::create_dir_all(t.join("lib/inner")).unwrap();
        fs::create_dir_all(t.join(".git/hooks")).unwrap();
        fs::write(t.join("a"), "").unwrap();
        let mode =
            |p: &str, m| fs::set_permissions(t.join(p), fs::Permissions::from_mode(m)).unwrap();
        assert_eq!(check_tree(&t, true), Ok(()));
        for m in [0o000] {
            mode("lib", m);
            assert!(
                check_tree(&t, true).is_err() && check_tree(&t, false).is_err(),
                "{m:o}"
            );
            mode("lib", 0o755);
            mode("lib/inner", m);
            assert!(
                check_tree(&t, true).is_err() && check_tree(&t, false).is_err(),
                "{m:o}, and empty"
            );
            mode("lib/inner", 0o755);
        }
        for (make, name) in [
            ("dir", "lib/.git"),
            ("file", "lib/.GIT"),
            ("dir", ".Git"),
            ("link", "lib/git~1"),
            ("socket", "lib/s"),
        ] {
            let p = t.join(name);
            match make {
                "dir" => fs::create_dir(&p).unwrap(),
                "file" => fs::write(&p, "").unwrap(),
                "link" => std::os::unix::fs::symlink("/x", &p).unwrap(),
                _ => drop(std::os::unix::net::UnixListener::bind(&p).unwrap()),
            }
            assert!(check_tree(&t, true).is_err(), "{name}");
            assert_eq!(
                check_tree(&t, false),
                Ok(()),
                "{name}: your own projects may have it"
            );
            if make == "dir" {
                fs::remove_dir(p).unwrap()
            } else {
                fs::remove_file(p).unwrap()
            }
        }
        fs::remove_dir_all(t).unwrap();
    }
}
