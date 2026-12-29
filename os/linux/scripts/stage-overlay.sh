#!/usr/bin/env bash
# Stages a complete, ready-to-ship OSmund Linux overlay tree by combining:
#   - os/linux/overlay/ (Ubuntu 26.04 LTS delta, stripping dev-only *_tests.py & __pycache__)
#   - core/ui/quickshell/ (single shared 72-file Qt6/QML desktop shell, zero duplication)
#   - core/themes/manifest.json -> core/themes/linux/* + core/brand/wallpapers/*
#
# Used by build-iso.sh (for live ISO graphical installer + offline overlay) and
# build-apt-repo.sh (for signed osmund-overlay.tar.gz).
#
# Usage: stage-overlay.sh <dest-dir>
set -euo pipefail

DEST="${1:?usage: stage-overlay.sh <dest-dir>}"
LINUX_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
REPO_ROOT="$(cd "${LINUX_DIR}/../.." && pwd)"
OVERLAY_DIR="${LINUX_DIR}/overlay"
CORE_DIR="${REPO_ROOT}/core"

python3 - "${OVERLAY_DIR}" "${CORE_DIR}" "${DEST}" <<'PY'
import json
import os
import shutil
import stat
import sys
from pathlib import Path

os.umask(0o022)
overlay_dir = Path(sys.argv[1]).resolve()
core_dir = Path(sys.argv[2]).resolve()
dest = Path(sys.argv[3]).resolve()

quickshell_src = core_dir / "ui" / "quickshell"
manifest_path = core_dir / "themes" / "manifest.json"
themes_linux_dir = core_dir / "themes" / "linux"

assert quickshell_src.is_dir(), f"Missing {quickshell_src}"
assert manifest_path.is_file(), f"Missing {manifest_path}"

RUNTIME_SELF_TESTS = {
    "usr/local/lib/obuntu/voice/voice_tests.py",
    "usr/local/lib/obuntu/computer/providers/provider_tests.py",
    "usr/local/lib/obuntu/computer/pilot_loop_tests.py",
    "usr/local/lib/obuntu/computer/macro_gui_tests.py",
    "usr/local/lib/obuntu/computer/apps_tests.py",
}
DEV_ONLY_FILES = {
    "usr/local/lib/obuntu/companion/interop_driver.js",
    "usr/local/lib/obuntu/companion/standin_phone.py",
}

if dest.exists():
    shutil.rmtree(dest)
dest.mkdir(parents=True)

copied = 0
for root, dirs, files in os.walk(overlay_dir):
    dirs[:] = [d for d in dirs if d != "__pycache__"]
    for fname in sorted(files):
        if fname.endswith(".pyc"):
            continue
        src = Path(root) / fname
        rel = src.relative_to(overlay_dir).as_posix()
        if (rel.endswith("_tests.py") and rel not in RUNTIME_SELF_TESTS) or rel in DEV_ONLY_FILES:
            continue
        dst = dest / rel
        dst.parent.mkdir(parents=True, exist_ok=True)
        if src.is_symlink():
            os.symlink(os.readlink(src), dst)
        else:
            shutil.copy2(src, dst)
            mode = stat.S_IMODE(src.stat().st_mode)
            os.chmod(dst, (0o755 if (mode & 0o111) else 0o644))
        copied += 1

# Inject shared core/ui/quickshell/
for qsrc in sorted(quickshell_src.rglob("*")):
    if not qsrc.is_file() or "__pycache__" in qsrc.parts:
        continue
    qrel = qsrc.relative_to(quickshell_src)
    qdst = dest / "usr/share/obuntu/quickshell" / qrel
    qdst.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(qsrc, qdst)
    mode = stat.S_IMODE(qsrc.stat().st_mode)
    os.chmod(qdst, 0o755 if (mode & 0o111) else 0o644)
    copied += 1

# Inject canonical themes from core/themes/manifest.json
manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
for tid, tmeta in sorted(manifest["themes"].items()):
    tdir = themes_linux_dir / tid
    for fname in ("theme.toml", "colors.toml"):
        tsrc = tdir / fname
        assert tsrc.is_file(), f"Missing {tsrc}"
        tdst = dest / "usr/share/obuntu/themes" / tid / fname
        tdst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(tsrc, tdst)
        os.chmod(tdst, 0o644)
        copied += 1
    wall_rel = tmeta.get("wallpaper")
    if wall_rel:
        wsrc = core_dir / wall_rel
        assert wsrc.is_file(), f"Missing {wsrc}"
        wdst = dest / "usr/share/obuntu/themes" / tid / f"wallpaper{wsrc.suffix.lower()}"
        shutil.copy2(wsrc, wdst)
        os.chmod(wdst, 0o644)
        copied += 1

# Inject shared declarative layouts from core/layouts/*.json when present
layouts_src = core_dir / "layouts"
if layouts_src.is_dir():
    for lsrc in sorted(layouts_src.glob("*.json")):
        if not lsrc.is_file():
            continue
        ldst = dest / "usr/share/obuntu/layouts" / lsrc.name
        ldst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(lsrc, ldst)
        os.chmod(ldst, 0o644)
        copied += 1

osmund_share = dest / "usr/share/osmund"
osmund_share.mkdir(parents=True, exist_ok=True)
for sub in (
    "quickshell", "themes", "layouts", "branding", "hypr", "menu", "greeter", "greetd",
    "foot", "fuzzel", "mako", "waybar", "flea", "thunar", "android", "winapp", "migrations",
):
    dst_link = osmund_share / sub
    if not dst_link.exists() and not dst_link.is_symlink():
        os.symlink(f"../obuntu/{sub}", dst_link)
for link_rel, target in (
    ("etc/osmund", "obuntu"),
    ("usr/local/lib/osmund", "obuntu"),
    ("usr/share/wayland-sessions/osmund.desktop", "obuntu.desktop"),
):
    lp = dest / link_rel
    lp.parent.mkdir(parents=True, exist_ok=True)
    if not lp.exists() and not lp.is_symlink():
        os.symlink(target, lp)
bin_dir = dest / "usr/local/bin"
if bin_dir.is_dir():
    for entry in sorted(bin_dir.iterdir()):
        if entry.name.startswith("obuntu-"):
            alias = bin_dir / ("osmund-" + entry.name.removeprefix("obuntu-"))
            if not alias.exists() and not alias.is_symlink():
                os.symlink(entry.name, alias)
print(f"[stage-overlay] Staged {copied} files (os/linux/overlay + shared core/ui/quickshell + core/themes) into {dest}")
PY
