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


def run_helper(script: pathlib.Path, args: list[str], env_extra: dict[str, str]) -> subprocess.CompletedProcess[str]:
    env = os.environ.copy()
    env.update(env_extra)
    return subprocess.run([sys.executable, str(script), *args], text=True, capture_output=True, env=env)


def test_android_apps_helper() -> None:
    assert ANDROID_APPS.is_file(), "missing android-apps helper"
    assert os.access(ANDROID_APPS, os.X_OK), "android-apps helper must be executable"

    with tempfile.TemporaryDirectory() as tmp:
        root = pathlib.Path(tmp)
        (root / "etc/osmund/mobile").mkdir(parents=True)
        (root / "etc/osmund/mobile/waydroid-lxc.cfg").write_text("# test\n")

        res = run_helper(ANDROID_APPS, ["status"], {"OSMUND_ANDROID_ROOT": str(root)})
        assert res.returncode == 0, res.stderr
        data = json.loads(res.stdout)
        assert data["ok"] is True
        assert data["mount_host_home"] is False
        assert data["privileged_gms"] is False
        assert data["play_integrity_spoofing"] is False
        assert data["google_wallet_emv_supported"] is False
        assert data["lxc_hardening_present"] is True

        # Without /dev/binderfs, install exits cleanly with a plain-English progress line
        ins = run_helper(ANDROID_APPS, ["install"], {"OSMUND_ANDROID_ROOT": str(root)})
        assert ins.returncode == 1
        assert "Kernel binder driver missing" in ins.stdout

        # Wallet catalog lists Garmin Pay, Fidesmo Pay & UK installable wallet apps honestly
        cat = run_helper(ANDROID_APPS, ["wallet-catalog"], {"OSMUND_ANDROID_ROOT": str(root)})
        assert cat.returncode == 0
        cat_data = json.loads(cat.stdout)
        assert cat_data["ok"] is True and cat_data["spoofing_forbidden"] is True
        ids = {a["id"] for a in cat_data["apps"]}
        assert {"osmund-wallet", "garmin-pay", "fidesmo-pay", "curve-pay", "starling-bank", "monzo"}.issubset(ids)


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


def main() -> int:
    test_android_apps_helper()
    test_bootloader_helper()
    print("OK: OSmund Mobile android-apps and bootloader helpers verified.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
