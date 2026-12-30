#!/usr/bin/env bash
# Builds the 6 GPG-signable OSmund Debian packages (Architecture: all) plus 6 clean
# transitional obuntu-* packages (Section: oldlibs) so existing Obuntu installs
# seamlessly auto-upgrade to OSmund & https://osmund.uk with zero breakage:
#
# Primary packages:
#   - osmund-core        : base CLI, hardware tuning, memory/ZRAM, recovery, sync, APT domain migration
#   - osmund-desktop     : Hyprland + shared core/ui/quickshell + core/themes/manifest.json + community themes, cursors, Plymouth splash, greetd
#   - osmund-security    : zero-telemetry privacy controls, Trivy/USN/KEV scanner, security hardening
#   - osmund-ai          : local AI hub, 4-tier GGUF splitter, MCP server, Wayland computer control
#   - osmund-phone       : OPTIONAL opt-in phone companion & polkit approval agent (NOT installed by default)
#   - osmund-workstation : meta-package pulling in core, desktop, security & AI (Suggests: osmund-phone only)
#
# Transitional packages (Section: oldlibs, Depends: osmund-* (= <version>)):
#   - obuntu-core, obuntu-desktop, obuntu-security, obuntu-ai, obuntu-phone, obuntu-workstation
#
# Consumes shared core/ui/quickshell/ and core/themes/manifest.json directly without duplicating them.
# Preserves 100% genuine Ubuntu 26.04 LTS /etc/os-release and never overwrites official Ubuntu base files.
set -euo pipefail

LINUX_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
REPO_ROOT="$(cd "${LINUX_DIR}/../.." && pwd)"
CORE_DIR="${REPO_ROOT}/core"
OVERLAY_DIR="${LINUX_DIR}/overlay"
OUT_DIR="${1:-${LINUX_DIR}/build/debs}"

# Monotonically increasing version tied to git commit count (or CI run number on shallow clones),
# offset above the legacy obuntu repo (r1393) and v1.0.0 release (r1500) so `apt upgrade`
# always detects and installs newer OSmund monorepo releases automatically.
REV_BASE=1500
RAW_REV_COUNT="$(git -C "${REPO_ROOT}" rev-list --count HEAD 2>/dev/null || echo 1)"
if [[ "${RAW_REV_COUNT}" -le 1 && -n "${GITHUB_RUN_NUMBER:-}" ]]; then
  RAW_REV_COUNT="${GITHUB_RUN_NUMBER}"
fi
REV_COUNT=$((REV_BASE + RAW_REV_COUNT))
PKG_VERSION="${OSMUND_PKG_VERSION:-${OBUNTU_PKG_VERSION:-26.04.1+r${REV_COUNT}~26.04}}"

# Package tracked overlay files in git checkouts (unless OSMUND_ALLOW_UNTRACKED=1 locally),
# refusing dirty trees in CI so builds are strictly reproducible.
TRACKED_LIST=""
if [[ "${OSMUND_ALLOW_UNTRACKED:-0}" != "1" ]] && git -C "${REPO_ROOT}" rev-parse --is-inside-work-tree >/dev/null 2>&1; then
  TRACKED_LIST="$(mktemp)"
  trap 'rm -f "${TRACKED_LIST}"' EXIT
  git -C "${REPO_ROOT}" ls-files -z -- os/linux/overlay > "${TRACKED_LIST}"
  if [[ ! -s "${TRACKED_LIST}" ]]; then
    # Fresh pre-commit migration tree before initial `git add`: package all files on disk locally.
    rm -f "${TRACKED_LIST}"
    TRACKED_LIST=""
  else
    dirty="$(git -C "${REPO_ROOT}" status --porcelain --untracked-files=all -- os/linux/overlay core/ui/quickshell core/themes)"
    if [[ -n "${dirty}" ]]; then
      if [[ -n "${CI:-}" || -n "${GITHUB_ACTIONS:-}" ]]; then
        echo "ERROR: the working tree has uncommitted overlay/core changes; CI builds only from a clean checkout:" >&2
        printf '%s\n' "${dirty}" | head -20 >&2
        exit 1
      fi
      echo "WARNING: uncommitted overlay/core changes. Untracked overlay files are left out unless OSMUND_ALLOW_UNTRACKED=1:" >&2
      printf '%s\n' "${dirty}" | head -20 | sed 's/^/  /' >&2
    fi
  fi
fi

# /etc/obuntu/release carries the release version from .release-please-manifest.json when present
RELEASE_VERSION="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["."])' "${REPO_ROOT}/.release-please-manifest.json" 2>/dev/null || true)"

mkdir -p "${OUT_DIR}"
# Remove only stale copies of the 12 packages built by this script so separately built
# companion packages (osmund-doctor/obuntu-doctor, waypilot-core, quickshell, etc.) stay intact.
for suffix in core desktop security ai phone workstation; do
  rm -f "${OUT_DIR}/osmund-${suffix}_"*.deb "${OUT_DIR}/obuntu-${suffix}_"*.deb
done

python3 - "${OVERLAY_DIR}" "${CORE_DIR}" "${OUT_DIR}" "${PKG_VERSION}" "${TRACKED_LIST}" "${RELEASE_VERSION}" <<'PY'
import concurrent.futures
import json
import os
import re
import shutil
import stat
import subprocess
import sys
import tempfile
from pathlib import Path

# Never let the builder's umask (e.g. 002) leak group-write into the debs.
os.umask(0o022)

overlay_dir = Path(sys.argv[1]).resolve()
core_dir = Path(sys.argv[2]).resolve()
out_dir = Path(sys.argv[3]).resolve()
version = sys.argv[4]
tracked = None
if len(sys.argv) > 5 and sys.argv[5]:
    raw = Path(sys.argv[5]).read_bytes().split(b"\0")
    tracked = {r.decode().removeprefix("os/linux/overlay/") for r in raw if r}
release_version = sys.argv[6] if len(sys.argv) > 6 else ""
skipped_untracked = 0

quickshell_src = core_dir / "ui" / "quickshell"
themes_manifest_path = core_dir / "themes" / "manifest.json"
themes_linux_dir = core_dir / "themes" / "linux"

assert quickshell_src.is_dir(), f"Missing shared Quickshell UI directory: {quickshell_src}"
assert themes_manifest_path.is_file(), f"Missing shared themes manifest: {themes_manifest_path}"

manifest = json.loads(themes_manifest_path.read_text(encoding="utf-8"))
canonical_themes = manifest.get("themes", {})
assert canonical_themes, "core/themes/manifest.json defines no themes"

# Enforce zero duplication between os/linux/overlay and shared core/ assets
dup_qs = overlay_dir / "usr/share/obuntu/quickshell"
if dup_qs.exists():
    raise SystemExit(
        f"ERROR: duplicate Quickshell directory found at {dup_qs}; "
        f"os/linux must consume shared {quickshell_src} directly."
    )
dup_layouts = overlay_dir / "usr/share/obuntu/layouts"
if dup_layouts.exists():
    raise SystemExit(
        f"ERROR: duplicate layouts directory found at {dup_layouts}; "
        f"os/linux must consume shared {core_dir / 'layouts'} directly."
    )
for tid in canonical_themes:
    dup_theme = overlay_dir / "usr/share/obuntu/themes" / tid
    if dup_theme.exists():
        raise SystemExit(
            f"ERROR: duplicate canonical theme found at {dup_theme}; "
            f"os/linux must consume {themes_manifest_path} directly."
        )

# Files owned by official Ubuntu base packages (handled safely in osmund-security.postinst instead)
POSTINST_MANAGED = {
    "etc/default/motd-news",
    "etc/default/apport",
}

# Unit test modules invoked by runtime `self-test` subcommands stay packaged;
# all other dev-only `*_tests.py` suites stay in the repo and out of production `.deb`s.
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


def classify(rel: str) -> str | None:
    if rel in POSTINST_MANAGED:
        return None

    # --- osmund-phone (standalone OPTIONAL opt-in package; never pulled in by default) ---
    phone_exact = {
        "usr/local/bin/obuntu-phone",
        "usr/local/bin/obuntu-polkit-agent",
        "etc/systemd/user/obuntu-phone.service",
        "etc/systemd/user/obuntu-polkit-agent.service",
    }
    phone_prefixes = (
        "usr/local/lib/obuntu/companion/",
        "usr/share/obuntu/phone/",
    )
    if rel in phone_exact or rel.startswith(phone_prefixes):
        return "osmund-phone"

    # --- osmund-core explicit overrides (PQC crypto & Kernel 7.0 hardening shipped in core) ---
    core_exact = {
        "etc/ssl/obuntu-pqc.cnf",
        "etc/ssh/ssh_config.d/99-obuntu-pqc.conf",
        "etc/ssh/sshd_config.d/99-obuntu-pqc.conf",
        "etc/modprobe.d/99-obuntu-hardening.conf",
        "etc/default/grub.d/99-obuntu-hardening.cfg",
        "usr/local/bin/obuntu-crypto",
        "usr/local/lib/obuntu/security/pqc_crypto.py",
        "usr/local/lib/obuntu/security/pqc_crypto_tests.py",
        "usr/local/lib/obuntu/security/pqc_vpn_luks_tests.py",
    }
    if rel in core_exact:
        return "osmund-core"

    # --- osmund-ai ---
    ai_exact = {
        "etc/obuntu/ai-policy.toml",
        "etc/obuntu/dictation.toml",
        "usr/local/bin/obuntu-ai",
        "usr/local/bin/obuntu-ai-setup",
        "usr/local/bin/obuntu-ai-signin",
        "usr/local/bin/obuntu-ai-workspace",
        "usr/local/bin/obuntu-ai-usage",
        "usr/local/bin/obuntu-model-fetch",
        "usr/local/bin/obuntu-gh-deb",
        "usr/local/bin/obuntu-ai-sandbox",
        "usr/local/bin/obuntu-computer",
        "usr/local/bin/obuntu-computer-esc",
        "usr/local/bin/obuntu-state",
        "usr/local/bin/obuntu-do",
        "usr/local/bin/obuntu-dictate",
        "usr/local/bin/obuntu-llm",
        "usr/local/bin/obuntu-mcp",
        "usr/local/bin/osmund-mcp-router",
        "usr/local/bin/obuntu-skills",
        "usr/local/bin/obuntu-ai-accounts",
        "usr/local/bin/obuntu-voice-models",
        "usr/local/bin/obuntu-voice",
        "usr/local/bin/obuntu-voice-profiles",
        "etc/systemd/user/obuntu-voice-listen.service",
        "etc/systemd/user/obuntu-dictate.service",
        "etc/systemd/user/obuntu-pilot-actor.service",
        "etc/systemd/user/obuntu-doctor.service",
    }
    ai_prefixes = (
        "etc/obuntu/llm-profiles/",
        "usr/local/lib/obuntu/ai/",
        "usr/local/lib/obuntu/computer/",
        "usr/local/lib/obuntu/voice/",
        "usr/share/obuntu/llm-native/",
        "usr/share/obuntu/skills/",
        "usr/share/obuntu/ai/",
    )
    if rel in ai_exact or rel.startswith(ai_prefixes):
        return "osmund-ai"

    # --- osmund-security ---
    sec_exact = {
        "usr/share/pam-configs/obuntu-u2f",
        "etc/apparmor.d/obuntu.mpv",
        "etc/apparmor.d/obuntu.ffmpeg",
        "etc/apparmor.d/obuntu.tesseract",
        "etc/apparmor.d/obuntu.tumblerd",
        "etc/apparmor.d/obuntu.imv",
        "etc/apparmor.d/obuntu.polkit-agent",
        "etc/apparmor.d/abstractions/obuntu-decoder-secrets",
        "etc/apt/preferences.d/60-obuntu-security-backports",
        "etc/apt/sources.list.d/obuntu-security-backports.sources",
        "usr/local/lib/obuntu/sh/obuntu-confine",
        "usr/local/bin/obuntu-enterprise",
        "usr/local/bin/obuntu-enterprise-center",
        "usr/local/bin/obuntu-policy",
        "usr/local/bin/obuntu-laps",
        "usr/local/bin/obuntu-directory",
        "usr/share/polkit-1/actions/org.obuntu.directory.policy",
        "etc/systemd/system/obuntu-directory-sweep.service",
        "etc/systemd/system/obuntu-directory-sweep.timer",
        "etc/systemd/system/obuntu-directory-maintenance.service",
        "etc/systemd/system/obuntu-directory-maintenance.timer",
        "usr/local/bin/obuntu-tunnel",
        "etc/systemd/system/obuntu-policy.service",
        "etc/systemd/system/obuntu-policy.timer",
        "etc/systemd/system/obuntu-laps.service",
        "etc/systemd/system/obuntu-laps.timer",
        "etc/systemd/system/obuntu-cloud.service",
        "etc/systemd/system/obuntu-cloud.timer",
        "etc/apt/apt.conf.d/51obuntu-instant-upgrades",
        "etc/apt/apt.conf.d/52obuntu-auto-upgrades",
        "etc/apt/apt.conf.d/85obuntu-trivy-watch",
        "etc/apt/apt.conf.d/86obuntu-fail2ban-sshd",
        "etc/systemd/system/fail2ban.service.d/10-obuntu-sshd-jail.conf",
        "usr/local/lib/obuntu/sh/fail2ban-sshd-jail.sh",
        "etc/systemd/system/logrotate.service.d/obuntu-fail2ban.conf",
        "usr/local/lib/obuntu/sh/fail2ban-log-idle.sh",
        "etc/apt/preferences.d/99-obuntu-no-telemetry",
        "etc/audit/rules.d/99-obuntu-ceplus.rules",
        "etc/environment.d/99-obuntu-privacy.conf",
        "etc/firefox/policies/policies.json",
        "etc/NetworkManager/conf.d/99-obuntu-privacy.conf",
        "etc/obuntu/policies/usb-policy.conf",
        "etc/obuntu/privacy.conf",
        "etc/profile.d/99-obuntu-privacy.sh",
        "etc/sysctl.d/99-obuntu-ceplus.conf",
        "etc/systemd/system/obuntu-diagnostics.service",
        "etc/systemd/system/obuntu-diagnostics.timer",
        "etc/systemd/system/obuntu-instant-update.service",
        "etc/systemd/system/obuntu-instant-update.timer",
        "usr/local/lib/obuntu/sh/run-unattended-upgrade.sh",
        "etc/systemd/system/obuntu-trivy-always.service",
        "etc/systemd/system/obuntu-trivy-always.timer",
        "etc/systemd/system/obuntu-trivy-boot.service",
        "etc/systemd/system/obuntu-trivy-daily.service",
        "etc/systemd/system/obuntu-trivy-daily.timer",
        "etc/systemd/system/obuntu-trivy-watch.service",
        "etc/systemd/system/obuntu-trivy-watch.timer",
        "usr/local/bin/obuntu-clipboard",
        "usr/local/bin/obuntu-clipboard-daemon",
        "usr/local/bin/obuntu-diag",
        "usr/local/bin/obuntu-malware",
        "usr/local/bin/obuntu-malware-scan",
        "etc/needrestart/conf.d/60-obuntu.conf",
        "usr/share/polkit-1/actions/org.obuntu.malware.policy",
        "usr/share/polkit-1/actions/org.obuntu.security.policy",
        "etc/systemd/system/clamav-daemon.service.d/obuntu.conf",
        "etc/systemd/system/obuntu-malware-onaccess.service",
        "etc/systemd/system/obuntu-malware-rootkit.service",
        "etc/systemd/system/obuntu-malware-rootkit.timer",
        "etc/systemd/system/obuntu-hwctl-removal.service",
        "etc/systemd/system/obuntu-malware-scan.service",
        "etc/systemd/system/obuntu-malware-scan.timer",
        "etc/systemd/system/obuntu-malware-update.service",
        "etc/systemd/system/obuntu-malware-update.timer",
        "usr/local/bin/obuntu-privacy",
        "usr/local/bin/obuntu-qualys-check",
        "usr/local/bin/obuntu-security",
        "usr/local/bin/obuntu-trivy",
    }
    sec_prefixes = (
        "usr/local/lib/obuntu/enterprise/",
        "usr/local/lib/obuntu/directory/",
        "usr/local/lib/obuntu/security/",
        "usr/share/obuntu/enterprise/",
        "etc/brave/policies/",
        "etc/chromium/policies/",
        "etc/opt/chrome/policies/",
        "etc/opt/edge/policies/",
        "etc/vivaldi/policies/",
    )
    if rel in sec_exact or rel.startswith(sec_prefixes):
        return "osmund-security"

    # --- osmund-desktop ---
    desk_exact = {
        "usr/local/bin/obuntu-network",
        "etc/default/grub.d/50-obuntu-splash.cfg",
        "etc/fonts/conf.d/65-obuntu-fonts.conf",
        "etc/fonts/conf.d/65-obuntu-nerdfonts.conf",
        "etc/systemd/system/greetd.service.d/10-obuntu-vt1.conf",
        "etc/systemd/system/NetworkManager-wait-online.service.d/10-osmund-fast-boot.conf",
        "etc/systemd/user/obuntu-appimage-watch.path",
        "etc/systemd/user/obuntu-appimage-watch.service",
        "etc/systemd/user/xdg-desktop-portal-gtk.service.d/obuntu.conf",
        "usr/local/bin/osmund-layout",
        "usr/local/bin/obuntu-appimage",
        "usr/local/bin/obuntu-awake",
        "usr/local/bin/obuntu-capture",
        "usr/local/bin/obuntu-connect",
        "usr/local/bin/obuntu-cursor",
        "usr/local/bin/obuntu-first-boot",
        "usr/local/bin/obuntu-greeter",
        "usr/local/bin/obuntu-capslock",
        "usr/local/bin/obuntu-hotkeys",
        "usr/local/bin/obuntu-launch",
        "usr/local/bin/obuntu-menu",
        "usr/local/bin/obuntu-osd",
        "usr/local/bin/obuntu-quick-actions",
        "usr/local/bin/obuntu-reminder",
        "usr/local/bin/obuntu-session",
        "usr/local/bin/obuntu-setup",
        "usr/local/bin/obuntu-setup-gui",
        "usr/share/applications/obuntu-setup-gui.desktop",
        "usr/local/lib/obuntu/sh/pro-attach",
        "usr/local/lib/obuntu/sh/update-user-tools.sh",
        "usr/local/bin/obuntu-share",
        "usr/local/bin/obuntu-shell-launcher",
        "usr/local/bin/obuntu-theme-set",
        "usr/local/bin/obuntu-input",
        "usr/local/bin/obuntu-default-apps",
        "usr/local/bin/obuntu-tui",
        "usr/local/bin/obuntu-ssh-github",
        "usr/local/bin/obuntu-bar",
        "usr/local/bin/obuntu-notify-ctl",
        "usr/local/bin/obuntu-screensaver",
        "usr/local/bin/obuntu-lockwatch",
        "usr/local/bin/obuntu-idle-lock",
        "usr/local/bin/obuntu-wallpaper",
        "usr/local/bin/obuntu-font",
        "usr/local/bin/obuntu-icons",
        "usr/local/bin/obuntu-input-method",
        "usr/local/bin/obuntu-formats",
        "usr/local/bin/obuntu-restart",
        "usr/local/bin/obuntu-remove-apps",
        "usr/local/bin/obuntu-migrate",
        "usr/local/bin/obuntu-toggle",
        "usr/local/bin/obuntu-transcode",
        "usr/local/bin/obuntu-webapp",
        "usr/local/bin/obuntu-android",
        "usr/share/applications/obuntu-apk-install.desktop",
        "usr/local/bin/obuntu-winapp",
        "usr/share/applications/obuntu-winapp-install.desktop",
        "usr/share/applications/obuntu-winapp-open.desktop",
        "etc/systemd/system/obuntu-winvm.service",
        "etc/systemd/system/obuntu-winvm-idle.service",
        "etc/polkit-1/rules.d/50-obuntu-winvm.rules",
        "usr/share/polkit-1/actions/org.obuntu.winapp.policy",
        "usr/local/lib/obuntu/sh/apply-branding.sh",
        "usr/local/lib/obuntu/sh/init-user.sh",
        "usr/local/lib/obuntu/sh/session-env.sh",
        "usr/local/lib/obuntu/sh/setup-greeter.sh",
        "usr/lib/tmpfiles.d/obuntu-greeter.conf",
        "usr/local/lib/obuntu/sh/network-handover.sh",
        "usr/share/applications/obuntu-appimage-handler.desktop",
        "usr/share/applications/obuntu-deb-install.desktop",
        "usr/share/applications/dev.obuntu.ai.desktop",
        "usr/share/applications/zen.desktop",
        "usr/local/bin/obuntu-zen",
        "usr/local/bin/obuntu-display",
        "usr/local/bin/osmund-display-safe-area",
        "usr/local/bin/obuntu-form",
        "usr/local/bin/obuntu-task",
        "usr/local/bin/obuntu-dock",
        "usr/local/bin/obuntu-spacedock",
        "usr/local/bin/obuntu-window",
        "etc/systemd/user/obuntu-window-gestures.service",
        "usr/local/bin/obuntu-expose",
        "etc/systemd/user/obuntu-tailscale-places.service",
        "etc/systemd/user/obuntu-tailscale-places.timer",
        "usr/local/bin/obuntu-deb-install",
        "usr/local/bin/xdg-terminal-exec",
        "usr/local/bin/obuntu-flea-setup",
        "usr/share/mime/packages/obuntu-appimage.xml",
        "usr/share/wayland-sessions/obuntu.desktop",
    }
    desk_prefixes = (
        "usr/local/lib/obuntu/desktop/",
        "usr/local/lib/obuntu/installer/",
        "usr/local/lib/obuntu/spacedock/",
        "usr/local/lib/obuntu/android/",
        "usr/share/obuntu/android/",
        "usr/local/lib/obuntu/winapp/",
        "usr/share/obuntu/winapp/",
        "usr/share/obuntu/migrations/",
        "usr/local/share/fonts/",
        "usr/share/icons/",
        "usr/share/plymouth/",
        "usr/share/obuntu/branding/",
        "usr/share/obuntu/foot/",
        "usr/share/obuntu/fuzzel/",
        "usr/share/obuntu/greetd/",
        "usr/share/obuntu/greeter/",
        "usr/share/obuntu/hypr/",
        "usr/share/obuntu/mako/",
        "usr/share/obuntu/menu/",
        "usr/share/obuntu/quickshell/",
        "usr/share/obuntu/themes/",
        "usr/share/obuntu/flea/",
        "usr/share/obuntu/thunar/",
        "usr/share/obuntu/waybar/",
    )
    if rel in desk_exact or rel.startswith(desk_prefixes):
        return "osmund-desktop"

    # --- osmund-core (default catch-all for remaining base CLI, hardware, memory, shell configs) ---
    return "osmund-core"


def enable_units_sh(*units: str) -> str:
    return f"""  for unit in {' '.join(units)}; do
    [ -f "/etc/systemd/system/$unit" ] || continue
    if command -v deb-systemd-helper >/dev/null 2>&1; then
      deb-systemd-helper unmask "$unit" >/dev/null || true
      if deb-systemd-helper --quiet was-enabled "$unit"; then
        deb-systemd-helper enable "$unit" >/dev/null || true
      else
        deb-systemd-helper update-state "$unit" >/dev/null || true
      fi
    elif command -v systemctl >/dev/null 2>&1; then
      systemctl enable "$unit" >/dev/null 2>&1 || true
    fi
  done
  if command -v systemctl >/dev/null 2>&1 && [ -d /run/systemd/system ]; then
    systemctl daemon-reload 2>/dev/null || true
    for unit in {' '.join(u for u in units if u.endswith('.timer'))}; do
      systemctl is-enabled --quiet "$unit" 2>/dev/null && systemctl start "$unit" 2>/dev/null || true
    done
  fi
"""


PACKAGES = {
    "osmund-core": {
        "legacy": "obuntu-core",
        "depends": "bash, python3, jq, curl, cpio, nftables, osmund-doctor | obuntu-doctor",
        "provides": f"obuntu-core (= {version})",
        "breaks": f"obuntu-core (<< {version})",
        "replaces": f"obuntu-core (<< {version})",
        "description": "OSmund core CLI, adaptive hardware tuning, ZRAM/OOMD memory & recovery tools\n"
                       " Genuine Ubuntu 26.04 LTS userland utilities maintained via OSmund signed APT (https://osmund.uk).",
        "postinst": """#!/bin/sh
set -e
if [ "$1" = "configure" ]; then
  # Clean up old multi-user.target symlink that caused an ordering cycle with power-profiles-daemon
  rm -f /etc/systemd/system/multi-user.target.wants/obuntu-cooling.service
  # Automatically migrate existing obuntu.dev APT sources -> osmund.uk once reachable
  if [ -x /usr/local/lib/obuntu/sh/migrate-apt-domain.sh ]; then
    /usr/local/lib/obuntu/sh/migrate-apt-domain.sh || true
  fi
""" + enable_units_sh("obuntu-hardware-tune.service", "obuntu-monitor.timer", "obuntu-cooling.service", "obuntu-fail2ban-ssh.path", "osmund-cleanup.timer") + """  if command -v systemctl >/dev/null 2>&1 && [ -d /run/systemd/system ]; then
    if systemctl is-active --quiet power-profiles-daemon.service && [ "$(tr '\\0' ' ' < "/proc/$(systemctl show -p MainPID --value power-profiles-daemon.service)/cmdline" 2>/dev/null)" = "/usr/libexec/power-profiles-daemon " ]; then
      systemctl daemon-reload 2>/dev/null || true
      systemctl restart power-profiles-daemon.service 2>/dev/null || true
    fi
    systemctl is-enabled --quiet obuntu-cooling.service 2>/dev/null && systemctl restart obuntu-cooling.service 2>/dev/null || true
    command -v sysctl >/dev/null 2>&1 && sysctl --system >/dev/null 2>&1 || true
    command -v systemd-tmpfiles >/dev/null 2>&1 && systemd-tmpfiles --create /etc/tmpfiles.d/obuntu-zswap.conf /etc/tmpfiles.d/osmund.conf >/dev/null 2>&1 || true
    command -v udevadm >/dev/null 2>&1 && udevadm control --reload-rules >/dev/null 2>&1 || true
  fi
fi
exit 0
""",
    },
    "osmund-desktop": {
        "legacy": "obuntu-desktop",
        "depends": (
            f"osmund-core (= {version}), osmund-shell | quickshell, qt6-wayland, qt6-svg-plugins, adwaita-icon-theme-legacy, mako-notifier, zenity, qrencode, wl-clipboard, brightnessctl, libnotify-bin, "
            "alsa-utils, alsa-ucm-conf, locales, less, rfkill, wlsunset, pulseaudio-utils, x11-xserver-utils, xdg-desktop-portal-hyprland, hyprpolkitagent, pkexec, "
            "wtype, grim, slurp, jq, python3-dbus"
        ),
        "recommends": "obuntu-flea, hyprland-plugin-hyprbars, python3-pil, pulseaudio-utils, ghostty, network-manager-openvpn, libsecret-tools, vainfo, aardvark-dns",
        "suggests": "mpv, ddcutil, uidmap, osmund-layout-windows, osmund-layout-macos, osmund-layout-omarchy, osmund-layout-ubuntu",
        "provides": f"obuntu-desktop (= {version})",
        "breaks": f"obuntu-desktop (<< {version})",
        "replaces": f"obuntu-desktop (<< {version})",
        "description": "OSmund Hyprland + shared Quickshell desktop shell, canonical themes, cursors & Plymouth splash\n"
                       " Zero-GNOME, zero-XFCE Wayland desktop layer for genuine Ubuntu 26.04 LTS.",
        "postinst": """#!/bin/sh
set -e
if [ "$1" = "configure" ]; then
  fc-cache -f /usr/local/share/fonts 2>/dev/null || true
  update-mime-database /usr/share/mime 2>/dev/null || true
  update-desktop-database /usr/share/applications 2>/dev/null || true
  if [ -x /usr/local/lib/obuntu/sh/apply-branding.sh ]; then
    /usr/local/lib/obuntu/sh/apply-branding.sh || true
  fi
  if [ -x /usr/local/lib/obuntu/sh/setup-greeter.sh ]; then
    /usr/local/lib/obuntu/sh/setup-greeter.sh --upgrade || true
  fi
  if [ -x /usr/local/bin/obuntu-zen ] && [ -x /opt/zen/zen ]; then
    /usr/local/bin/obuntu-zen policies >/dev/null 2>&1 || true
  fi
  if [ -x /usr/local/sbin/obuntu-backlight-quirk ]; then
    /usr/local/sbin/obuntu-backlight-quirk apply >/dev/null 2>&1 || true
  fi
fi
exit 0
""",
    },
    "osmund-security": {
        "legacy": "obuntu-security",
        "depends": f"osmund-core (= {version}), python3, jq",
        "recommends": "python3-cryptography, mokutil, openssl",
        "suggests": "realmd, sssd, sssd-ad, sssd-ipa, sssd-ldap, sssd-tools, libnss-sss, libpam-sss, adcli, "
                    "samba-common-bin, krb5-user, freeipa-client, usbguard, minisign, smbclient, "
                    "samba-ad-dc, samba-ad-provision, samba-dsdb-modules, ldb-tools, chrony, qrencode, "
                    "clamav, clamav-freshclam, clamav-daemon, clamdscan, rkhunter",
        "provides": f"obuntu-security (= {version})",
        "breaks": f"obuntu-security (<< {version})",
        "replaces": f"obuntu-security (<< {version})",
        "description": "OSmund zero-telemetry privacy controls, Trivy/USN/KEV scanner & security checks\n"
                       " Turns off known Canonical, browser and CLI telemetry and checks security settings.",
        "postinst": """#!/bin/sh
set -e
if [ "$1" = "configure" ]; then
  if [ -f /etc/default/motd-news ]; then
    sed -i 's/^ENABLED=.*/ENABLED=0/' /etc/default/motd-news || true
  fi
  if [ -d /etc/default ] && [ ! -f /etc/default/apport ]; then
    printf 'enabled=0\\n' > /etc/default/apport
  fi
  if command -v sysctl >/dev/null 2>&1; then
    sysctl --system >/dev/null 2>&1 || true
  fi
  if [ -x /usr/local/lib/obuntu/sh/obuntu-confine ]; then
    /usr/local/lib/obuntu/sh/obuntu-confine apply || true
  fi
  if [ -x /usr/local/bin/obuntu-privacy ] && [ -f /etc/apt/preferences.d/99-obuntu-no-telemetry ]; then
    /usr/local/bin/obuntu-privacy disable-telemetry hwctl >/dev/null 2>&1 || true
  fi
  mkdir -p /etc/obuntu/managed
  [ -e /etc/obuntu/managed/hypridle.conf ] || printf '# No managed screen-lock policy.\\n' > /etc/obuntu/managed/hypridle.conf
""" + enable_units_sh("obuntu-instant-update.timer", "obuntu-diagnostics.timer", "obuntu-policy.timer", "obuntu-cloud.timer", "obuntu-hwctl-removal.service") + """fi
exit 0
""",
    },
    "osmund-ai": {
        "legacy": "obuntu-ai",
        "depends": f"osmund-core (= {version}), waypilot-core, python3, python3-cryptography",
        "recommends": "python3-gi, gir1.2-atspi-2.0, acl, python3-onnxruntime, python3-numpy, systemd-coredump",
        "provides": f"obuntu-ai (= {version})",
        "breaks": f"obuntu-ai (<< {version})",
        "replaces": f"obuntu-ai (<< {version})",
        "description": "OSmund local AI hub, 4-tier GGUF splitter, MCP server & Wayland computer control\n"
                       " Includes hardware-tuned LLM profiles, native C/C++ microbench, OpenWhisper & skills.",
        "postinst": """#!/bin/sh
set -e
if [ "$1" = "configure" ]; then
  find /usr/local/lib/obuntu -name '__pycache__' -exec rm -rf {} + 2>/dev/null || true
fi
exit 0
""",
    },
    "osmund-phone": {
        "legacy": "obuntu-phone",
        "depends": f"osmund-core (= {version}), python3, python3-cryptography",
        "recommends": "qrencode, python3-gi, wf-recorder, wtype",
        "provides": f"obuntu-phone (= {version})",
        "breaks": f"obuntu-phone (<< {version}), obuntu-ai (<< {version}), osmund-ai (<< {version})",
        "replaces": f"obuntu-phone (<< {version}), obuntu-ai (<< {version}), osmund-ai (<< {version})",
        "description": "OSmund optional phone companion & remote approval agent (opt-in)\n"
                       " Pair a phone over encrypted LAN/Tailscale for status, quick actions & polkit approvals.\n"
                       " Optional package: not installed by default on Bare or Workstation installs.",
        "postinst": """#!/bin/sh
set -e
if [ "$1" = "configure" ]; then
  find /usr/local/lib/obuntu/companion -name '__pycache__' -exec rm -rf {} + 2>/dev/null || true
fi
exit 0
""",
    },
    "osmund-workstation": {
        "legacy": "obuntu-workstation",
        "depends": (
            f"osmund-core (= {version}), "
            f"osmund-desktop (= {version}), "
            f"osmund-security (= {version}), "
            f"osmund-ai (= {version})"
        ),
        "suggests": "osmund-phone",
        "provides": f"obuntu-workstation (= {version})",
        "breaks": f"obuntu-workstation (<< {version})",
        "replaces": f"obuntu-workstation (<< {version})",
        "description": "OSmund complete workstation metapackage (core, desktop, security, AI)\n"
                       " Installs the full OSmund workstation suite on genuine Ubuntu 26.04 LTS.",
        "postinst": None,
    },
}

buckets: dict[str, list[Path]] = {name: [] for name in PACKAGES}
total_files = 0
skipped_postinst = 0
skipped_dev_tests = 0

for root, dirs, files in os.walk(overlay_dir):
    dirs[:] = [d for d in dirs if d != "__pycache__"]
    for fname in sorted(files):
        if fname.endswith(".pyc"):
            continue
        p = Path(root) / fname
        rel = p.relative_to(overlay_dir).as_posix()
        if tracked is not None and rel not in tracked:
            skipped_untracked += 1
            continue
        if (rel.endswith("_tests.py") and rel not in RUNTIME_SELF_TESTS) or rel in DEV_ONLY_FILES:
            skipped_dev_tests += 1
            continue
        pkg = classify(rel)
        if pkg is None:
            skipped_postinst += 1
            continue
        buckets[pkg].append(p)
        total_files += 1

for root, dirs, _ in os.walk(overlay_dir):
    for dname in list(dirs):
        p = Path(root) / dname
        if p.is_symlink():
            dirs.remove(dname)
            rel = p.relative_to(overlay_dir).as_posix()
            if tracked is not None and rel not in tracked:
                skipped_untracked += 1
                continue
            pkg = classify(rel)
            if pkg is not None:
                buckets[pkg].append(p)
                total_files += 1

assert total_files > 100, f"Unexpectedly few overlay files ({total_files})"

shared_core_files = 0


def normalize_tree(pkg_root: Path) -> None:
    for walk_root, dirnames, filenames in os.walk(pkg_root):
        for d in dirnames:
            dp = os.path.join(walk_root, d)
            if not os.path.islink(dp):
                os.chmod(dp, 0o755)
        for f in filenames:
            fp = os.path.join(walk_root, f)
            if not os.path.islink(fp):
                os.chmod(fp, os.stat(fp).st_mode & ~0o022)
    os.chmod(pkg_root, 0o755)


def dpkg_deb_compress_args() -> list[str]:
    # Ubuntu 26.04 dpkg defaults to zstd -z19 (slow on incompressible 4K wallpapers).
    # zstd -z6 matches Debian/Ubuntu archive compatibility while cutting build & apt unpack time drastically.
    override = os.environ.get("OSMUND_DEB_COMP", "").strip()
    if override:
        return override.split()
    help_txt = subprocess.run(["dpkg-deb", "--help"], capture_output=True, text=True).stdout
    if "zstd" in help_txt:
        return ["-Zzstd", "-z3"]
    return ["-Zxz", "-z1"]


COMP_ARGS = dpkg_deb_compress_args()


def build_deb(pkg_root: Path, out_deb: Path) -> None:
    normalize_tree(pkg_root)
    subprocess.run(
        ["dpkg-deb", "--root-owner-group", *COMP_ARGS, "--build", str(pkg_root), str(out_deb)],
        check=True,
        stdout=subprocess.DEVNULL,
    )


with tempfile.TemporaryDirectory(prefix="osmund-debs-") as td:
    td_path = Path(td)
    build_jobs: list[tuple[str, Path, Path, str]] = []

    # 1. Stage the 6 primary osmund-* packages
    for pkg_name, meta in PACKAGES.items():
        pkg_root = td_path / pkg_name
        debian_dir = pkg_root / "DEBIAN"
        debian_dir.mkdir(parents=True)

        conffiles: list[str] = []
        installed_bytes = 0
        pkg_file_count = 0

        for src in buckets[pkg_name]:
            rel = src.relative_to(overlay_dir)
            dst = pkg_root / rel
            dst.parent.mkdir(parents=True, exist_ok=True)
            if src.is_symlink():
                os.symlink(os.readlink(src), dst)
            else:
                shutil.copy2(src, dst)
                rel_s = rel.as_posix()
                if rel_s == "etc/obuntu/release" and release_version:
                    txt = dst.read_text(encoding="utf-8")
                    txt = re.sub(r'^OBUNTU_VERSION="[^"]*"', f'OBUNTU_VERSION="{release_version}"', txt, count=1, flags=re.M)
                    txt = re.sub(r'^OSMUND_VERSION="[^"]*"', f'OSMUND_VERSION="{release_version}"', txt, count=1, flags=re.M)
                    dst.write_text(txt, encoding="utf-8")
                if (
                    rel_s.startswith(("usr/local/bin/osmund", "usr/local/bin/obuntu"))
                    or rel_s == "etc/grub.d/41_obuntu_snapshots"
                    or rel_s.startswith("usr/lib/systemd/system-sleep/")
                    or (rel_s.startswith("usr/local/lib/obuntu/") and not rel_s.startswith("usr/local/lib/obuntu/computer/")
                        and not rel_s.endswith("/__init__.py") and (rel_s.endswith(".sh") or rel_s.endswith(".py")))
                ):
                    os.chmod(dst, 0o755)
                elif rel_s.startswith("usr/local/lib/obuntu/computer/") and rel_s.endswith(".py"):
                    os.chmod(dst, 0o644)
                else:
                    mode = stat.S_IMODE(src.stat().st_mode)
                    os.chmod(dst, 0o755 if (mode & 0o111) else 0o644)
                installed_bytes += src.stat().st_size
                if rel_s.startswith("etc/"):
                    conffiles.append("/" + rel_s)
                # Expose canonical /usr/local/bin/osmund-* command symlinks for every obuntu-* tool
                if rel_s.startswith("usr/local/bin/obuntu-"):
                    osmund_alias = pkg_root / "usr/local/bin" / ("osmund-" + rel.name.removeprefix("obuntu-"))
                    if not osmund_alias.exists() and not osmund_alias.is_symlink():
                        os.symlink(rel.name, osmund_alias)
                        pkg_file_count += 1
            pkg_file_count += 1

        # Canonical /etc/osmund & /usr/local/lib/osmund paths in osmund-core
        if pkg_name == "osmund-core":
            etc_osmund = pkg_root / "etc/osmund"
            etc_osmund.parent.mkdir(parents=True, exist_ok=True)
            if not etc_osmund.exists() and not etc_osmund.is_symlink():
                os.symlink("obuntu", etc_osmund)
                pkg_file_count += 1
            lib_osmund = pkg_root / "usr/local/lib/osmund"
            lib_osmund.parent.mkdir(parents=True, exist_ok=True)
            if not lib_osmund.exists() and not lib_osmund.is_symlink():
                os.symlink("obuntu", lib_osmund)
                pkg_file_count += 1

        # Inject shared core/ui/quickshell/ and canonical core/themes/manifest.json into osmund-desktop
        if pkg_name == "osmund-desktop":
            for qsrc in sorted(quickshell_src.rglob("*")):
                if not qsrc.is_file() or "__pycache__" in qsrc.parts:
                    continue
                qrel = qsrc.relative_to(quickshell_src)
                qdst = pkg_root / "usr/share/obuntu/quickshell" / qrel
                qdst.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(qsrc, qdst)
                mode = stat.S_IMODE(qsrc.stat().st_mode)
                os.chmod(qdst, 0o755 if (mode & 0o111) else 0o644)
                installed_bytes += qsrc.stat().st_size
                pkg_file_count += 1
                shared_core_files += 1

            for tid, tmeta in sorted(canonical_themes.items()):
                tdir = themes_linux_dir / tid
                assert tdir.is_dir(), f"Missing generated Linux theme dir for {tid}: {tdir}"
                for fname in ("theme.toml", "colors.toml"):
                    tsrc = tdir / fname
                    assert tsrc.is_file(), f"Missing {tsrc}"
                    tdst = pkg_root / "usr/share/obuntu/themes" / tid / fname
                    tdst.parent.mkdir(parents=True, exist_ok=True)
                    shutil.copy2(tsrc, tdst)
                    os.chmod(tdst, 0o644)
                    installed_bytes += tsrc.stat().st_size
                    pkg_file_count += 1
                    shared_core_files += 1
                wall_rel = tmeta.get("wallpaper")
                if wall_rel:
                    wsrc = core_dir / wall_rel
                    assert wsrc.is_file(), f"Missing theme wallpaper {wsrc}"
                    wdst = pkg_root / "usr/share/obuntu/themes" / tid / f"wallpaper{wsrc.suffix.lower()}"
                    shutil.copy2(wsrc, wdst)
                    os.chmod(wdst, 0o644)
                    installed_bytes += wsrc.stat().st_size
                    pkg_file_count += 1
                    shared_core_files += 1

            # Inject shared declarative layouts from core/layouts/*.json when present
            layouts_src = core_dir / "layouts"
            if layouts_src.is_dir():
                for lsrc in sorted(layouts_src.glob("*.json")):
                    if not lsrc.is_file():
                        continue
                    ldst = pkg_root / "usr/share/obuntu/layouts" / lsrc.name
                    ldst.parent.mkdir(parents=True, exist_ok=True)
                    shutil.copy2(lsrc, ldst)
                    os.chmod(ldst, 0o644)
                    installed_bytes += lsrc.stat().st_size
                    pkg_file_count += 1
                    shared_core_files += 1

            # Expose canonical /usr/share/osmund/* symlinks for all OSmund desktop assets
            osmund_share = pkg_root / "usr/share/osmund"
            osmund_share.mkdir(parents=True, exist_ok=True)
            for sub in (
                "quickshell", "themes", "layouts", "branding", "hypr", "menu", "greeter", "greetd",
                "foot", "fuzzel", "mako", "waybar", "flea", "thunar", "android", "winapp", "migrations",
            ):
                link_dst = osmund_share / sub
                if not link_dst.exists() and not link_dst.is_symlink():
                    os.symlink(f"../obuntu/{sub}", link_dst)
                    pkg_file_count += 1
            # Expose canonical Wayland session entry alongside compat obuntu.desktop
            ws_osmund = pkg_root / "usr/share/wayland-sessions/osmund.desktop"
            if (pkg_root / "usr/share/wayland-sessions/obuntu.desktop").is_file() and not ws_osmund.exists():
                os.symlink("obuntu.desktop", ws_osmund)
                pkg_file_count += 1

        installed_kb = max(1, (installed_bytes + 1023) // 1024)
        control = (
            f"Package: {pkg_name}\n"
            f"Version: {version}\n"
            f"Section: admin\n"
            f"Priority: optional\n"
            f"Architecture: all\n"
            f"Installed-Size: {installed_kb}\n"
            f"Maintainer: OSmund Maintainers <security@osmund.uk>\n"
            f"Homepage: https://osmund.uk\n"
            f"Depends: {meta['depends']}\n"
            + (f"Recommends: {meta['recommends']}\n" if meta.get("recommends") else "")
            + (f"Suggests: {meta['suggests']}\n" if meta.get("suggests") else "")
            + (f"Provides: {meta['provides']}\n" if meta.get("provides") else "")
            + (f"Breaks: {meta['breaks']}\n" if meta.get("breaks") else "")
            + (f"Replaces: {meta['replaces']}\n" if meta.get("replaces") else "")
            + f"Description: {meta['description']}\n"
        )
        (debian_dir / "control").write_text(control, encoding="utf-8")

        if conffiles:
            (debian_dir / "conffiles").write_text("\n".join(sorted(conffiles)) + "\n", encoding="utf-8")

        if meta["postinst"]:
            pi = debian_dir / "postinst"
            pi.write_text(meta["postinst"], encoding="utf-8")
            os.chmod(pi, 0o755)

        out_deb = out_dir / f"{pkg_name}_{version}_all.deb"
        build_jobs.append(("deb", pkg_root, out_deb, f"{pkg_file_count:3d} files"))

    # 2. Stage the 6 transitional obuntu-* packages (Section: oldlibs, zero payload overlap)
    for pkg_name, meta in PACKAGES.items():
        legacy_name = meta["legacy"]
        pkg_root = td_path / legacy_name
        debian_dir = pkg_root / "DEBIAN"
        doc_dir = pkg_root / "usr/share/doc" / legacy_name
        debian_dir.mkdir(parents=True)
        doc_dir.mkdir(parents=True)

        readme = (
            f"Obuntu has been renamed to OSmund (https://osmund.uk).\n"
            f"This transitional package upgrades {legacy_name} to {pkg_name} (= {version}).\n"
            f"It contains no runtime files and may be safely removed once the upgrade completes.\n"
        )
        (doc_dir / "README.transition").write_text(readme, encoding="utf-8")

        control = (
            f"Package: {legacy_name}\n"
            f"Version: {version}\n"
            f"Section: oldlibs\n"
            f"Priority: optional\n"
            f"Architecture: all\n"
            f"Installed-Size: 1\n"
            f"Maintainer: OSmund Maintainers <security@osmund.uk>\n"
            f"Homepage: https://osmund.uk\n"
            f"Depends: {pkg_name} (= {version})\n"
            f"Description: Transitional package — Obuntu is now OSmund ({pkg_name})\n"
            f" This empty transitional package smoothly upgrades existing Obuntu\n"
            f" installations from {legacy_name} to {pkg_name} on https://osmund.uk.\n"
            f" It can be safely removed after upgrading.\n"
        )
        (debian_dir / "control").write_text(control, encoding="utf-8")

        out_deb = out_dir / f"{legacy_name}_{version}_all.deb"
        build_jobs.append(("old", pkg_root, out_deb, f"transitional -> {pkg_name}"))

    # 2b. Stage the 4 modular install-on-switch / uninstall-on-change layout add-on .debs
    LAYOUT_PACKS = {
        "osmund-layout-windows": {
            "layout_id": "windows-11",
            "provides": f"osmund-layout-windows-11 (= {version})",
            "description": "OSmund modular 1:1 Windows 11 desktop layout pack\n"
                           " Lightweight install-on-switch layout pack providing the 48px centered bottom\n"
                           " taskbar, Start menu, right window controls, and Snap-ready Hyprland rules.\n"
                           " Automatically uninstalled by `osmund layout` when switching to another layout.",
            "hyprland_conf": (
                "# OSmund modular layout pack: Windows 11 (1:1)\n"
                "# Installed on demand by `osmund layout set windows-11`; purged on switch.\n"
                "decoration {\n"
                "    rounding = 8\n"
                "}\n"
                "general {\n"
                "    gaps_in = 0\n"
                "    gaps_out = 0\n"
                "    border_size = 1\n"
                "}\n"
                "# Windows 11 Snap-style keyboard assist (Super+Arrows)\n"
                "bind = SUPER, Left, movewindow, l\n"
                "bind = SUPER, Right, movewindow, r\n"
                "bind = SUPER, Up, fullscreen, 1\n"
                "bind = SUPER, Down, togglefloating\n"
            ),
            "qml_module": (
                "import QtQuick\n"
                "QtObject {\n"
                "    readonly property string layoutId: \"windows-11\"\n"
                "    readonly property string displayName: \"Windows 11\"\n"
                "    readonly property string barEdge: \"bottom\"\n"
                "    readonly property int barHeightPx: 48\n"
                "    readonly property string taskbarAlign: \"centered\"\n"
                "    readonly property string dockMode: \"hidden\"\n"
                "    readonly property string launcherStyle: \"start-menu-center\"\n"
                "    readonly property string titlebarButtons: \"right-icons\"\n"
                "    readonly property bool showSystemTrayRight: true\n"
                "}\n"
            ),
        },
        "osmund-layout-macos": {
            "layout_id": "macos",
            "provides": None,
            "description": "OSmund modular 1:1 macOS desktop layout pack\n"
                           " Lightweight install-on-switch layout pack providing the 26px top menu bar,\n"
                           " floating Liquid Glass bottom dock, left traffic-light titlebar dots, and\n"
                           " Spotlight launcher rules. Automatically uninstalled when switching layouts.",
            "hyprland_conf": (
                "# OSmund modular layout pack: macOS (1:1)\n"
                "# Installed on demand by `osmund layout set macos`; purged on switch.\n"
                "decoration {\n"
                "    rounding = 12\n"
                "}\n"
                "general {\n"
                "    gaps_in = 8\n"
                "    gaps_out = 12\n"
                "    border_size = 1\n"
                "}\n"
            ),
            "qml_module": (
                "import QtQuick\n"
                "QtObject {\n"
                "    readonly property string layoutId: \"macos\"\n"
                "    readonly property string displayName: \"macOS\"\n"
                "    readonly property string barEdge: \"top\"\n"
                "    readonly property int barHeightPx: 26\n"
                "    readonly property string taskbarAlign: \"none\"\n"
                "    readonly property string dockMode: \"bottom-pill\"\n"
                "    readonly property string launcherStyle: \"spotlight\"\n"
                "    readonly property string titlebarButtons: \"left-dots\"\n"
                "    readonly property bool dockMagnification: true\n"
                "}\n"
            ),
        },
        "osmund-layout-omarchy": {
            "layout_id": "omarchy",
            "provides": None,
            "description": "OSmund modular Omarchy keyboard-first tiling layout pack\n"
                           " Lightweight install-on-switch layout pack providing a flush 24px top bar,\n"
                           " zero dock, pure dwindle tiling, and no titlebars.\n"
                           " Automatically uninstalled by `osmund layout` when switching to another layout.",
            "hyprland_conf": (
                "# OSmund modular layout pack: Omarchy (tiling)\n"
                "# Installed on demand by `osmund layout set omarchy`; purged on switch.\n"
                "decoration {\n"
                "    rounding = 4\n"
                "}\n"
                "general {\n"
                "    layout = dwindle\n"
                "    gaps_in = 4\n"
                "    gaps_out = 8\n"
                "    border_size = 2\n"
                "}\n"
            ),
            "qml_module": (
                "import QtQuick\n"
                "QtObject {\n"
                "    readonly property string layoutId: \"omarchy\"\n"
                "    readonly property string displayName: \"Omarchy\"\n"
                "    readonly property string barEdge: \"top\"\n"
                "    readonly property int barHeightPx: 24\n"
                "    readonly property string taskbarAlign: \"none\"\n"
                "    readonly property string dockMode: \"hidden\"\n"
                "    readonly property string launcherStyle: \"spotlight\"\n"
                "    readonly property string titlebarButtons: \"none\"\n"
                "}\n"
            ),
        },
        "osmund-layout-ubuntu": {
            "layout_id": "ubuntu",
            "provides": None,
            "description": "OSmund modular classic Ubuntu desktop layout pack\n"
                           " Lightweight install-on-switch layout pack providing a 28px top bar,\n"
                           " full-height left vertical dock rail, and right window controls.\n"
                           " Automatically uninstalled by `osmund layout` when switching to another layout.",
            "hyprland_conf": (
                "# OSmund modular layout pack: Ubuntu\n"
                "# Installed on demand by `osmund layout set ubuntu`; purged on switch.\n"
                "decoration {\n"
                "    rounding = 8\n"
                "}\n"
                "general {\n"
                "    gaps_in = 4\n"
                "    gaps_out = 6\n"
                "    border_size = 1\n"
                "}\n"
            ),
            "qml_module": (
                "import QtQuick\n"
                "QtObject {\n"
                "    readonly property string layoutId: \"ubuntu\"\n"
                "    readonly property string displayName: \"Ubuntu\"\n"
                "    readonly property string barEdge: \"top\"\n"
                "    readonly property int barHeightPx: 28\n"
                "    readonly property string taskbarAlign: \"none\"\n"
                "    readonly property string dockMode: \"left-rail\"\n"
                "    readonly property string launcherStyle: \"start-menu-left\"\n"
                "    readonly property string titlebarButtons: \"right-icons\"\n"
                "}\n"
            ),
        },
    }

    for lp_pkg, lp_meta in LAYOUT_PACKS.items():
        lid = lp_meta["layout_id"]
        pkg_root = td_path / lp_pkg
        debian_dir = pkg_root / "DEBIAN"
        pack_dir = pkg_root / "usr/share/osmund/layout-packs" / lid
        debian_dir.mkdir(parents=True)
        pack_dir.mkdir(parents=True)

        lsrc = core_dir / "layouts" / f"{lid}.json"
        assert lsrc.is_file(), f"Missing canonical layout manifest {lsrc}"
        shutil.copy2(lsrc, pack_dir / "layout.json")
        os.chmod(pack_dir / "layout.json", 0o644)
        (pack_dir / "hyprland.conf").write_text(lp_meta["hyprland_conf"], encoding="utf-8")
        os.chmod(pack_dir / "hyprland.conf", 0o644)
        (pack_dir / "LayoutModule.qml").write_text(lp_meta["qml_module"], encoding="utf-8")
        os.chmod(pack_dir / "LayoutModule.qml", 0o644)

        lp_bytes = sum(p.stat().st_size for p in pack_dir.iterdir() if p.is_file())
        lp_kb = max(1, (lp_bytes + 1023) // 1024)
        control = (
            f"Package: {lp_pkg}\n"
            f"Version: {version}\n"
            f"Section: x11\n"
            f"Priority: optional\n"
            f"Architecture: all\n"
            f"Installed-Size: {lp_kb}\n"
            f"Maintainer: OSmund Maintainers <security@osmund.uk>\n"
            f"Homepage: https://osmund.uk\n"
            f"Depends: osmund-desktop (= {version})\n"
            + (f"Provides: {lp_meta['provides']}\n" if lp_meta.get("provides") else "")
            + f"Description: {lp_meta['description']}\n"
        )
        (debian_dir / "control").write_text(control, encoding="utf-8")

        out_deb = out_dir / f"{lp_pkg}_{version}_all.deb"
        build_jobs.append(("layout", pkg_root, out_deb, f"modular layout -> {lid}"))

    # 3. Compress & assemble all .deb archives concurrently
    max_workers = min(len(build_jobs), max(2, os.cpu_count() or 4))
    with concurrent.futures.ThreadPoolExecutor(max_workers=max_workers) as pool:
        futs = [(kind, out_deb, note, pool.submit(build_deb, pkg_root, out_deb)) for kind, pkg_root, out_deb, note in build_jobs]
        for kind, out_deb, note, fut in futs:
            fut.result()
            if kind == "deb":
                print(f"  [deb] {out_deb.name:52s} ({note}, {out_deb.stat().st_size // 1024:5d} KiB)")
            elif kind == "layout":
                print(f"  [lay] {out_deb.name:52s} ({note}, {out_deb.stat().st_size // 1024:5d} KiB)")
            else:
                print(f"  [old] {out_deb.name:52s} ({note})")

if skipped_untracked:
    print(f"[osmund-debs] Left out {skipped_untracked} untracked overlay file(s).", file=sys.stderr)
print(
    f"[osmund-debs] Built {len(PACKAGES)} osmund-* + {len(PACKAGES)} transitional obuntu-* + "
    f"{len(LAYOUT_PACKS)} modular osmund-layout-* packages "
    f"from {total_files} overlay files + {shared_core_files} shared core/ files "
    f"({skipped_postinst} postinst-managed, {skipped_dev_tests} dev-only test files stripped)."
)
PY
