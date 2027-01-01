//! `osmund-hub-link copy`: everything git does with the copy of a thread from a phone. The hub's runner and its
//! commands call this, and never run git there themselves.
//!
//! An AI wrote those files, so nothing here trusts them: git only ever sees them in a box with no network, no home
//! folder and nothing it may change. One thing comes out, a patch, and [`crate::patch`] reads it. What a person is shown and what is applied are that same patch.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use osmund_ai_core::link::auth;
use osmund_headless::dev::{small_box, SmallBox};
use osmund_headless::runs;
use serde_json::{json, Value};

use crate::{patch, settings};

/// Longest patch text in an answer; the names of the files are always all there.
const SHOWN: usize = 150_000;
/// Attributes in the copy don't count, so that they can't make a text look like a binary file.
const NO_ATTRIBUTES: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

const START: &str = r#"env -u GIT_WORK_TREE git init -q --bare "$GIT_DIR"
git add -A
c=$(git commit-tree "$(git write-tree)" -m start)
git update-ref refs/heads/work "$c"
echo "$c""#;

/// The starting point of a thread that began at the desk, from git's own files of that time.
const TAKE_OVER: &str = r#"env -u GIT_WORK_TREE git init -q --bare "$GIT_DIR"
export GIT_ALTERNATE_OBJECT_DIRECTORIES="$FROM"
c=$(git commit-tree "$BASE^{tree}" -m start)
git update-ref refs/heads/work "$c"
git repack -a -d -q
echo "$c""#;

const DIFF: &str = r#"mkdir "$SCRATCH/objects"
export GIT_ALTERNATE_OBJECT_DIRECTORIES="$GIT_DIR/objects" GIT_OBJECT_DIRECTORY="$SCRATCH/objects" GIT_INDEX_FILE="$SCRATCH/index"
git read-tree refs/heads/work
git add -A
exec git diff --cached --binary --full-index --no-renames --ignore-submodules=none --no-color --no-ext-diff --no-textconv --src-prefix=a/ --dst-prefix=b/ refs/heads/work"#;

// The bytes as they are: what this folder's attributes would turn them into, they don't
const APPLY: &str = r#"export GIT_DIR="$SCRATCH/empty"
unset GIT_ATTR_SOURCE
env -u GIT_WORK_TREE git init -q --bare "$GIT_DIR"
mkdir -p "$GIT_DIR/info"
echo '* -text -eol -ident -filter -diff -merge -working-tree-encoding' > "$GIT_DIR/info/attributes"
cd "$GIT_WORK_TREE"
git apply --check --binary --whitespace=nowarn "$CHANGES"
git apply --binary --whitespace=nowarn "$CHANGES""#;

const FRESH_COPY: &str = r#"export GIT_INDEX_FILE="$SCRATCH/index"
git read-tree refs/heads/work
git checkout-index -a -f"#;

struct Place {
    copy: PathBuf,
    git: PathBuf,
    /// Ours alone. What a box may write to is a new folder in it each time, and nothing of ours is ever written there.
    scratch: PathBuf,
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = remove(&self.scratch);
    }
}

/// Removes a folder whatever its folders' permissions are. Never follows a link.
fn remove(p: &Path) -> std::io::Result<()> {
    let mut todo = vec![p.to_path_buf()];
    while let Some(d) = todo.pop() {
        match fs::symlink_metadata(&d) {
            Ok(m) if m.is_dir() => {}
            _ => continue,
        }
        fs::set_permissions(&d, fs::Permissions::from_mode(0o700))?;
        for e in fs::read_dir(&d)?.flatten() {
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                todo.push(e.path());
            }
        }
    }
    match fs::remove_dir_all(p) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        r => r,
    }
}

impl Place {
    fn new(copy: PathBuf, git: PathBuf) -> Result<Place, String> {
        let copy = fs::canonicalize(&copy).map_err(|_| "the thread's copy of the project is gone".to_string())?;
        let up = git.parent().and_then(|p| fs::canonicalize(p).ok()).ok_or("no folder for git")?;
        let git = up.join(git.file_name().ok_or("no folder for git")?);
        if git.starts_with(&copy) || copy.starts_with(&git) {
            return Err("git's folder can't be in the copy".into());
        }
        let scratch = up.join(format!(".box-{}", auth::new_nonce().map_err(|e| e.to_string())?));
        settings::private_dir(&scratch).map_err(|e| e.to_string())?;
        Ok(Place { copy, git, scratch })
    }

    /// git in the box. `copy_too`: with the copy there, to read.
    fn git(&self, script: &str, copy_too: bool, read: &[&Path], write: &[&Path], more: &[(&str, String)]) -> Result<Vec<u8>, String> {
        let on = [
            ("core.bare", "false"), ("core.fsmonitor", "false"), ("core.hooksPath", "/dev/null"), ("core.quotePath", "false"), ("core.autocrlf", "false"),
            ("core.attributesFile", "/dev/null"), ("core.excludesFile", "/dev/null"), ("core.protectHFS", "true"), ("core.protectNTFS", "true"),
            ("core.symlinks", "true"), ("core.fileMode", "true"), ("safe.directory", "*"), ("gc.auto", "0"), ("commit.gpgSign", "false"),
            ("diff.ignoreSubmodules", "all"), ("user.name", "OSmund AI"), ("user.email", "ai-threads@osmund.invalid"),
        ];
        let text = |p: &Path| p.display().to_string();
        let rw = self.scratch.join(format!("rw-{}", auth::new_nonce().map_err(|e| e.to_string())?));
        settings::private_dir(&rw).map_err(|e| e.to_string())?;
        let mut env: Vec<(&str, String)> = vec![
            ("GIT_DIR", text(&self.git)),
            ("GIT_WORK_TREE", text(&self.copy)),
            ("SCRATCH", text(&rw)),
            ("GIT_ATTR_SOURCE", NO_ATTRIBUTES.into()),
            ("GIT_CONFIG_GLOBAL", "/dev/null".into()),
            ("GIT_CONFIG_NOSYSTEM", "1".into()),
            ("GIT_TERMINAL_PROMPT", "0".into()),
            ("GIT_CONFIG_COUNT", on.len().to_string()),
        ];
        let keys: Vec<(String, String)> = (0..on.len()).map(|i| (format!("GIT_CONFIG_KEY_{i}"), format!("GIT_CONFIG_VALUE_{i}"))).collect();
        for ((k, v), (key, value)) in on.iter().zip(&keys) {
            env.push((key, (*k).into()));
            env.push((value, (*v).into()));
        }
        env.extend(more.iter().cloned());
        let mut see: Vec<&Path> = read.to_vec();
        // git is told to use our data, and doesn't get to see what is there
        let theirs = self.copy.join(".git");
        let hide: Vec<&Path> = if copy_too {
            see.push(&self.copy);
            fs::symlink_metadata(&theirs).is_ok_and(|m| m.is_dir()).then_some(theirs.as_path()).into_iter().collect()
        } else {
            vec![]
        };
        let mut change: Vec<&Path> = write.to_vec();
        change.push(&rw);
        small_box(&SmallBox { read: &see, write: &change, hide: &hide, env: &env, script, scratch: &self.scratch })
    }

    /// Makes git's folder anew, and puts it in place when it is whole.
    fn start(&self, script: &str, copy_too: bool, read: &[&Path], more: &[(&str, String)]) -> Result<String, String> {
        let new = self.scratch.join("git");
        settings::private_dir(&new).map_err(|e| e.to_string())?;
        let mut more = more.to_vec();
        more.push(("GIT_DIR", new.display().to_string()));
        let said = self.git(script, copy_too, read, &[&new], &more)?;
        let base = String::from_utf8(said).ok().map(|s| s.trim().to_string()).filter(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()));
        let base = base.ok_or("git gave no starting point")?;
        remove(&self.git).and_then(|()| fs::rename(&new, &self.git)).map_err(|e| e.to_string())?;
        Ok(base)
    }

    fn patch(&self) -> Result<(Vec<u8>, Vec<patch::Change>, String), String> {
        runs::check_tree(&self.copy, true)?;
        let p = self.git(DIFF, true, &[&self.git], &[], &[])?;
        let changes = patch::read(&p)?;
        let id = auth::sha256_hex(&p);
        Ok((p, changes, id))
    }
}

fn diff(at: &Place) -> Result<Value, String> {
    let (p, changes, id) = at.patch()?;
    let mut left = SHOWN;
    let mut cut = false;
    let files: Vec<Value> = changes
        .iter()
        .map(|c| {
            let text = String::from_utf8_lossy(&p[c.from..c.to]);
            let shown: String = if c.lines.is_none() { "Binary file\n".into() } else { text.chars().take(left).collect() };
            cut |= c.lines.is_some() && shown.len() < text.len();
            left = left.saturating_sub(shown.len());
            json!({"path": c.path, "status": c.status, "add": c.lines.map(|l| l.0), "del": c.lines.map(|l| l.1), "patch": shown, "runs": c.runs})
        })
        .collect();
    let look_at: Vec<&str> = changes.iter().filter(|c| c.runs).map(|c| c.path.as_str()).collect();
    Ok(json!({"sandbox": true, "files": files, "truncated": cut, "look_at": look_at, "id": id}))
}

fn apply(at: &Place, root: &Path, seen: Option<&str>, from_a_phone: bool) -> Result<Value, String> {
    let (p, changes, id) = at.patch()?;
    if changes.is_empty() {
        return Err("no changes to apply".into());
    }
    if seen.is_some_and(|s| s != id) || (from_a_phone && seen.is_none()) {
        return Err("these aren't the changes you looked at: look again, then apply".into());
    }
    if let (true, Some(c)) = (from_a_phone, changes.iter().find(|c| c.runs)) {
        return Err(format!("{} can run something on the computer, so these changes can be applied there only, after a look", c.path));
    }
    let root = fs::canonicalize(root).map_err(|e| e.to_string())?;
    runs::check_tree(&root, false).map_err(|e| format!("in your project, {e}"))?;
    let file = at.scratch.join("changes");
    fs::write(&file, &p).map_err(|e| e.to_string())?;
    at.git(APPLY, false, &[&file], &[&root], &[("GIT_WORK_TREE", root.display().to_string()), ("CHANGES", file.display().to_string())]).map_err(|why| {
        format!("your folder changed in the same places since the thread started, so nothing was applied. Open the thread's own copy and take over what you need: {} ({why})", at.copy.display())
    })?;
    let base = at.start(START, true, &[], &[])?;
    Ok(json!({"applied": changes.len(), "base": base}))
}

/// Throws the copy away and makes it again from the starting point, whatever is in it.
fn discard(at: &Place) -> Result<Value, String> {
    let new = at.scratch.join("copy");
    settings::private_dir(&new).map_err(|e| e.to_string())?;
    at.git(FRESH_COPY, false, &[&at.git], &[&new], &[("GIT_WORK_TREE", new.display().to_string())])?;
    remove(&at.copy).and_then(|()| fs::rename(&new, &at.copy)).map_err(|e| e.to_string())?;
    Ok(json!({"discarded": true}))
}

pub fn run(args: &[String]) -> Result<Value, String> {
    let verb = args.first().map_or("", String::as_str);
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1));
    let path = |k: &str| get(k).map(PathBuf::from).ok_or(format!("copy {verb}: {k} is needed"));
    match verb {
        "check" => runs::check_tree(&fs::canonicalize(path("--folder")?).map_err(|e| e.to_string())?, false).map(|()| json!({"ok": true})),
        "remove" => remove(&path("--folder")?).map(|()| json!({"ok": true})).map_err(|e| e.to_string()),
        "start" | "diff" | "apply" | "discard" => {
            let at = Place::new(path("--folder")?, path("--git")?)?;
            match verb {
                "start" => {
                    runs::check_tree(&at.copy, true)?;
                    let base = match (get("--from"), get("--base")) {
                        (Some(from), Some(base)) if base.bytes().all(|b| b.is_ascii_hexdigit()) => {
                            let from = fs::canonicalize(from).map_err(|e| e.to_string())?;
                            at.start(TAKE_OVER, false, &[&from], &[("FROM", from.display().to_string()), ("BASE", base.clone())])?
                        }
                        (None, None) => at.start(START, true, &[], &[])?,
                        _ => return Err("copy start: --from and --base go together".into()),
                    };
                    Ok(json!({"base": base}))
                }
                "diff" => diff(&at),
                "apply" => apply(&at, &path("--root")?, get("--seen").map(String::as_str), args.iter().any(|a| a == "--phone")),
                _ => discard(&at),
            }
        }
        _ => Err("copy: start, diff, apply, discard, check or remove".into()),
    }
}
