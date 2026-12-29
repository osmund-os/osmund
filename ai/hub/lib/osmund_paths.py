"""OSmund-first XDG, system, and brand asset path resolver with legacy `obuntu` read fallbacks.

Primary paths:
  - Config:  $XDG_CONFIG_HOME/osmund   (~/.config/osmund)
  - Data:    $XDG_DATA_HOME/osmund     (~/.local/share/osmund)
  - State:   $XDG_STATE_HOME/osmund    (~/.local/state/osmund)
  - Runtime: $XDG_RUNTIME_DIR/osmund   (or /run/osmund)
  - System:  /etc/osmund, /usr/share/osmund, /run/osmund

Legacy `obuntu` paths are kept strictly as read/compatibility fallbacks when the primary
OSmund path does not exist yet.
"""
from __future__ import annotations

import os
import pathlib

BRAND_NAME = "OSmund"
BRAND_URL = "https://osmund.uk"
BRAND_REPO = "https://github.com/osmund-os/osmund"
BRAND_HF = "https://huggingface.co/osmund-os"


def _xdg(var: str, default_sub: str) -> pathlib.Path:
    raw = os.environ.get(var, "").strip()
    return pathlib.Path(raw).expanduser() if raw else pathlib.Path.home() / default_sub


def config_dir() -> pathlib.Path:
    return _xdg("XDG_CONFIG_HOME", ".config") / "osmund"


def legacy_config_dir() -> pathlib.Path:
    return _xdg("XDG_CONFIG_HOME", ".config") / "obuntu"


def data_dir() -> pathlib.Path:
    return _xdg("XDG_DATA_HOME", ".local/share") / "osmund"


def legacy_data_dir() -> pathlib.Path:
    return _xdg("XDG_DATA_HOME", ".local/share") / "obuntu"


def state_dir() -> pathlib.Path:
    return _xdg("XDG_STATE_HOME", ".local/state") / "osmund"


def legacy_state_dir() -> pathlib.Path:
    return _xdg("XDG_STATE_HOME", ".local/state") / "obuntu"


def runtime_dir() -> pathlib.Path:
    raw = os.environ.get("XDG_RUNTIME_DIR", "").strip()
    return (pathlib.Path(raw) / "osmund") if raw else pathlib.Path("/run/osmund")


def legacy_runtime_dir() -> pathlib.Path:
    raw = os.environ.get("XDG_RUNTIME_DIR", "").strip()
    return (pathlib.Path(raw) / "obuntu") if raw else pathlib.Path("/run/obuntu")


def etc_dir() -> pathlib.Path:
    return pathlib.Path("/etc/osmund")


def legacy_etc_dir() -> pathlib.Path:
    return pathlib.Path("/etc/obuntu")


def share_dir() -> pathlib.Path:
    return pathlib.Path("/usr/share/osmund")


def legacy_share_dir() -> pathlib.Path:
    return pathlib.Path("/usr/share/obuntu")


def run_dir() -> pathlib.Path:
    return pathlib.Path("/run/osmund")


def legacy_run_dir() -> pathlib.Path:
    return pathlib.Path("/run/obuntu")


def resolve_read(rel: str, *, kind: str) -> pathlib.Path:
    """Return primary OSmund path if present, else legacy `obuntu` path if present, else primary OSmund path."""
    pairs = {
        "config": (config_dir(), legacy_config_dir()),
        "data": (data_dir(), legacy_data_dir()),
        "state": (state_dir(), legacy_state_dir()),
        "runtime": (runtime_dir(), legacy_runtime_dir()),
        "etc": (etc_dir(), legacy_etc_dir()),
        "share": (share_dir(), legacy_share_dir()),
        "run": (run_dir(), legacy_run_dir()),
    }
    if kind not in pairs:
        raise ValueError(f"Unknown path kind: {kind!r}")
    primary_root, legacy_root = pairs[kind]
    primary = primary_root / rel
    if primary.exists():
        return primary
    legacy = legacy_root / rel
    if legacy.exists():
        return legacy
    return primary


def brand_logo_path(variant: str = "scarlet") -> pathlib.Path:
    """Locate the OSmund Ring + Scarlet Arc SVG logo from `core/brand/svg/` or `/usr/share/osmund/brand/`."""
    fname = f"osmund-logo-{variant}.svg" if variant != "default" else "osmund-logo.svg"
    repo_candidate = pathlib.Path(__file__).resolve().parents[3] / "core/brand/svg" / fname
    if repo_candidate.is_file():
        return repo_candidate
    sys_candidate = share_dir() / "brand" / fname
    if sys_candidate.is_file():
        return sys_candidate
    return repo_candidate
