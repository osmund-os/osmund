#!/usr/bin/env python3
"""Unit tests for /usr/lib/osmund/android-apps and /usr/lib/osmund/bootloader helpers."""
from __future__ import annotations

import hashlib
import json
import os
import pathlib
import subprocess
import sys
import tarfile
import tempfile

MOBILE_ROOT = pathlib.Path(__file__).resolve().parents[1]
ANDROID_APPS = MOBILE_ROOT / "rootfs-overlay/usr/lib/osmund/android-apps"
APK_LAUNCH = MOBILE_ROOT / "rootfs-overlay/usr/local/bin/osmund-apk-launch"
TRACKER_BLOCKLIST = MOBILE_ROOT / "rootfs-overlay/etc/osmund/mobile/sandbox-tracker-blocklist.conf"
BOOTLOADER = MOBILE_ROOT / "rootfs-overlay/usr/lib/osmund/bootloader"
OTA_UPDATE = MOBILE_ROOT / "rootfs-overlay/usr/lib/osmund/ota-update"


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
        assert data["zero_telemetry_enforced"] is True
        assert data["zero_tracking_enforced"] is True
        assert data["seamless_desktop_integration"] is True

        # Seamless .desktop registration: looks like any native Linux app, launches in sandbox
        reg = run_helper(
            ANDROID_APPS,
            ["register-desktop", "org.thoughtcrime.securesms", "Signal"],
            {"OSMUND_ANDROID_ROOT": str(root)},
        )
        assert reg.returncode == 0, reg.stderr
        reg_data = json.loads(reg.stdout)
        desktop_file = pathlib.Path(reg_data["desktop_file"])
        assert desktop_file.is_file()
        desktop_txt = desktop_file.read_text()
        assert "Name=Signal\n" in desktop_txt
        assert "Exec=/usr/local/bin/osmund-apk-launch org.thoughtcrime.securesms\n" in desktop_txt
        assert "X-OSmund-Zero-Telemetry=true\n" in desktop_txt
        assert "X-OSmund-Zero-Tracking=true\n" in desktop_txt

        # Verify osmund-apk-launch enforces tracker blocklist fail-closed
        assert APK_LAUNCH.is_file() and os.access(APK_LAUNCH, os.X_OK)
        assert TRACKER_BLOCKLIST.is_file()
        env_dry = os.environ.copy()
        env_dry["OSMUND_APK_DRY_RUN"] = "1"
        env_dry["OSMUND_TRACKER_BLOCKLIST"] = str(TRACKER_BLOCKLIST)
        launch_ok = json.loads(
            subprocess.check_output([str(APK_LAUNCH), "org.thoughtcrime.securesms"], text=True, env=env_dry)
        )
        assert launch_ok["ok"] is True and launch_ok["mount_host_home"] is False

        env_bad = dict(env_dry, OSMUND_TRACKER_BLOCKLIST=str(root / "missing.conf"))
        launch_fail = subprocess.run([str(APK_LAUNCH), "org.thoughtcrime.securesms"], text=True, capture_output=True, env=env_bad)
        assert launch_fail.returncode != 0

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


def test_ota_update_helper() -> None:
    assert OTA_UPDATE.is_file(), "missing ota-update helper"
    assert os.access(OTA_UPDATE, os.X_OK), "ota-update helper must be executable"

    with tempfile.TemporaryDirectory() as tmp:
        root = pathlib.Path(tmp)
        state_dir = root / "state"
        live_dir = root / "live"
        live_dir.mkdir(parents=True)
        (live_dir / "shell.qml").write_text("// old\n")

        env = os.environ.copy()
        env["OSMUND_OTA_STATE_DIR"] = str(state_dir)
        env["OSMUND_OTA_LIVE_DIR"] = str(live_dir)

        st = json.loads(subprocess.check_output([str(OTA_UPDATE), "status"], text=True, env=env))
        assert st["ok"] is True
        assert st["live_ota_zero_reboot"] is True
        assert st["forced_reboots"] is False

        # Build a valid live OTA bundle and apply it with ZERO reboot
        src_bundle = root / "bundle-src"
        src_bundle.mkdir()
        (src_bundle / "shell.qml").write_text("// live-updated-v0.2.0\n")
        tar_path = root / "live-ota.tar"
        with tarfile.open(tar_path, "w") as tf:
            tf.add(src_bundle / "shell.qml", arcname="shell.qml")
        digest = hashlib.sha256(tar_path.read_bytes()).hexdigest()

        # Fail-closed on mismatched SHA-256
        bad = subprocess.run(
            [str(OTA_UPDATE), "apply-live", str(tar_path), "0" * 64, "0.2.0"],
            text=True, capture_output=True, env=env
        )
        assert bad.returncode != 0
        assert "SHA-256 mismatch" in bad.stdout

        # Valid SHA-256 swaps atomically without reboot
        ok = json.loads(
            subprocess.check_output(
                [str(OTA_UPDATE), "apply-live", str(tar_path), digest, "0.2.0"],
                text=True, env=env
            )
        )
        assert ok["ok"] is True
        assert ok["reboot_required"] is False
        assert (live_dir / "shell.qml").read_text() == "// live-updated-v0.2.0\n"

        # Seamless A/B slot staging also requires zero immediate reboot
        img = root / "boot.img"
        img.write_bytes(b"ANDROID!" + b"\x00" * 128)
        img_sha = hashlib.sha256(img.read_bytes()).hexdigest()
        staged = json.loads(
            subprocess.check_output(
                [str(OTA_UPDATE), "stage-slot", str(img), img_sha],
                text=True, env=env
            )
        )
        assert staged["ok"] is True
        assert staged["reboot_required"] is False
        assert staged["activates_on_next_natural_reboot"] is True


def main() -> int:
    test_android_apps_helper()
    test_bootloader_helper()
    test_ota_update_helper()
    print("OK: OSmund Mobile android-apps, bootloader, and zero-restart OTA helpers verified.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
