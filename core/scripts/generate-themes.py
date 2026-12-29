#!/usr/bin/env python3
"""Generate Linux TOML, Windows JSON, and Web CSS theme files from themes/manifest.json.

Usage:
  python3 scripts/generate-themes.py           # regenerate all targets
  python3 scripts/generate-themes.py --check   # exit non-zero if any target drifts
"""
from __future__ import annotations

import argparse
import json
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
MANIFEST = ROOT / "themes" / "manifest.json"
REQUIRED_KEYS = ("bg", "surface", "fg", "muted", "accent", "accent2", "border", "red", "green", "yellow", "cyan")
HEX_COLOR_RE = re.compile(r"^#[0-9a-fA-F]{6}$")


def validate_manifest(manifest: dict) -> list[str]:
    errors: list[str] = []
    themes = manifest.get("themes")
    if not isinstance(themes, dict) or not themes:
        return ["manifest.json must contain a non-empty 'themes' object"]

    for key, expected_appearance in (("default_dark", "dark"), ("default_light", "light")):
        tid = manifest.get(key)
        if tid not in themes:
            errors.append(f"{key} '{tid}' not found in themes")
        elif themes[tid].get("appearance") != expected_appearance:
            errors.append(f"{key} '{tid}' must have appearance '{expected_appearance}'")

    for tid, t in themes.items():
        if t.get("id") != tid:
            errors.append(f"theme '{tid}' has mismatched id '{t.get('id')}'")
        if t.get("appearance") not in ("dark", "light"):
            errors.append(f"theme '{tid}' has invalid appearance '{t.get('appearance')}'")
        wallpaper = t.get("wallpaper")
        if not wallpaper or not (ROOT / wallpaper).is_file():
            errors.append(f"theme '{tid}' wallpaper missing: {wallpaper}")
        colors = t.get("colors")
        if not isinstance(colors, dict):
            errors.append(f"theme '{tid}' missing 'colors' object")
            continue
        for k in REQUIRED_KEYS:
            val = colors.get(k)
            if not isinstance(val, str) or not HEX_COLOR_RE.match(val):
                errors.append(f"theme '{tid}' colour '{k}' invalid hex: {val!r}")
    return errors


def render_linux_theme_toml(t: dict) -> str:
    return (
        "[theme]\n"
        f'name = "{t["id"]}"\n'
        f'display_name = "{t["name"]}"\n'
        f'appearance = "{t["appearance"]}"\n'
    )


def render_linux_colors_toml(t: dict) -> str:
    lines = ["[colors]"]
    for k in REQUIRED_KEYS:
        lines.append(f'{k} = "{t["colors"][k].lower()}"')
    return "\n".join(lines) + "\n"


def render_windows_json(manifest: dict) -> str:
    themes = {}
    for tid, t in manifest["themes"].items():
        themes[tid] = {
            "id": tid,
            "name": t["name"],
            "mode": t["appearance"],
            "colors": {k: t["colors"][k].lower() for k in REQUIRED_KEYS},
        }
    return json.dumps(
        {
            "default_theme": manifest["default_dark"],
            "default_light_theme": manifest["default_light"],
            "themes": themes,
        },
        indent=2,
    ) + "\n"


def render_web_css(manifest: dict) -> str:
    d = manifest["themes"]["osmund-admiralty"]["colors"]
    l = manifest["themes"]["osmund-dover-chalk"]["colors"]
    return f"""/* Generated from osmund-os/core themes/manifest.json — DO NOT EDIT BY HAND */
:root, [data-theme="dark"] {{
  --osmund-bg-0: {d['bg'].upper()};
  --osmund-bg-1: {d['surface'].upper()};
  --osmund-bg-2: #091B42;
  --osmund-brand-navy: {d['accent2'].upper()};
  --osmund-border: {d['border'].upper()};
  --osmund-fg-0: {d['fg'].upper()};
  --osmund-fg-1: {d['muted'].upper()};
  --osmund-accent: {d['accent'].upper()};
  --osmund-accent-hover: #A60D26;
  --osmund-success: {d['green'].upper()};
  --osmund-warning: {d['yellow'].upper()};
  --osmund-info: {d['cyan'].upper()};
  --osmund-font-sans: "Inter", -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif;
  --osmund-font-mono: "JetBrains Mono", ui-monospace, monospace;
}}
[data-theme="light"] {{
  --osmund-bg-0: {l['bg'].upper()};
  --osmund-bg-1: #FFFFFF;
  --osmund-bg-2: {l['surface'].upper()};
  --osmund-brand-navy: {l['accent2'].upper()};
  --osmund-border: {l['border'].upper()};
  --osmund-fg-0: {l['fg'].upper()};
  --osmund-fg-1: {l['muted'].upper()};
  --osmund-accent: {l['accent'].upper()};
  --osmund-accent-hover: #A60D26;
  --osmund-success: {l['green'].upper()};
  --osmund-warning: {l['yellow'].upper()};
  --osmund-info: {l['cyan'].upper()};
}}
"""


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()

    manifest = json.loads(MANIFEST.read_text(encoding="utf-8"))
    errors = validate_manifest(manifest)
    if errors:
        for err in errors:
            print(f"INVALID MANIFEST: {err}", file=sys.stderr)
        return 1
    outputs: dict[pathlib.Path, str] = {}
    for tid, t in manifest["themes"].items():
        outputs[ROOT / "themes" / "linux" / tid / "theme.toml"] = render_linux_theme_toml(t)
        outputs[ROOT / "themes" / "linux" / tid / "colors.toml"] = render_linux_colors_toml(t)
    outputs[ROOT / "themes" / "windows" / "osmund-themes.json"] = render_windows_json(manifest)
    outputs[ROOT / "themes" / "web" / "tokens.css"] = render_web_css(manifest)

    drifted = []
    for path, expected in outputs.items():
        if args.check:
            if not path.is_file() or path.read_text(encoding="utf-8") != expected:
                drifted.append(str(path.relative_to(ROOT)))
        else:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(expected, encoding="utf-8")

    if args.check:
        if drifted:
            print("DRIFTED:", ", ".join(drifted), file=sys.stderr)
            return 1
        print(f"OK: {len(outputs)} generated theme artifacts match themes/manifest.json")
    else:
        print(f"Wrote {len(outputs)} theme artifacts from themes/manifest.json")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
