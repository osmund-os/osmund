#!/usr/bin/env python3
"""Obuntu AI threads: sandboxes. A thread works in a sandbox by default so your folder
changes only when you press Apply:
  * git project  -> a detached `git worktree` of HEAD in the thread's state folder, with
                    your uncommitted changes and untracked files copied in
  * other folder -> a private copy (cp --reflink=auto) with its own git baseline
  * direct       -> the folder itself (no Apply step)
Every sandbox has a baseline commit; the diff is everything since the baseline (or the
last Apply).

The AI may write anything in its copy, also git's own settings and attributes, and those can name
programs to run. So nothing in the copy is ever taken as settings: our git data is in a folder next to
it (`<copy>.git`), and every git command that looks at the copy runs in bubblewrap (`boxed`), which
has no network, no home folder, and nothing of yours but the copy. The copy's own .git is for the AI.
Needs git and bubblewrap.
"""
from __future__ import annotations

import collections
import contextlib
import fcntl
import functools
import hashlib
import json
import os
import pathlib
import re
import shutil
import stat
import subprocess
from typing import Any

GIT_ID = ["-c", "user.name=Obuntu AI", "-c", "user.email=ai-threads@obuntu.invalid",
          "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null", "-c", "core.fsmonitor=false",
          # A project's own repository is its .git, nothing else
          "-c", "safe.bareRepository=explicit"]


class SandboxError(RuntimeError):
    pass


def git(args: list[str], cwd: str | pathlib.Path, inp: bytes | None = None, check: bool = True,
        timeout: int = 300) -> subprocess.CompletedProcess:
    try:
        r = subprocess.run(["git", *GIT_ID, *args], cwd=str(cwd), input=inp, capture_output=True, timeout=timeout,
                           env={**os.environ, "GIT_TERMINAL_PROMPT": "0", "LC_ALL": "C"})
    except subprocess.TimeoutExpired:
        raise SandboxError(f"git {args[0]} took too long in {cwd}") from None
    if check and r.returncode != 0:
        raise SandboxError((r.stderr or r.stdout).decode(errors="replace").strip()[:300] or f"git {args[0]} failed")
    return r


# ---- git on what an AI wrote ------------------------------------------------------------

_BOX_ENV = {"PATH": "/usr/bin:/bin", "HOME": "/tmp", "LC_ALL": "C", "GIT_TERMINAL_PROMPT": "0", "GIT_CONFIG_GLOBAL": "/dev/null",
            "GIT_CONFIG_NOSYSTEM": "1", "GIT_ATTR_NOSYSTEM": "1", "GIT_OPTIONAL_LOCKS": "0",
            "GIT_NO_REPLACE_OBJECTS": "1", "GIT_LITERAL_PATHSPECS": "1"}
# Files as they are: no program or conversion, and no file of the AI's that says another one is "binary" and not to be shown
_ATTRIBUTES = "* !diff -text !eol -filter -ident !working-tree-encoding\n"


def _data(ws: dict[str, Any]) -> pathlib.Path:
    return pathlib.Path(f"{ws['path']}.git")


def _settings(ws: dict[str, Any], sha256: bool | None = None) -> None:
    """Our settings, written anew before every use: a program that got to run in the box could have changed them."""
    d = _data(ws)
    (d / "info").mkdir(mode=0o700, exist_ok=True)
    for sub in ("", "info", "objects", "objects/info", "refs"):
        if not stat.S_ISDIR(os.lstat(d / sub).st_mode):
            raise SandboxError(f"something changed the git data of this thread. What the AI made is in {ws['path']}")
    if sha256 is None:
        sha256 = len(ws.get("base") or "") == 64
    text = "[core]\n\trepositoryformatversion = %d\n\tfilemode = true\n\tbare = false\n\tlogallrefupdates = false\n" % int(sha256)
    if sha256:
        text += "[extensions]\n\tobjectformat = sha256\n"
    for name, what in (("config", text), ("info/attributes", _ATTRIBUTES), ("info/exclude", ws.get("exclude") or "")):
        with contextlib.suppress(FileNotFoundError):
            (d / name).unlink()         # never through a link somebody put there
        fd = os.open(d / name, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o600)
        with os.fdopen(fd, "w") as f:
            f.write(what)


def _borrowed(ws: dict[str, Any]) -> str | None:
    """Where the project keeps its git objects. Ours refer to them instead of holding every file again."""
    return _objects_of(ws["root"]) if ws.get("kind") == "worktree" else None


@functools.lru_cache(maxsize=64)
def _objects_of(project: str) -> str | None:
    r = git(["rev-parse", "--path-format=absolute", "--git-common-dir"], project, check=False)
    objects = pathlib.Path(r.stdout.decode(errors="surrogateescape").strip()) / "objects"
    ok = r.returncode == 0 and objects.is_dir() and "\n" not in str(objects) and not (objects / "info/alternates").exists()
    return str(objects) if ok else None


def _make_data(ws: dict[str, Any]) -> None:
    """An empty place for our git data. Written by hand: `git init` would take the person's templates and settings."""
    d = _data(ws)
    shutil.rmtree(d, ignore_errors=True)
    for sub in ("objects/info", "refs/heads"):
        (d / sub).mkdir(parents=True, mode=0o700)
    (d / "HEAD").write_text("ref: refs/heads/work\n")
    borrowed = _borrowed(ws)
    if borrowed:
        (d / "objects/info/alternates").write_text(borrowed + "\n")


def boxed(ws: dict[str, Any], args: list[str], check: bool = True, change_copy: bool = False, timeout: int = 300,
          for_the_ai: bool = False, only_data: bool = False, into_project: bytes | None = None) -> subprocess.CompletedProcess:
    """git on a copy, with our own data, where whatever it may start can do no harm. `for_the_ai`: with the copy's
    own .git. `only_data`: without the copy, and nothing can be changed. `into_project`: a patch for your folder, which
    is then the only thing that can be changed."""
    bwrap = shutil.which("bwrap")
    if not bwrap:
        raise SandboxError("bubblewrap is needed to look at what an AI changed: sudo apt install bubblewrap")
    work, data = str(ws["path"]), str(_data(ws))
    _settings(ws)
    borrowed = _borrowed(ws)
    cmd = [bwrap, "--unshare-all", "--die-with-parent", "--new-session", "--clearenv", "--ro-bind", "/usr", "/usr"]
    for d in ("bin", "lib", "lib64"):
        cmd += ["--symlink", f"usr/{d}", f"/{d}"]
    cmd += ["--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp"]
    if into_project is not None:
        work = str(ws["root"])
        cmd += ["--bind", work, work]
        if os.path.isdir(os.path.join(work, ".git")):
            cmd += ["--ro-bind", os.path.join(work, ".git"), os.path.join(work, ".git")]
    elif only_data:
        work = "/tmp"
    else:
        cmd += ["--bind" if change_copy else "--ro-bind", work, work]
    cmd += ["--ro-bind", borrowed, borrowed] if borrowed else []
    cmd += ["--ro-bind" if only_data or into_project is not None else "--bind", data, data, "--chdir", work]
    # Ours and only ours
    for k, v in (*_BOX_ENV.items(), *([] if for_the_ai else [("GIT_COMMON_DIR", data)])):
        cmd += ["--setenv", k, v]
    cmd += ["--", "git", *GIT_ID, "-c", "core.quotePath=false", "-c", "core.bigFileThreshold=20m",
            *([] if for_the_ai else [f"--git-dir={data}", f"--work-tree={work}"]), *args]
    try:
        r = subprocess.run(cmd, capture_output=True, timeout=timeout, input=into_project or b"")
    except subprocess.TimeoutExpired:
        raise SandboxError("looking at what the AI made took too long. There may be a very large file in " + str(ws["path"])) from None
    if check and r.returncode != 0:
        raise SandboxError((r.stderr or r.stdout).decode(errors="replace").strip()[:300] or f"git {args[0]} failed")
    return r


def _adopt(ws: dict[str, Any]) -> None:
    """A thread from before our git data was kept apart: make it from the starting point that was noted then."""
    if _data(ws).is_dir():
        return
    _make_data(ws)
    if ws["kind"] == "copy":        # its starting point is only in the copy itself. Objects, no settings
        (_data(ws) / "objects/info/alternates").write_text(os.path.join(ws["path"], ".git/objects") + "\n")
    try:
        boxed(ws, ["update-ref", "refs/heads/work", ws["base"]])
        boxed(ws, ["read-tree", ws["base"]])
        if ws["kind"] == "copy":    # then nothing of ours refers to the copy any more
            boxed(ws, ["repack", "-q", "-a", "-d"])
            (_data(ws) / "objects/info/alternates").unlink()
    except SandboxError as e:
        shutil.rmtree(_data(ws), ignore_errors=True)
        raise SandboxError(f"the starting point of this thread can't be read any more. What the AI made is in {ws['path']} ({e})") from None


@contextlib.contextmanager
def _alone(ws: dict[str, Any]) -> Any:
    """One at a time per copy."""
    fd = os.open(f"{ws['path']}.lock", os.O_RDWR | os.O_CREAT | os.O_NOFOLLOW | os.O_CLOEXEC, 0o600)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX)
        yield
    finally:
        os.close(fd)


def _inner_repositories(ws: dict[str, Any], tree: str) -> list[str]:
    out = _fields(boxed(ws, ["ls-tree", "-r", "-z", "--full-tree", tree], only_data=True).stdout)
    return [row.split("\t", 1)[1] for row in out if row.startswith("160000 ")]


def _start_over(ws: dict[str, Any]) -> None:
    """git's list of files as at the starting point, whatever was there: also after a run that was killed."""
    for name in ("index", "index.lock"):
        with contextlib.suppress(FileNotFoundError):
            (_data(ws) / name).unlink()
    boxed(ws, ["read-tree", ws["base"]])


def _take_in(ws: dict[str, Any]) -> str:
    """Everything as it is now, as one git tree. What is shown and what is applied both come from that tree, so they are
    the same, whatever happens to the copy meanwhile. Refuses when some of it can't be shown."""
    _adopt(ws)
    # git goes into a repository it knows about and uses the settings there. In a project with submodules their folders
    # are empty here; a folder that came with a repository in it is from before prepare() refused those
    for path in _inner_repositories(ws, ws["base"]):
        inner = os.path.join(ws["path"], path)
        try:
            empty = not os.path.lexists(inner) or (not os.path.islink(inner) and not os.listdir(inner))
        except OSError:
            empty = False
        if not empty:
            raise SandboxError(f"{path[:200]} is a git repository of its own, and what the AI changed in it can't be shown. It is in {ws['path']}")
    _start_over(ws)
    r = boxed(ws, ["add", "-A"])
    unread = [ln for ln in r.stderr.decode(errors="replace").splitlines() if "could not open directory" in ln]
    if unread:
        raise SandboxError("the AI made a folder that can't be read, so its changes can't be shown: " + unread[0][:200])
    tree = boxed(ws, ["write-tree"]).stdout.decode().strip()
    for mode, path in _new_modes(ws, tree):
        if mode == "160000":
            raise SandboxError(f"the AI made a git repository inside the project's copy, so its changes can't be shown. Ask it to remove {path[:200]}/.git")
    return tree


def _between(ws: dict[str, Any], tree: str, *how: str, paths: tuple[str, ...] = ()) -> bytes:
    return boxed(ws, ["diff", "--no-ext-diff", "--no-textconv", "--ignore-submodules=none", *how, ws["base"], tree, "--", *paths], only_data=True).stdout


def _fields(out: bytes) -> list[str]:
    return out.decode(errors="surrogateescape").split("\0")[:-1]


def _new_modes(ws: dict[str, Any], tree: str) -> list[tuple[str, str]]:
    """(git's file mode now, path) of everything that changed."""
    out = _fields(_between(ws, tree, "--raw", "-z", "--no-renames"))
    return [(about.split(" ")[1], path) for about, path in zip(out[::2], out[1::2])]


def _links_stay_inside(ws: dict[str, Any], tree: str) -> None:
    """A link out of the project would make the next program that writes "in the project" write somewhere else.
    Up only at the beginning, and never above the top: then links that lead to links can't get out together either."""
    for mode, path in _new_modes(ws, tree):
        if mode == "120000":
            to = os.fsdecode(boxed(ws, ["cat-file", "blob", f"{tree}:{path}"], only_data=True).stdout)
            steps = [x for x in to.split("/") if x not in ("", ".")]
            up = next((i for i, x in enumerate(steps) if x != ".."), len(steps))
            if to.startswith("/") or ".." in steps[up:] or up > path.count("/") or ".git" in (x.lower() for x in steps):
                raise SandboxError(f"the AI made a link to something outside the project or in its .git ({path[:200]}), so nothing was applied")


# ---- what AI tools run by themselves ----------------------------------------------------

# Read by one of the tools when it starts in a folder: hooks, servers, plugins, commands
_STARTS = (".claude", ".mcp.json", ".codex", ".gemini", ".cursor", ".grok", ".agents", ".agent", ".antigravity", ".opencode", "opencode.json", "opencode.jsonc",
           ".env", ".env.local", ".lsp.json", ".claude-plugin", ".gemini-plugin", ".antigravity-plugin")
# The tools run git there too. Its settings, not its data
_GIT_STARTS = (".git/config", ".git/config.worktree", ".git/commondir", ".git/info/attributes", ".git/hooks")


STARTS_VERSION = 2      # raise it when `starts` looks at more: what an older list doesn't have isn't a change
_LARGE = 20_000_000


def _print_of(p: str, st: os.stat_result) -> str:
    if not stat.S_ISREG(st.st_mode):
        return "special"
    if st.st_size > _LARGE:         # not read through: it may be endless. The time of its last change can't be set by hand
        return f"large {st.st_size} {st.st_ctime_ns}"
    with open(p, "rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


# Of those, the ones that name programs to run
_NAMES_PROGRAMS = re.compile(r"(^|/)(settings[^/]*\.json|\.mcp\.json|mcp\.json|\.lsp\.json|hooks\.json|config\.toml|opencode\.jsonc?|hooks/.*)$")
_BY_TOOL = ((re.compile(r"\b(npm|npx|pnpm|yarn|bun)\b"), ("package.json",)), (re.compile(r"\bmake\b"), ("Makefile", "makefile", "GNUmakefile")),
            (re.compile(r"\bjust\b"), ("justfile", "Justfile", ".justfile")))


# Every run of characters is looked at once: an AI may have written a very long one
_NAME = re.compile(r"(?<![\w.@+-])[\w.@+-]*+(?:/[\w.@+-]++)++|(?<![\w@+-])[\w@+-]++\.\w{1,5}")


def _inside(top: str, p: str) -> bool:
    real_top = os.path.realpath(top)
    return os.path.commonpath([real_top, os.path.realpath(p)]) == real_top


LIMIT = "more scripts than are looked through"


def _called(top: str, here: str, settings: list[str]) -> tuple[list[str], bool]:
    """Files of the project that those settings run, and files those name in turn. By name, so far from every one.
    Always in the same order and with the same limits, so the same files give the same answer. Also: was there more?"""
    seen: dict[str, None] = {}
    # The settings before the scripts next to them, of which there can be many
    todo = collections.deque((p, 0) for p in sorted(settings, key=lambda p: ("hooks" in p.split("/")[:-1], p)))
    to_read, to_try, more = 5_000_000, 20_000, False
    while todo:
        if len(seen) >= 500:
            more = True
            break
        rel, depth = todo.popleft()
        p = os.path.join(top, rel)
        try:
            st = os.stat(p)
            if not stat.S_ISREG(st.st_mode) or not _inside(top, p) or st.st_size > 1_000_000:
                continue
            if st.st_size > to_read:
                more = True
                continue
            with open(p, errors="replace") as f:
                text = f.read(1_000_000)
        except OSError:
            continue
        to_read -= len(text)
        # "$CLAUDE_PROJECT_DIR/tools/x.sh" and "${PWD}/tools/x.sh" are then "/tools/x.sh"
        names = set(_NAME.findall(re.sub(r"\$(\w+|\{\w+\})", "", text)))
        for tool, files in _BY_TOOL:
            if tool.search(text):
                names.update(files)
        some = sorted(names)[:min(5000, to_try)]
        to_try -= len(some)
        more = more or len(some) < len(names)
        for w in some:
            for base in dict.fromkeys((top, here, os.path.dirname(p))):
                q = os.path.normpath(os.path.join(base, w.lstrip("/") or "."))
                r = os.path.relpath(q, top)
                if r in seen or r.startswith("..") or r.split("/")[0] == ".git" or not os.path.lexists(q) or os.path.isdir(q):
                    continue
                seen[r] = None
                if depth < 3:
                    todo.append((r, depth + 1))
    return list(seen), more


def _link(top: str, p: str) -> str:
    """Where a link says it goes, and where that ends up, which another link on the way can change."""
    end = os.path.realpath(p)
    return f"link {os.readlink(p)}\0{os.path.relpath(end, os.path.realpath(top)) if _inside(top, p) else end}"


def starts(ws: dict[str, Any]) -> dict[str, str]:
    """Every file that decides what a tool runs when it starts in this copy, and what is in it."""
    found: dict[str, str] = {}
    top = ws["path"]
    been: set[str] = set()

    def unread(e: OSError) -> None:
        found[os.path.relpath(str(e.filename), top)] = "can't be read"

    def note(p: str) -> None:
        """A file, or everything in a folder. Behind a link too, but only inside the copy: the AI can't write elsewhere,
        and a link may lead to the whole disk."""
        rel = os.path.relpath(p, top)
        try:
            st = os.lstat(p)
            link = ""
            if stat.S_ISLNK(st.st_mode):
                found[rel] = link = _link(top, p)
                if not os.path.exists(p):
                    return
                st = os.stat(p)
            if not _inside(top, p):
                found.setdefault(rel, "outside the copy")
                return
            if stat.S_ISDIR(st.st_mode):
                real = os.path.realpath(p)
                if real not in been:
                    been.add(real)
                    for name in sorted(os.listdir(p)):
                        note(os.path.join(p, name))
            else:
                found[rel] = (link + "\n" if link else "") + _print_of(p, st)
        except (FileNotFoundError, NotADirectoryError):
            pass
        except (OSError, RecursionError):
            found[rel] = "can't be read"

    here = pathlib.Path(cwd_of(ws))
    for folder in [here, *here.parents]:
        if not folder.is_relative_to(top):
            break
        rel = os.path.relpath(folder, top)
        if os.path.islink(folder):
            found[rel] = _link(top, str(folder))
        elif rel != ".":
            found[rel] = "a folder" if os.path.isdir(folder) else "no folder"
        names = {n for n in ("HEAD", "objects", "refs", "commondir") if os.path.lexists(os.path.join(folder, n))}
        if "HEAD" in names and ("commondir" in names or {"objects", "refs"} <= names):
            for name in ("HEAD", "config", "commondir", "config.worktree"):
                note(os.path.join(folder, name))
        for name in (*_STARTS, *_GIT_STARTS):
            note(os.path.join(folder, name))
        dot = os.path.join(folder, ".git")
        if os.path.islink(dot):
            found[os.path.relpath(dot, top)] = _link(top, dot)
        elif not os.path.isdir(dot):
            note(dot)                                   # a file that says where the repository is

    # A repository further down has settings too, and git goes into one it knows about. git also takes a folder with
    # these files for one, whatever it is called
    for root, dirs, files in os.walk(top, onerror=unread):
        names = {*dirs, *files}
        if root != top and ".git" in names:
            dot = os.path.join(root, ".git")
            found[os.path.relpath(dot, top)] = _link(top, dot) if os.path.islink(dot) else "a repository"
            for name in (".git", ".git/config", ".git/commondir", ".git/config.worktree"):
                if name != ".git" or (".git" in files and not os.path.islink(dot)):
                    note(os.path.join(root, name))
        if "HEAD" in names and ("commondir" in names or {"objects", "refs"} <= names):
            for name in ("HEAD", "config", "commondir", "config.worktree"):
                note(os.path.join(root, name))
        if ".git" in dirs:
            dirs.remove(".git")
    called, more = _called(top, str(here), [p for p in found if _NAMES_PROGRAMS.search(p)])
    for rel in [*called, *(ws.get("starts") or {})]:        # once on the list, always looked at
        if rel not in found and rel != LIMIT:
            note(os.path.join(top, rel))
    if more:
        found[LIMIT] = "yes"
    return found


def new_starts(ws: dict[str, Any]) -> list[str]:
    """What the next tool would run or read at its start that the project didn't have, or had otherwise, and nobody
    approved by pressing Apply. An AI that may only change files must not get a program run through the next one."""
    if not ws or ws.get("kind") not in ("worktree", "copy"):
        return []
    known = ws.get("starts")
    if known is None or ws.get("starts_version") != STARTS_VERSION:
        return ["an older thread"]
    now = starts(ws)
    gone = {p for p in known if p not in now and p != LIMIT and not os.path.lexists(os.path.join(ws["path"], p))}
    return sorted(gone | {p for p, what in now.items() if known.get(p) != what or what == "can't be read"})


def git_top(path: str) -> str | None:
    if not shutil.which("git"):
        return None
    r = subprocess.run(["git", *GIT_ID, "-C", path, "rev-parse", "--show-toplevel"], capture_output=True, text=True)
    return r.stdout.strip() if r.returncode == 0 and r.stdout.strip() else None


def _du_mb(path: str, cap_mb: float) -> float:
    total = 0
    for root, _dirs, files in os.walk(path):
        for f in files:
            with contextlib.suppress(OSError):
                total += os.lstat(os.path.join(root, f)).st_size
        if total / 1024 ** 2 > cap_mb:
            break
    return total / 1024 ** 2


def _ignored_by_you(project: str) -> str:
    """Your own ignore lists, which aren't in the project's files. As they are now, before an AI was there."""
    lists = [pathlib.Path(_objects_of(project) or "/nowhere/x").parent / "info/exclude"]
    mine = git(["config", "--type=path", "--get", "core.excludesFile"], project, check=False).stdout.decode(errors="surrogateescape").strip()
    lists.insert(0, pathlib.Path(mine) if mine else pathlib.Path(os.environ.get("XDG_CONFIG_HOME") or pathlib.Path.home() / ".config") / "git/ignore")
    text = ""
    for p in lists:
        with contextlib.suppress(OSError):
            if p.is_file() and p.stat().st_size < 100_000:
                text += p.read_text(errors="replace").rstrip("\n") + "\n"
    return text


def prepare(project: str, work: pathlib.Path, max_mb: float) -> dict[str, Any]:
    """Make the sandbox in `work`. Returns {kind, path, root, sub, base}; cwd = path/sub."""
    if not shutil.which("git"):
        raise SandboxError("git is needed for sandboxes; install git or choose “Work directly in folder”")
    top = git_top(project)
    if top and git(["rev-parse", "--verify", "-q", "HEAD"], top, check=False).returncode == 0:
        sub = os.path.relpath(project, top)
        git(["worktree", "add", "--detach", "-q", str(work), "HEAD"], top)
        dirty = git(["diff", "--binary", "HEAD", "--"], top).stdout
        if dirty.strip():
            git(["apply", "--whitespace=nowarn", "-"], work, inp=dirty, check=False)
        untracked = git(["ls-files", "--others", "--exclude-standard", "-z"], top).stdout.decode(errors="surrogateescape")
        for rel in [x for x in untracked.split("\0") if x]:
            src, dst = pathlib.Path(top) / rel, work / rel
            if src.is_file() and not src.is_symlink():
                dst.parent.mkdir(parents=True, exist_ok=True)
                with contextlib.suppress(OSError):
                    shutil.copy2(src, dst)
        kind, root = "worktree", top
        exclude = _ignored_by_you(top)
    else:
        if top:
            raise SandboxError("this git repository has no commits yet; commit once or choose “Work directly in folder”")
        size = _du_mb(project, max_mb + 1)
        if size > max_mb:
            raise SandboxError(f"the folder is over {max_mb / 1024:.1f} GB, too big to copy into a sandbox; "
                               "choose “Work directly in folder” or raise sandbox_max_mb")
        work.mkdir(parents=True, exist_ok=True)
        r = subprocess.run(["cp", "-a", "--reflink=auto", f"{project}/.", str(work)], capture_output=True, text=True)
        if r.returncode != 0:
            raise SandboxError("couldn't copy the folder: " + r.stderr.strip()[:200])
        kind, root, sub = "copy", project, "."
        exclude = ""
        dot = work / ".git"                                     # a damaged repository
        if dot.is_dir() and not dot.is_symlink():
            shutil.rmtree(dot)
        elif os.path.lexists(dot):
            dot.unlink()
    ws: dict[str, Any] = {"kind": kind, "path": str(work), "root": root, "sub": sub, "exclude": exclude}
    first = ["commit", "-q", "--no-verify", "--allow-empty", "-m", "Obuntu AI: starting point"]
    # A commit in the copy's own .git is for the AI, which may want to see its changes too. Nothing here relies on it
    if kind == "worktree":
        git(["add", "-A"], work)
        git(first, work)
        ws["base"] = git(["rev-parse", "HEAD"], work).stdout.decode().strip()
        _make_data(ws)
    else:       # may hold repositories from anywhere, with settings of their own
        _make_data(ws)
        boxed(ws, ["add", "-A"])
        inner = _inner_repositories(ws, boxed(ws, ["write-tree"]).stdout.decode().strip())
        if inner:
            drop(ws)
            shutil.rmtree(work, ignore_errors=True)
            raise SandboxError(f"this folder has a git repository in it ({inner[0][:200]}), and what an AI changes there couldn't be shown. "
                               "Choose that folder itself, or “Work directly in folder”")
        for args in (["init", "-q"], ["add", "-A"], first):
            boxed(ws, args, change_copy=True, for_the_ai=True)
    boxed(ws, ["add", "-A"])
    _commit(ws, "Obuntu AI: starting point")
    ws["starts"], ws["starts_version"] = starts(ws), STARTS_VERSION
    return ws


def _commit(ws: dict[str, Any], words: str) -> None:
    boxed(ws, ["commit", "-q", "--no-verify", "--allow-empty", "-m", words])
    ws["base"] = boxed(ws, ["rev-parse", "HEAD"]).stdout.decode().strip()


def cwd_of(ws: dict[str, Any]) -> str:
    return ws["path"] if ws.get("sub", ".") == "." else os.path.join(ws["path"], ws["sub"])


_STATUS = {"A": "added", "M": "modified", "D": "deleted", "R": "renamed", "C": "copied", "T": "modified"}


def diff(ws: dict[str, Any], max_patch: int = 150_000, marks: bool = False) -> dict[str, Any]:
    """{sandbox, files:[{path, status, add, del, patch}], truncated, id}. `marks`: also which files can run something
    (`runs`, `look_at`), and every name on its own, a moved file's old one too."""
    if not ws or ws.get("kind") not in ("worktree", "copy"):
        return {"sandbox": False, "files": [], "truncated": False}
    if not os.path.isdir(ws["path"]):
        return {"sandbox": True, "files": [], "truncated": False, "error": "the sandbox is gone"}
    with _alone(ws):
        return _diff(ws, max_patch, marks)


def _diff(ws: dict[str, Any], max_patch: int, marks: bool = False) -> dict[str, Any]:
    work = ws["path"]
    tree = _take_in(ws)
    moved = "--no-renames" if marks else "-M"
    run, at_desk = _for_a_phone(ws, tree, _between(ws, tree, *_ONE_FORM)) if marks else (set(), "")
    # With renames, both have the old and the new name as fields of their own
    stats, out = {}, iter(_fields(_between(ws, tree, "--numstat", "-z", moved)))
    for row in out:
        a, d, path = row.split("\t", 2)
        if not path:
            _, path = next(out), next(out)
        stats[path] = (None if a == "-" else int(a), None if d == "-" else int(d))
    files, out = [], iter(_fields(_between(ws, tree, "--name-status", "-z", moved)))
    for how in out:
        names = (next(out), next(out)) if how[:1] in "RC" else (next(out),)
        a, d = stats.get(names[-1], (None, None))
        files.append({"path": names[-1], "status": _STATUS.get(how[:1], "modified"), "add": a, "del": d, "patch": "", "_names": names,
                      **({"runs": names[-1] in run} if marks else {})})
    truncated, budget = False, max_patch
    for f in files:
        names = f.pop("_names")
        if budget <= 0:
            truncated = True
            continue
        p = _between(ws, tree, moved, paths=names).decode(errors="replace")
        f["patch"] = p[:budget]
        truncated = truncated or len(p) > budget
        budget -= len(p)
    for f in files:
        f["path"] = f["path"].encode(errors="surrogateescape").decode(errors="replace")     # for people; it may be no text
    return {"sandbox": True, "kind": ws["kind"], "path": work, "files": files, "truncated": truncated, "id": tree,
            **({"look_at": sorted(run), "at_desk": at_desk} if marks else {})}


def apply(ws: dict[str, Any], seen: str | None = None, phone: bool = False, walled: bool = False) -> int:
    """Apply the sandbox changes to the real folder; atomically or not at all. Returns files. `seen`: the `id` of the
    diff somebody looked at; anything else is refused. `phone`: asked for from one, which has to have looked, and
    can't put in a file that can run something."""
    if not ws or ws.get("kind") not in ("worktree", "copy"):
        raise SandboxError("this thread works directly in the folder: nothing to apply")
    if not os.path.isdir(ws["path"]):
        raise SandboxError("the sandbox is gone")
    with _alone(ws):
        return _apply(ws, seen, phone, walled)


def _apply(ws: dict[str, Any], seen: str | None, phone: bool = False, walled: bool = False) -> int:
    if phone and not seen:
        raise SandboxError("look at the changes first, then apply them")
    d = _diff(ws, 0)
    if not d["files"]:
        raise SandboxError("no changes to apply")
    tree = d["id"]
    if seen and seen != tree:
        raise SandboxError("the AI's files changed after you looked at them, so nothing was applied. Look again")
    _links_stay_inside(ws, tree)
    patch = _between(ws, tree, *_ONE_FORM)
    if phone or walled:
        made = _makes_a_repository(ws, tree)
        if made is not None:
            raise SandboxError(f"with these changes git would take {made or 'the project'} for a repository of its own, so nothing was applied")
    if phone:
        check_project(ws["root"])
        _, at_desk = _for_a_phone(ws, tree, patch)
        if at_desk:
            raise SandboxError(at_desk)
    chk = boxed(ws, ["apply", "--check", "--whitespace=nowarn", "-"], into_project=patch, check=False)
    if chk.returncode != 0:
        why = next((ln[7:] for ln in chk.stderr.decode(errors="replace").splitlines() if ln.startswith("error: ")), "")
        raise SandboxError("nothing was applied, because files in your folder aren't as they were when the thread started: you changed "
                           f"them, or git converts them (git-crypt, line ends). Copy what you need from {ws['path']} ({why[:200]})")
    # Everything that can take long or go wrong comes before your folder is changed
    known = ws.get("starts") or {}
    now = starts(ws)
    fine = {p: what for p, what in now.items() if known.get(p) != what and (p == LIMIT or _as_shown(ws, tree, p, what))}
    # Shown as deleted: it was in the project's files, and isn't in what is applied
    gone = [p for p in known if p not in now and _blob(ws, ws["base"], p) is not None and _blob(ws, tree, p) is None]
    base = boxed(ws, ["commit-tree", tree, "-m", "Obuntu AI: applied"]).stdout.decode().strip()
    boxed(ws, ["apply", "--whitespace=nowarn", "-"], into_project=patch)
    ws["base"] = base
    ws["starts"] = {**{p: what for p, what in known.items() if p not in gone}, **fine}
    boxed(ws, ["update-ref", "refs/heads/work", ws["base"]])
    return len(d["files"])


def _blob(ws: dict[str, Any], tree: str, path: str) -> bytes | None:
    r = boxed(ws, ["cat-file", "blob", f"{tree}:{path}"], only_data=True, check=False)
    return r.stdout if r.returncode == 0 else None


def _as_shown(ws: dict[str, Any], tree: str, path: str, what: str) -> bool:
    """Is this what the person saw and approves by pressing Apply? What git ignores was not shown."""
    content = what
    if what.startswith("link "):
        to, _, rest = what[5:].partition("\0")
        end, _, content = rest.partition("\n")
        # The link itself, and what is behind it under its own name
        if end.startswith("/") or _blob(ws, tree, path) != os.fsencode(to):
            return False
        if not content:
            return True
    real = os.path.relpath(os.path.realpath(os.path.join(ws["path"], path)), os.path.realpath(ws["path"]))
    if content.startswith("large "):
        there = boxed(ws, ["rev-parse", "--verify", "-q", f"{tree}:{real}"], only_data=True, check=False).stdout.strip()
        return bool(there) and there == boxed(ws, ["hash-object", "--no-filters", "--", real], check=False).stdout.strip()
    was = _blob(ws, tree, real)
    return was is not None and content == hashlib.sha256(was).hexdigest()


# ---- threads from a phone (osmund-hub-link) ---------------------------------------------

_ONE_FORM = ("--binary", "--full-index", "--no-renames")        # the one that osmund-hub-link reads


def _hub_link(*args: str, inp: bytes = b"") -> dict[str, Any]:
    try:
        r = subprocess.run(["osmund-hub-link", "copy", *args], input=inp, capture_output=True, timeout=300)
        d = json.loads(r.stdout)
    except (OSError, ValueError, subprocess.TimeoutExpired):
        raise SandboxError("osmund-hub-link isn't installed or didn't work, and a phone's thread needs it") from None
    if r.returncode != 0 or d.get("error"):
        raise SandboxError(str(d.get("error") or "osmund-hub-link gave no reason")[:600])
    return d


def _for_a_phone(ws: dict[str, Any], tree: str, patch: bytes) -> tuple[set[str], str]:
    """(the changed files that can run something on the computer, why these changes can't be applied from a phone or "").
    The patch is read a second time, by a program that refuses what it doesn't fully understand."""
    if not patch:
        return set(), ""
    d = _hub_link("read", "--root", ws["root"], inp=patch)
    run, only = set(d["look_at"]) | _watched(ws, tree), "so changes to it can be applied at the computer only, after a look"
    at = "so these changes can be applied at the computer only, after a look"
    made = _makes_a_repository(ws, tree)
    if made is not None:
        return run, f"With these changes git would take {made or 'the project'} for a repository of its own, so they can't be applied."
    if d.get("unseen"):
        return run, f"The contents of {d['unseen'][:200]} can't be shown, {at}."
    if run:
        return run, f"{sorted(run)[0][:200]} can run something on the computer or tells an AI there what to do, so these changes can be applied there only, after a look."
    if d.get("by_itself"):
        return run, f"This project has {d['by_itself'][:200]}, which can have any of its files run or read by itself, {only}."
    if d.get("named_by"):
        return run, f"Your own settings name files of this project, or can't be worked out ({d['named_by'][:200]}), {only}."
    hooks = _git_runs(ws["root"])
    return run, f"This project's git has {hooks}, which can have any of its files run, {only}." if hooks else ""


def _watched(ws: dict[str, Any], tree: str) -> set[str]:
    """Changed files that an AI tool at the desk runs or reads when it starts: what `starts` looks at in every thread,
    with the scripts that settings name, and what is behind a link."""
    top = ws["path"]
    real_top = os.path.realpath(top)
    seen = set()
    for p in starts(ws):
        seen |= {p, os.path.relpath(os.path.realpath(os.path.join(top, p)), real_top)}
    return {path for _, path in _new_modes(ws, tree) if path in seen}


def _git_runs(project: str) -> str:
    """What the person's own git has set for this project that runs programs; "" when nothing."""
    if git_top(project) is None:
        return ""
    where = git(["rev-parse", "--path-format=absolute", "--git-path", "hooks"], project, check=False).stdout.decode(errors="surrogateescape").strip()
    # GIT_ID turns hooks off for us, so ask for the setting itself too. All of them at once: local ones, those of this
    # worktree alone, and your own
    r = subprocess.run(["git", "-C", project, "config", "--null", "--show-scope", "--list"], capture_output=True, stdin=subprocess.DEVNULL)
    if r.returncode != 0:
        return "settings that can't be read"
    said = iter(r.stdout.decode(errors="replace").split("\0"))
    keys = {(scope, pair.split("\n", 1)[0].lower()) for scope, pair in zip(said, said)}
    common = git(["rev-parse", "--path-format=absolute", "--git-common-dir"], project, check=False).stdout.decode(errors="surrogateescape").strip()
    for folder in {where, os.path.join(common, "hooks")} - {"/dev/null", ""}:
        with contextlib.suppress(OSError):
            if any(not n.endswith(".sample") for n in os.listdir(folder)):
                return "hooks"
    if any(k == "core.hookspath" or re.match(r"hook\..*\.command$", k) for _, k in keys):
        return "hooks"
    runs = re.compile(r"^(core\.(fsmonitor|sshcommand|editor|pager|gitproxy|askpass)|filter\..*|diff\..*\.(command|textconv)|diff\.external|merge\..*\.driver|alias\..*"
                      r"|credential\..*|pager\..*|gpg\..*(program|command)|include.*|interactive\.difffilter|sequence\.editor|.*tool\..*\.cmd"
                      r"|trailer\..*\.(command|cmd)|uploadpack\.packobjectshook|core\.alternaterefscommand|remote\..*\.(uploadpack|receivepack))$")
    found = sorted(k for scope, k in keys if scope in ("local", "worktree") and runs.match(k))
    return f"the setting {found[0]}" if found else ""


def _makes_a_repository(ws: dict[str, Any], tree: str) -> str | None:
    """A folder that git, or a tool, would take for a repository once these changes are in: then what is in it counts as
    settings. Only folders that something changes in."""
    now = _new_modes(ws, tree)
    there, gone = set(), set()
    for mode, path in now:
        low = path.lower()
        if mode == "000000":
            gone.add(low)
            continue
        there.add(low)
        there.update(low[:i] for i, c in enumerate(low) if c == "/")
    folders = {path[:i] for _, path in now for i, c in enumerate(path) if c == "/"} | {""}

    def has(folder: str, name: str) -> bool:
        path = f"{folder}/{name}" if folder else name
        if path.lower() in there:
            return True
        try:
            names = os.listdir(os.path.join(ws["root"], folder))
        except OSError:
            return False
        return any(n.lower() == name and f"{folder}/{n}".lstrip("/").lower() not in gone for n in names)

    for folder in sorted(folders):
        if has(folder, "head") and (has(folder, "commondir") or (has(folder, "objects") and has(folder, "refs"))):
            return folder
    return None


def check_project(folder: str) -> None:
    """A project that can't be read throughout isn't one for a phone."""
    _hub_link("check", "--folder", folder)


def hide_git(ws: dict[str, Any]) -> None:
    """A walled thread's copy has no .git of the project's: what it refers to isn't in that sandbox, and we don't need it."""
    if ws.get("kind") not in ("worktree", "copy") or ws.get("no_git"):
        return
    with _alone(ws):
        _adopt(ws)
        dot = pathlib.Path(ws["path"]) / ".git"
        if dot.is_dir() and not dot.is_symlink():
            remove_all(dot)
        elif os.path.lexists(dot):
            dot.unlink()
    ws["no_git"] = True


def remove_all(path: str | pathlib.Path) -> None:
    _open_up(str(path))
    shutil.rmtree(path, ignore_errors=True)


def _open_up(top: str) -> None:
    """So that folders the AI locked can be emptied."""
    def unlock(p: str) -> None:
        fd = os.open(p, os.O_PATH | os.O_NOFOLLOW | os.O_CLOEXEC)       # this very folder, not what may take its place
        try:
            mode = os.fstat(fd).st_mode
            if stat.S_ISDIR(mode) and mode & 0o700 != 0o700:
                os.chmod(f"/proc/self/fd/{fd}", stat.S_IMODE(mode) | 0o700)
        finally:
            os.close(fd)
    with contextlib.suppress(OSError):
        unlock(top)
    for root, dirs, _files in os.walk(top):     # from the top: opened before it is entered
        for d in dirs:
            with contextlib.suppress(OSError):
                unlock(os.path.join(root, d))


def discard(ws: dict[str, Any]) -> None:
    if not ws or ws.get("kind") not in ("worktree", "copy"):
        raise SandboxError("this thread works directly in the folder: there is no sandbox to discard")
    with _alone(ws):
        _adopt(ws)
        _open_up(ws["path"])
        _start_over(ws)
        boxed(ws, ["reset", "-q", "--hard", ws["base"]], change_copy=True)
        boxed(ws, ["clean", "-q", "-ffd"], change_copy=True)
        known = ws.get("starts") or {}
        if any("large " in what for what in known.values()):        # written again, so with another time
            for p, what in starts(ws).items():
                if "large " in what and known.get(p) != what and _as_shown(ws, ws["base"], p, what):
                    known[p] = what


def has_changes(ws: dict[str, Any]) -> bool:
    """Is there something in the copy that isn't in your folder? Also yes when that can't be found out:
    whoever asks is about to throw the copy away."""
    try:
        return bool(diff(ws, max_patch=0).get("files"))
    except Exception:  # noqa: BLE001
        return True


def drop(ws: dict[str, Any]) -> None:
    if not ws or ws.get("kind") not in ("worktree", "copy") or not ws.get("path"):
        return
    shutil.rmtree(_data(ws), ignore_errors=True)
    with contextlib.suppress(OSError):
        os.unlink(f"{ws['path']}.lock")
    _open_up(ws["path"])
    if ws["kind"] == "worktree" and ws.get("root"):
        shutil.rmtree(ws["path"], ignore_errors=True)       # not `worktree remove`: it reads the copy's .git
        git(["worktree", "prune"], ws["root"], check=False)
