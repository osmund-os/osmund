"""Resolve OSmund monorepo AI hub/VM paths (with Obuntu OS checkout fallback) and local model storage.

Inside the `osmund-os/osmund` monorepo (`ai/`), runtime Python packages live in `ai/hub/lib`
and the practice VM helper lives in `ai/tools/vm`. External OS checkouts can still be pointed
at via `OSMUND_OS_DIR` or `OBUNTU_OS_DIR`.

Pure stdlib; safe to import from any tool or test.
"""
from __future__ import annotations

import os
import pathlib
import sys

AI_REPO = pathlib.Path(__file__).resolve().parent.parent
MONOREPO_ROOT = AI_REPO.parent


def find_os_dir() -> pathlib.Path | None:
    """Return the companion OS checkout root if present, else None."""
    for var in ("OSMUND_OS_DIR", "OBUNTU_OS_DIR"):
        env = os.environ.get(var, "").strip()
        if env:
            p = pathlib.Path(env).expanduser().resolve()
            return p if p.is_dir() else None
    for cand in (MONOREPO_ROOT / "os/linux", AI_REPO, MONOREPO_ROOT, MONOREPO_ROOT.parent / "obuntu"):
        if (cand / "overlay").is_dir():
            return cand.resolve()
    return None


def os_dir() -> pathlib.Path:
    """Return the companion OS checkout path (may not exist if unset and no sibling exists)."""
    found = find_os_dir()
    if found is not None:
        return found
    for var in ("OSMUND_OS_DIR", "OBUNTU_OS_DIR"):
        env = os.environ.get(var, "").strip()
        if env:
            return pathlib.Path(env).expanduser()
    return MONOREPO_ROOT / "os/linux"


def overlay_dir() -> pathlib.Path:
    return os_dir() / "overlay"


def obuntu_lib_dir() -> pathlib.Path:
    for var in ("OSMUND_OS_DIR", "OBUNTU_OS_DIR"):
        env = os.environ.get(var, "").strip()
        if env:
            p = pathlib.Path(env).expanduser().resolve() / "overlay/usr/local/lib/obuntu"
            if p.is_dir():
                return p
    hub_lib = AI_REPO / "hub/lib"
    if hub_lib.is_dir():
        return hub_lib
    return overlay_dir() / "usr/local/lib/obuntu"


osmund_lib_dir = obuntu_lib_dir


def vm_tools_dir() -> pathlib.Path:
    local_vm = AI_REPO / "tools/vm"
    if (local_vm / "obuntu_vm.py").is_file():
        return local_vm
    return os_dir() / "tools/vm"


def add_obuntu_lib() -> pathlib.Path:
    p = obuntu_lib_dir()
    s = str(p)
    if p.is_dir() and s not in sys.path:
        sys.path.insert(0, s)
    return p


add_osmund_lib = add_obuntu_lib


def add_vm_tools() -> pathlib.Path:
    p = vm_tools_dir()
    s = str(p)
    if p.is_dir() and s not in sys.path:
        sys.path.insert(0, s)
    return p


def models_dir() -> pathlib.Path:
    """Local models/datasets directory (never committed to git)."""
    for var in ("OSMUND_MODELS_DIR", "OBUNTU_MODELS_DIR"):
        env = os.environ.get(var, "").strip()
        if env:
            return pathlib.Path(env).expanduser()
    osmund_default = pathlib.Path.home() / "osmund-models"
    obuntu_default = pathlib.Path.home() / "obuntu-models"
    if osmund_default.is_dir() or not obuntu_default.is_dir():
        return osmund_default
    return obuntu_default
