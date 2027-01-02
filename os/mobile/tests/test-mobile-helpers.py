#!/usr/bin/env python3
"""Unit tests for /usr/lib/osmund/android-apps and /usr/lib/osmund/bootloader helpers."""
from __future__ import annotations

import json
import os
import pathlib
import subprocess
import sys
import tempfile

MOBILE_ROOT = pathlib.Path(__file__).resolve().parents[1]
ANDROID_APPS = MOBILE_ROOT / "rootfs-overlay/usr/lib/osmund/android-apps"
BOOTLOADER = MOBILE_ROOT / "rootfs-overlay/usr/lib/osmund/bootloader"
NETFILES = MOBILE_ROOT / "rootfs-overlay/usr/lib/osmund/network-files"
PRIVACY_SWITCHES = MOBILE_ROOT / "rootfs-overlay/usr/lib/osmund/privacy-switches"
CAMERA = MOBILE_ROOT / "rootfs-overlay/usr/lib/osmund/camera"
AI_CLIS = MOBILE_ROOT / "rootfs-overlay/usr/lib/osmund/ai-clis"


def run_helper(script: pathlib.Path, args: list[str], env_extra: dict[str, str]) -> subprocess.CompletedProcess[str]:
    env = os.environ.copy()
    env.update(env_extra)
    return subprocess.run([sys.executable, str(script), *args], text=True, capture_output=True, env=env)


def test_android_apps_helper() -> None:
    """The work is done by osmund-android-apps, which has its own tests. Here: what a phone without it says."""
    assert os.access(ANDROID_APPS, os.X_OK), "android-apps helper must be executable"
    res = subprocess.run([str(ANDROID_APPS), "ask"], input='{"cmd": "status"}\n', text=True, capture_output=True,
                         env=dict(os.environ, OSMUND_ANDROID_APPS_BIN="/nonexistent"))
    answer = json.loads(res.stdout)
    assert res.returncode == 1 and answer["ok"] is False and answer["error"] == "android-not-ready" and answer["message"]


def test_bootloader_helper() -> None:
    assert BOOTLOADER.is_file(), "missing bootloader helper"
    assert os.access(BOOTLOADER, os.X_OK), "bootloader helper must be executable"

    with tempfile.TemporaryDirectory() as tmp:
        root = pathlib.Path(tmp)
        (root / "proc").mkdir(parents=True)
        (root / "proc/cmdline").write_text(
            "console=ttySAC0 androidboot.verifiedbootstate=yellow androidboot.vbmeta.device_state=locked\n"
        )
        env = {"OSMUND_BOOTLOADER_ROOT": str(root), "OSMUND_BOOTLOADER_DRY_RUN": "1"}

        st = json.loads(run_helper(BOOTLOADER, ["status"], env).stdout)
        assert st["ok"] is True
        assert st["verified_boot_state"] == "yellow"
        assert st["bootloader_locked"] is True
        assert st["custom_avb_key_installed"] is True
        assert st["oem_unlock_allowed"] is True  # Default: never limit hardware ownership
        assert st["google_first_logo_replaceable"] is False

        forbid = json.loads(run_helper(BOOTLOADER, ["forbid-unlock"], env).stdout)
        assert forbid["ok"] is True and forbid["oem_unlock_allowed"] is False

        allow = json.loads(run_helper(BOOTLOADER, ["allow-unlock"], env).stdout)
        assert allow["ok"] is True and allow["oem_unlock_allowed"] is True

        rb = json.loads(run_helper(BOOTLOADER, ["reboot-bootloader"], env).stdout)
        assert rb["ok"] is True and rb["dry_run"] is True


def test_network_files_helper() -> None:
    assert NETFILES.is_file(), "missing network-files helper"
    assert os.access(NETFILES, os.X_OK), "network-files helper must be executable"

    with tempfile.TemporaryDirectory() as tmp:
        env = os.environ.copy()
        env["OSMUND_NETFILES_STATE_DIR"] = tmp
        env["OSMUND_NETFILES_DRY_RUN"] = "1"

        st = json.loads(subprocess.check_output([str(NETFILES), "status"], text=True, env=env))
        assert st["ok"] is True and st["private_hosts_only"] is True

        # Tailscale MagicDNS SMB & Taildrive mount cleanly
        m1 = json.loads(subprocess.check_output([str(NETFILES), "mount", "smb://nas.tail1234.ts.net/media"], text=True, env=env))
        assert m1["ok"] is True
        m2 = json.loads(subprocess.check_output([str(NETFILES), "mount", "http://100.100.100.100:8080/"], text=True, env=env))
        assert m2["ok"] is True

        # Fail-closed on public internet SMB host
        bad = subprocess.run([str(NETFILES), "mount", "smb://8.8.8.8/share"], text=True, capture_output=True, env=env)
        assert bad.returncode != 0


def test_privacy_switches_and_camera_helpers() -> None:
    assert PRIVACY_SWITCHES.is_file() and os.access(PRIVACY_SWITCHES, os.X_OK)
    assert CAMERA.is_file() and os.access(CAMERA, os.X_OK)

    with tempfile.TemporaryDirectory() as tmp:
        root = pathlib.Path(tmp)
        env = os.environ.copy()
        env["OSMUND_PRIVACY_STATE_DIR"] = str(root / "priv")
        env["OSMUND_PRIVACY_DRY_RUN"] = "1"

        # Privacy-first defaults: camera & mic on, location OFF by default
        st = json.loads(subprocess.check_output([str(PRIVACY_SWITCHES), "status"], text=True, env=env))
        assert st["ok"] is True and st["camera"] is True and st["microphone"] is True and st["location"] is False

        # Without its program the camera says so, and never claims to have recorded anything
        env["OSMUND_CAMERA_BIN"] = str(root / "missing")
        for args in (["list"], ["capture"], ["serve"]):
            gone = subprocess.run([str(CAMERA), *args], text=True, capture_output=True, env=env)
            answer = json.loads(gone.stdout)
            assert gone.returncode != 0 and answer["ok"] is False and answer["lenses"] == [] and answer["stopped"] is True
        # With it, everything is passed on
        stand_in = root / "camera-bin"
        stand_in.write_text('#!/bin/sh\nprintf "%s|" "$@"\n')
        stand_in.chmod(0o755)
        env["OSMUND_CAMERA_BIN"] = str(stand_in)
        assert subprocess.check_output([str(CAMERA), "serve", "--lens", "0.7x"], text=True, env=env) == "serve|--lens|0.7x|"

        mic_off = json.loads(subprocess.check_output([str(PRIVACY_SWITCHES), "set", "microphone", "off"], text=True, env=env))
        assert mic_off["ok"] is True and mic_off["microphone"] is False
        # The switch osmund-camera reads (its own tests check that it obeys)
        cam_off = json.loads(subprocess.check_output([str(PRIVACY_SWITCHES), "set", "camera", "off"], text=True, env=env))
        assert cam_off["ok"] is True and cam_off["camera"] is False
        assert json.loads((root / "priv/privacy-switches.json").read_text())["camera"] is False

        # Toggle Location on & back off cleanly
        loc_on = json.loads(subprocess.check_output([str(PRIVACY_SWITCHES), "set", "location", "on"], text=True, env=env))
        assert loc_on["ok"] is True and loc_on["location"] is True
        loc_off = json.loads(subprocess.check_output([str(PRIVACY_SWITCHES), "set", "location", "off"], text=True, env=env))
        assert loc_off["ok"] is True and loc_off["location"] is False

        # OS-level location privacy mode (coarse / block / precise)
        loc_coarse = json.loads(subprocess.check_output([str(PRIVACY_SWITCHES), "location-mode", "coarse"], text=True, env=env))
        assert loc_coarse["ok"] is True and loc_coarse["location_mode"] == "coarse" and loc_coarse["location"] is True
        loc_block = json.loads(subprocess.check_output([str(PRIVACY_SWITCHES), "location-mode", "block"], text=True, env=env))
        assert loc_block["ok"] is True and loc_block["location_mode"] == "block" and loc_block["location"] is False

        # Auto-disable idle Wi-Fi / Bluetooth timeouts
        wifi_idle = json.loads(subprocess.check_output([str(PRIVACY_SWITCHES), "idle-radio", "wifi", "15"], text=True, env=env))
        assert wifi_idle["ok"] is True and wifi_idle["wifi_idle_minutes"] == 15
        bt_idle = json.loads(subprocess.check_output([str(PRIVACY_SWITCHES), "idle-radio", "bluetooth", "30"], text=True, env=env))
        assert bt_idle["ok"] is True and bt_idle["bluetooth_idle_minutes"] == 30

        # Per-app Network / Camera / Microphone / Sensors kill-switches (fail-closed by default)
        app_init = json.loads(subprocess.check_output([str(PRIVACY_SWITCHES), "app-get", "org.mozilla.firefox"], text=True, env=env))
        assert app_init["ok"] is True and app_init["policy"]["network"] is False and app_init["policy"]["camera"] is False
        app_net = json.loads(subprocess.check_output([str(PRIVACY_SWITCHES), "app-set", "org.mozilla.firefox", "network", "on"], text=True, env=env))
        assert app_net["ok"] is True and app_net["policy"]["network"] is True and app_net["policy"]["sensors"] is False
        bad_app = subprocess.run([str(PRIVACY_SWITCHES), "app-set", "../escape", "network", "on"], text=True, capture_output=True, env=env)
        assert bad_app.returncode != 0


def test_ai_clis_helper() -> None:
    assert AI_CLIS.is_file() and os.access(AI_CLIS, os.X_OK)
    with tempfile.TemporaryDirectory() as tmp:
        env = os.environ.copy()
        env["OSMUND_AICLIS_STATE_DIR"] = tmp
        env["OSMUND_AICLIS_DRY_RUN"] = "1"

        cat = json.loads(subprocess.check_output([str(AI_CLIS), "catalog"], text=True, env=env))
        assert cat["ok"] is True
        assert {"claude", "codex", "gemini", "opencode", "gh"}.issubset(cat["catalog"].keys())

        ins = json.loads(subprocess.check_output([str(AI_CLIS), "install", "claude"], text=True, env=env))
        assert ins["ok"] is True and ins["tool"] == "claude"

        pair = json.loads(subprocess.check_output([str(AI_CLIS), "pair-host", "jhlinux", "100.106.199.53"], text=True, env=env))
        assert pair["ok"] is True and pair["host"]["host"] == "100.106.199.53"

        # Fail-closed on public internet host
        bad = subprocess.run([str(AI_CLIS), "pair-host", "pub", "1.1.1.1"], text=True, capture_output=True, env=env)
        assert bad.returncode != 0


def main() -> int:
    test_android_apps_helper()
    test_bootloader_helper()
    test_network_files_helper()
    test_privacy_switches_and_camera_helpers()
    test_ai_clis_helper()
    print("OK: OSmund Mobile helpers (android-apps, bootloader, Tailscale/netfiles, privacy, camera, ai-clis) verified.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
