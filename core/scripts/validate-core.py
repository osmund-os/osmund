#!/usr/bin/env python3
"""Validate OSmund Core invariants across QML, JSON specs, brand assets, and Rust crates.

Checks:
  1. All 73 shared Quickshell QML files exist, have balanced delimiters (comment/string aware),
     contain valid imports, and carry zero stale legacy fallback palette tokens.
  2. Theme fallback singletons (`Theme.qml`, `shell.qml`, `spacedock/Commons/Color.qml`,
     `RichTextRender.js`) match `osmund-admiralty` in `core/themes/manifest.json`.
  3. All canonical JSON specs (`manifest.json`, `osmund-mcp-contract.json`,
     `controls-v3.3.1.json`, `commands.json`) parse cleanly and satisfy required schemas.
  4. Zero `unsafe` blocks/fns/impls/traits in `core/crates/` and `runtimes/abi-core/`.
  5. Zero `dyn` dispatch in hot-path core crates (`osmund-core`, `osmund-mcp`, `abi-core`).
"""
from __future__ import annotations

import json
import pathlib
import re
import sys

REPO_ROOT = pathlib.Path(__file__).resolve().parents[2]
CORE_ROOT = REPO_ROOT / "core"
QUICKSHELL_DIR = CORE_ROOT / "ui" / "quickshell"
# A guard against files going missing, not a count to keep up: an exact number broke main whenever two pull requests
# each added a file. Raise it now and then.
LEAST_QML_FILES = 160
LEGACY_HEX_TOKENS = (
    "#0b0e14",
    "#0b0f17",
    "#141a24",
    "#161d2b",
    "#3b6dff",
    "#38bdf8",
    "#c8f560",
    "#263145",
    "#263042",
)


def check_balanced_qml(path: pathlib.Path, text: str) -> list[str]:
    """Lightweight string/comment/regex-aware delimiter balance check for QML files."""
    errors: list[str] = []
    stack: list[tuple[str, int]] = []
    pairs = {"{": "}", "(": ")", "[": "]"}
    closing = {v: k for k, v in pairs.items()}

    i = 0
    n = len(text)
    line = 1
    in_line_comment = False
    in_block_comment = False
    in_string: str | None = None
    prev_sig = ""

    while i < n:
        ch = text[i]
        nxt = text[i + 1] if i + 1 < n else ""

        if ch == "\n":
            line += 1
            in_line_comment = False
            i += 1
            continue

        if in_line_comment:
            i += 1
            continue

        if in_block_comment:
            if ch == "*" and nxt == "/":
                in_block_comment = False
                i += 2
            else:
                i += 1
            continue

        if in_string is not None:
            if ch == "\\":
                i += 2
                continue
            if ch == in_string:
                in_string = None
            i += 1
            continue

        if ch == "/" and nxt == "/":
            in_line_comment = True
            i += 2
            continue
        if ch == "/" and nxt == "*":
            in_block_comment = True
            i += 2
            continue
        if ch in ('"', "'", "`"):
            in_string = ch
            prev_sig = ch
            i += 1
            continue
        # Handle JS regex literals like `/foo\/bar/g`
        if ch == "/" and prev_sig in ("", "=", "(", "[", "{", ",", ":", ";", "!", "?", "&", "|", "\n"):
            j = i + 1
            in_class = False
            closed = False
            while j < n and text[j] != "\n":
                c = text[j]
                if c == "\\":
                    j += 2
                    continue
                if c == "[":
                    in_class = True
                elif c == "]":
                    in_class = False
                elif c == "/" and not in_class:
                    closed = True
                    j += 1
                    break
                j += 1
            if closed:
                prev_sig = "/"
                i = j
                continue

        if ch in pairs:
            stack.append((ch, line))
        elif ch in closing:
            if not stack or stack[-1][0] != closing[ch]:
                errors.append(f"{path.relative_to(REPO_ROOT)}:{line}: unmatched '{ch}'")
                return errors
            stack.pop()

        if not ch.isspace():
            prev_sig = ch
        i += 1

    if in_block_comment:
        errors.append(f"{path.relative_to(REPO_ROOT)}: unterminated block comment")
    if in_string is not None:
        errors.append(f"{path.relative_to(REPO_ROOT)}: unterminated string literal")
    for opener, oline in stack:
        errors.append(f"{path.relative_to(REPO_ROOT)}:{oline}: unclosed '{opener}'")
    return errors


def validate_quickshell(admiralty: dict[str, str]) -> list[str]:
    errors: list[str] = []
    qml_files = sorted(QUICKSHELL_DIR.rglob("*.qml"))
    if len(qml_files) < LEAST_QML_FILES:
        errors.append(f"only {len(qml_files)} QML files found, there should be at least {LEAST_QML_FILES}")

    for qml in qml_files:
        text = qml.read_text(encoding="utf-8")
        if "<<<<<<<" in text or ">>>>>>>" in text:
            errors.append(f"{qml.relative_to(REPO_ROOT)}: contains git merge conflict markers")
        if "import " not in text:
            errors.append(f"{qml.relative_to(REPO_ROOT)}: missing QML import declaration")
        errors.extend(check_balanced_qml(qml, text))
        lower = text.lower()
        for legacy in LEGACY_HEX_TOKENS:
            if legacy in lower:
                errors.append(f"{qml.relative_to(REPO_ROOT)}: stale legacy colour token {legacy}")

    # Verify Admiralty Dark fallback parity in core theme singletons & helpers
    theme_qml = (QUICKSHELL_DIR / "theme" / "Theme.qml").read_text(encoding="utf-8")
    shell_qml = (QUICKSHELL_DIR / "shell.qml").read_text(encoding="utf-8")
    color_qml = (QUICKSHELL_DIR / "spacedock" / "Commons" / "Color.qml").read_text(encoding="utf-8")
    rich_js = (QUICKSHELL_DIR / "controls" / "RichTextRender.js").read_text(encoding="utf-8")

    for k, hex_val in admiralty.items():
        if f'{k}: "{hex_val}"' not in theme_qml:
            errors.append(f"Theme.qml missing Admiralty fallback {k}={hex_val}")
        if f'{k}: "{hex_val}"' not in shell_qml:
            errors.append(f"shell.qml missing Admiralty fallback {k}={hex_val}")
    for layout_token in ("/osmund/current/layout.json", "barPosition", "dockMode", "launcherStyle"):
        if layout_token not in theme_qml:
            errors.append(f"Theme.qml missing declarative layout token {layout_token!r}")

    color_map = {
        "background": admiralty["bg"],
        "surface": admiralty["surface"],
        "foreground": admiralty["fg"],
        "muted": admiralty["muted"],
        "accent": admiralty["accent"],
        "warning": admiralty["yellow"],
        "urgent": admiralty["red"],
        "border": admiralty["border"],
    }
    for prop, hex_val in color_map.items():
        if f'property color {prop}: "{hex_val}"' not in color_qml:
            errors.append(f"spacedock/Commons/Color.qml missing Admiralty fallback {prop}={hex_val}")

    for k in ("bg", "surface", "fg", "muted", "accent", "border"):
        if admiralty[k] not in rich_js:
            errors.append(f"RichTextRender.js missing Admiralty fallback {k}={admiralty[k]}")

    overlay_qml = (QUICKSHELL_DIR / "overlays" / "ComputerOverlay.qml").read_text(encoding="utf-8")
    if "grace_remaining_ms" not in overlay_qml or "grace_total_ms" not in overlay_qml:
        errors.append("ComputerOverlay.qml must consume grace_remaining_ms & grace_total_ms from hud.json")

    glass_rim = QUICKSHELL_DIR / "controls" / "GlassRim.qml"
    if not glass_rim.is_file():
        errors.append("controls/GlassRim.qml missing")
    else:
        glass_text = glass_rim.read_text(encoding="utf-8")
        if "alphas: [0.11" not in glass_text:
            errors.append("GlassRim.qml must keep peak elevation shadow alpha <= 0.11 (below Hyprland ignore_alpha)")

    stale_ui_labels = (
        '"Obuntu AI"',
        '"Obuntu Voice"',
        '"Obuntu Companion"',
        '"Hey Obuntu"',
        '"Install Obuntu"',
        '"Obuntu Setup"',
        '"Obuntu Dock"',
        '"Report to Obuntu"',
    )
    interactive_re = re.compile(r"\b(MouseArea|TapHandler|TextInput|TextEdit)\b")
    accessible_exempt = {
        "controls/PointerSpy.qml",        # invisible pointer-position tracker
        "controls/PopupDismiss.qml",      # invisible backdrop click-dismiss helper
        "overlays/HotCornersOverlay.qml", # 3x3px invisible edge sensor
        "overlays/ComputerOverlay.qml",   # intentionally Accessible.ignored so AI cannot approve itself
    }
    for qml in qml_files:
        text = qml.read_text(encoding="utf-8")
        rel_qs = qml.relative_to(QUICKSHELL_DIR).as_posix()
        if "//@ pragma AppId dev.obuntu." in text:
            errors.append(f"{qml.relative_to(REPO_ROOT)}: legacy AppId pragma must use uk.osmund.*")
        for stale in stale_ui_labels:
            if stale in text:
                errors.append(f"{qml.relative_to(REPO_ROOT)}: stale user-facing brand string {stale}")
        if rel_qs not in accessible_exempt and interactive_re.search(text):
            if "Accessible.role" not in text or "Accessible.name" not in text:
                errors.append(
                    f"{qml.relative_to(REPO_ROOT)}: interactive QML must declare Accessible.role and Accessible.name for Zero-Vision Semantic UI"
                )

    for ctrl in ("ObButton.qml", "ObChip.qml", "ObField.qml", "ObRow.qml", "ObSlider.qml", "ObToggle.qml"):
        ctrl_text = (QUICKSHELL_DIR / "controls" / ctrl).read_text(encoding="utf-8")
        if "property string semanticId" not in ctrl_text or "objectName:" not in ctrl_text:
            errors.append(f"controls/{ctrl} must expose semanticId and objectName for Zero-Vision Semantic UI")

    ui_desc = (QUICKSHELL_DIR / "overlays" / "UiDescribe.qml").read_text(encoding="utf-8")
    if "actionsFor(" not in ui_desc or "osmund-computer-hud" not in ui_desc:
        errors.append("overlays/UiDescribe.qml must emit deterministic actions and exclude osmund-computer-hud")

    menu_qml = (QUICKSHELL_DIR / "overlays" / "MenuOverlay.qml").read_text(encoding="utf-8")
    if "color: Theme.scrim" in menu_qml:
        errors.append("overlays/MenuOverlay.qml must NOT paint a full-screen Theme.scrim backdrop (must match Windows floating card 1:1)")
    if "DisplaySafeArea.insetsFor" not in menu_qml:
        errors.append("overlays/MenuOverlay.qml must apply DisplaySafeArea.insetsFor margins")

    if (QUICKSHELL_DIR / "theme" / "SafeArea.qml").exists():
        errors.append("theme/SafeArea.qml collides with Qt 6.9+ QtQuick.SafeArea — must be theme/DisplaySafeArea.qml")
    if not (QUICKSHELL_DIR / "theme" / "DisplaySafeArea.qml").is_file():
        errors.append("theme/DisplaySafeArea.qml singleton missing")
    if not (QUICKSHELL_DIR / "overlays" / "SafeAreaCalibrationOverlay.qml").is_file():
        errors.append("overlays/SafeAreaCalibrationOverlay.qml missing")
    if not (QUICKSHELL_DIR / "overlays" / "MorphGlassOverlay.qml").is_file():
        errors.append("overlays/MorphGlassOverlay.qml missing")

    topbar_qml = (QUICKSHELL_DIR / "panels" / "TopBar.qml").read_text(encoding="utf-8")
    if "showWorkspaces" not in topbar_qml or "show_workspaces" not in topbar_qml or "!Theme.isBottomTaskbar" not in topbar_qml:
        errors.append("panels/TopBar.qml must gate workspace numbers on show_workspaces and hide by default in bottom-taskbar (windows-11) layout")
    barpanel_qml = (QUICKSHELL_DIR / "panels" / "BarPanel.qml").read_text(encoding="utf-8")
    if "show_workspaces" not in barpanel_qml:
        errors.append("panels/BarPanel.qml must expose a show_workspaces toggle")
    dock_qml = (QUICKSHELL_DIR / "panels" / "Dock.qml").read_text(encoding="utf-8")
    if "Workspace " in dock_qml or "topbar.workspaces" in dock_qml:
        errors.append("panels/Dock.qml must never render workspace number strips")

    trust_md = REPO_ROOT / "TRUST.md"
    if not trust_md.is_file():
        errors.append("TRUST.md missing at repository root")
    else:
        trust_text = trust_md.read_text(encoding="utf-8")
        for phrase in ("Zero Backdoors", "not Cyber Essentials certified", "2.5-second"):
            if phrase not in trust_text:
                errors.append(f"TRUST.md missing canonical commitment: {phrase!r}")

    return errors


def validate_specs() -> tuple[list[str], dict[str, str]]:
    errors: list[str] = []
    manifest = json.loads((CORE_ROOT / "themes" / "manifest.json").read_text(encoding="utf-8"))
    admiralty = manifest["themes"]["osmund-admiralty"]["colors"]

    mcp = json.loads((CORE_ROOT / "mcp-spec" / "osmund-mcp-contract.json").read_text(encoding="utf-8"))
    if mcp.get("safety_policy", {}).get("takeover_grace_ms") != 2500:
        errors.append("osmund-mcp-contract.json takeover_grace_ms must be 2500")
    if mcp.get("safety_policy", {}).get("mouse_yank_override") is not True:
        errors.append("osmund-mcp-contract.json mouse_yank_override must be true")
    if mcp.get("safety_policy", {}).get("pause_on_lock_screen") is not True:
        errors.append("osmund-mcp-contract.json pause_on_lock_screen must be true")
    if mcp.get("safety_policy", {}).get("loopback_only_cdp") != "127.0.0.1":
        errors.append("osmund-mcp-contract.json loopback_only_cdp must be 127.0.0.1")
    if mcp.get("safety_policy", {}).get("zero_vision_semantic_ui") is not True:
        errors.append("osmund-mcp-contract.json zero_vision_semantic_ui must be true")
    ui_srv = mcp.get("servers", {}).get("osmund-ui", {})
    expected_ui_tools = (
        "ui_observe", "ui_find", "ui_click", "ui_right_click", "ui_hover",
        "ui_type", "ui_key", "ui_scroll", "ui_focus", "ui_set_prop",
        "ui_ipc_call", "ui_set_layout", "ui_stop",
    )
    for tool in expected_ui_tools:
        if tool not in ui_srv.get("tools", []):
            errors.append(f"osmund-mcp-contract.json servers.osmund-ui missing tool '{tool}'")

    ce = json.loads((CORE_ROOT / "security" / "ce-plus" / "controls-v3.3.1.json").read_text(encoding="utf-8"))
    if ce.get("standard") != "Cyber Essentials Plus v3.3.1":
        errors.append("controls-v3.3.1.json standard mismatch")
    ce_controls = ce.get("controls", [])
    expected_ce_ids = ("ce-firewall", "ce-encryption", "ce-updates", "ce-telemetry", "ce-isolation", "ce-pqc")
    actual_ce_ids = tuple(c.get("id") for c in ce_controls)
    if actual_ce_ids != expected_ce_ids:
        errors.append(f"controls-v3.3.1.json controls mismatch: expected {expected_ce_ids}, got {actual_ce_ids}")
    for ctrl in ce_controls:
        for plat in ("linux", "windows", "mobile", "headless"):
            if not isinstance(ctrl.get(plat), str) or not ctrl[plat].strip():
                errors.append(f"controls-v3.3.1.json control '{ctrl.get('id')}' missing '{plat}' mapping")

    cli = json.loads((CORE_ROOT / "cli-spec" / "commands.json").read_text(encoding="utf-8"))
    if cli.get("cli") != "osmund":
        errors.append("commands.json cli must be 'osmund'")
    for cmd in ("status", "doctor", "audit", "theme", "layout", "mcp", "computer", "ai", "snapshot"):
        if cmd not in cli.get("commands", {}):
            errors.append(f"commands.json missing command '{cmd}'")

    layouts_dir = CORE_ROOT / "layouts"
    expected_layouts = ("osmund", "windows-11", "omarchy", "ubuntu", "macos")
    valid_bar = {"top", "bottom", "hidden"}
    valid_taskbar = {"none", "centered", "left"}
    valid_dock = {"bottom-pill", "left-rail", "hidden"}
    valid_launcher = {"spotlight", "start-menu-center", "start-menu-left"}
    valid_win = {"freedom", "tiling", "dwindle", "master"}
    valid_tb = {"none", "right-icons", "left-dots"}
    for lid in expected_layouts:
        lp = layouts_dir / f"{lid}.json"
        if not lp.is_file():
            errors.append(f"core/layouts/{lid}.json missing")
            continue
        spec = json.loads(lp.read_text(encoding="utf-8"))
        if spec.get("id") != lid:
            errors.append(f"core/layouts/{lid}.json id mismatch: {spec.get('id')!r}")
        if spec.get("bar") not in valid_bar:
            errors.append(f"core/layouts/{lid}.json invalid bar: {spec.get('bar')!r}")
        if spec.get("taskbar") not in valid_taskbar:
            errors.append(f"core/layouts/{lid}.json invalid taskbar: {spec.get('taskbar')!r}")
        if spec.get("dock") not in valid_dock:
            errors.append(f"core/layouts/{lid}.json invalid dock: {spec.get('dock')!r}")
        if spec.get("launcher") not in valid_launcher:
            errors.append(f"core/layouts/{lid}.json invalid launcher: {spec.get('launcher')!r}")
        if spec.get("window_layout") not in valid_win:
            errors.append(f"core/layouts/{lid}.json invalid window_layout: {spec.get('window_layout')!r}")
        if spec.get("titlebar_buttons") not in valid_tb:
            errors.append(f"core/layouts/{lid}.json invalid titlebar_buttons: {spec.get('titlebar_buttons')!r}")
        expected_flea = {
            "osmund": "osmund",
            "windows-11": "explorer",
            "macos": "finder",
            "omarchy": "commander",
            "ubuntu": "files",
        }[lid]
        if spec.get("flea_layout") != expected_flea:
            errors.append(
                f"core/layouts/{lid}.json flea_layout mismatch: expected {expected_flea!r}, got {spec.get('flea_layout')!r}"
            )
        expected_pkg = {
            "osmund": None,
            "windows-11": "osmund-layout-windows",
            "macos": "osmund-layout-macos",
            "omarchy": "osmund-layout-omarchy",
            "ubuntu": "osmund-layout-ubuntu",
        }[lid]
        if spec.get("package_id") != expected_pkg:
            errors.append(f"core/layouts/{lid}.json package_id mismatch: expected {expected_pkg!r}, got {spec.get('package_id')!r}")

    pkg_qmls = (
        CORE_ROOT / "layouts" / "packages" / "osmund-layout-windows" / "Windows11Taskbar.qml",
        CORE_ROOT / "layouts" / "packages" / "osmund-layout-windows" / "Windows11StartMenu.qml",
        CORE_ROOT / "layouts" / "packages" / "osmund-layout-macos" / "MacOsMenuBar.qml",
        CORE_ROOT / "layouts" / "packages" / "osmund-layout-macos" / "MacOsLiquidDock.qml",
    )
    for pq in pkg_qmls:
        if not pq.is_file():
            errors.append(f"missing modular layout package QML: {pq.relative_to(REPO_ROOT)}")
        else:
            ptxt = pq.read_text(encoding="utf-8")
            errors.extend(check_balanced_qml(pq, ptxt))
            if "nsetsFor(" not in ptxt:
                errors.append(f"{pq.relative_to(REPO_ROOT)} must respect DisplaySafeArea.insetsFor")

    return errors, admiralty


def validate_rust_safety_and_zero_dyn() -> list[str]:
    errors: list[str] = []
    unsafe_re = re.compile(r"(^|[^A-Za-z0-9_])unsafe\s*(\{|fn\b|impl\b|trait\b)")
    dyn_re = re.compile(r"(^|[^A-Za-z0-9_])dyn\s+[A-Za-z_]")

    for root in (CORE_ROOT / "crates", REPO_ROOT / "runtimes" / "abi-core"):
        for rs in sorted(root.rglob("*.rs")):
            text = rs.read_text(encoding="utf-8")
            for idx, line in enumerate(text.splitlines(), 1):
                stripped = line.strip()
                if stripped.startswith("//"):
                    continue
                if unsafe_re.search(line):
                    errors.append(f"{rs.relative_to(REPO_ROOT)}:{idx}: forbidden unsafe code")

    for hot_root in (
        CORE_ROOT / "crates" / "osmund-core" / "src",
        CORE_ROOT / "crates" / "osmund-mcp" / "src",
        REPO_ROOT / "runtimes" / "abi-core" / "src",
    ):
        for rs in sorted(hot_root.rglob("*.rs")):
            text = rs.read_text(encoding="utf-8")
            for idx, line in enumerate(text.splitlines(), 1):
                stripped = line.strip()
                if stripped.startswith("//"):
                    continue
                if dyn_re.search(line):
                    errors.append(f"{rs.relative_to(REPO_ROOT)}:{idx}: forbidden 'dyn' on hot path")

    return errors


def main() -> int:
    errors, admiralty = validate_specs()
    errors.extend(validate_quickshell(admiralty))
    errors.extend(validate_rust_safety_and_zero_dyn())

    if errors:
        for err in errors:
            print(f"FAIL: {err}", file=sys.stderr)
        return 1

    print(
        f"OK: {len(list(QUICKSHELL_DIR.rglob('*.qml')))} QML files, 4 JSON specs, Admiralty theme parity, "
        "zero-unsafe crates, and zero-dyn hot paths validated."
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
