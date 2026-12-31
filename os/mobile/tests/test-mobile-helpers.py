#!/usr/bin/env python3
"""Unit tests for /usr/lib/osmund/android-apps and /usr/lib/osmund/bootloader helpers."""
from __future__ import annotations

import hashlib
import http.server
import json
import os
import pathlib
import subprocess
import sys
import tarfile
import tempfile
import threading

MOBILE_ROOT = pathlib.Path(__file__).resolve().parents[1]
ANDROID_APPS = MOBILE_ROOT / "rootfs-overlay/usr/lib/osmund/android-apps"
APK_LAUNCH = MOBILE_ROOT / "rootfs-overlay/usr/local/bin/osmund-apk-launch"
TRACKER_BLOCKLIST = MOBILE_ROOT / "rootfs-overlay/etc/osmund/mobile/sandbox-tracker-blocklist.conf"
BOOTLOADER = MOBILE_ROOT / "rootfs-overlay/usr/lib/osmund/bootloader"
OTA_UPDATE = MOBILE_ROOT / "rootfs-overlay/usr/lib/osmund/ota-update"
TELEPHONY = MOBILE_ROOT / "rootfs-overlay/usr/lib/osmund/telephony"
NETFILES = MOBILE_ROOT / "rootfs-overlay/usr/lib/osmund/network-files"
PRIVACY_SWITCHES = MOBILE_ROOT / "rootfs-overlay/usr/lib/osmund/privacy-switches"
CAMERA = MOBILE_ROOT / "rootfs-overlay/usr/lib/osmund/camera"
AI_CLIS = MOBILE_ROOT / "rootfs-overlay/usr/lib/osmund/ai-clis"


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

        # An older bundle, without a screen the phone runs on, changes nothing
        (live_dir / "phone-session.qml").write_text("// new\n")
        old = subprocess.run([str(OTA_UPDATE), "apply-live", str(tar_path), digest, "0.1.0"],
                             text=True, capture_output=True, env=env)
        assert old.returncode != 0 and "older than" in old.stdout, old.stdout
        assert (live_dir / "phone-session.qml").read_text() == "// new\n"
        (live_dir / "phone-session.qml").unlink()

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

        # Live HTTPS OTA check + pull-live against a local hermetic HTTP server (0 reboots!)
        srv_dir = root / "ota-server"
        srv_dir.mkdir()
        live_name = "osmund-mobile-ota-live-mobile-v0.3.0.tar.gz"
        live_tar = srv_dir / live_name
        (src_bundle / "shell.qml").write_text("// live-pulled-v0.3.0\n")
        with tarfile.open(live_tar, "w:gz") as tf:
            tf.add(src_bundle / "shell.qml", arcname="shell.qml")
        live_sha = hashlib.sha256(live_tar.read_bytes()).hexdigest()
        (srv_dir / "SHA256SUMS").write_text(f"{live_sha}  {live_name}\n", encoding="utf-8")

        class QuietHandler(http.server.SimpleHTTPRequestHandler):
            def __init__(self, *a, **kw):
                super().__init__(*a, directory=str(srv_dir), **kw)
            def log_message(self, *a):
                pass

        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), QuietHandler)
        port = server.server_address[1]
        base = f"http://127.0.0.1:{port}"
        (srv_dir / "releases.json").write_text(json.dumps([{
            "tag_name": "mobile-v0.3.0",
            "prerelease": True,
            "assets": [
                {"name": live_name, "browser_download_url": f"{base}/{live_name}"},
                {"name": "SHA256SUMS", "browser_download_url": f"{base}/SHA256SUMS"},
            ],
        }]), encoding="utf-8")
        t = threading.Thread(target=server.serve_forever, daemon=True)
        t.start()
        try:
            env_ota = dict(env, OSMUND_OTA_FEED_URL=f"{base}/releases.json")
            chk = json.loads(subprocess.check_output([str(OTA_UPDATE), "check"], text=True, env=env_ota))
            assert chk["ok"] is True and chk["update_available"] is True and chk["reboot_required"] is False
            pulled = json.loads(subprocess.check_output([str(OTA_UPDATE), "pull-live"], text=True, env=env_ota))
            assert pulled["ok"] is True and pulled["version"] == "mobile-v0.3.0" and pulled["reboot_required"] is False
            assert (live_dir / "shell.qml").read_text() == "// live-pulled-v0.3.0\n"
            again = json.loads(subprocess.check_output([str(OTA_UPDATE), "pull-live"], text=True, env=env_ota))
            assert again["ok"] is True and again["updated"] is False
        finally:
            server.shutdown()


def test_telephony_helper() -> None:
    assert TELEPHONY.is_file(), "missing telephony helper"
    assert os.access(TELEPHONY, os.X_OK), "telephony helper must be executable"

    with tempfile.TemporaryDirectory() as tmp:
        env = os.environ.copy()
        env["OSMUND_TELEPHONY_STATE_DIR"] = tmp
        env["OSMUND_TELEPHONY_DRY_RUN"] = "1"

        st = json.loads(subprocess.check_output([str(TELEPHONY), "status"], text=True, env=env))
        assert st["ok"] is True and st["esim_supported"] is True

        # Reject invalid phone number fail-closed
        bad = subprocess.run([str(TELEPHONY), "dial", "not-a-number!"], text=True, capture_output=True, env=env)
        assert bad.returncode != 0

        # Dial, inspect active call, and hang up
        d = json.loads(subprocess.check_output([str(TELEPHONY), "dial", "+44 7700 900123"], text=True, env=env))
        assert d["ok"] is True and d["call"]["number"] == "+447700900123"
        calls = json.loads(subprocess.check_output([str(TELEPHONY), "calls"], text=True, env=env))
        assert calls["active"] is not None
        hu = json.loads(subprocess.check_output([str(TELEPHONY), "hangup"], text=True, env=env))
        assert hu["ok"] is True and hu["ended"] == 1

        # Send + receive SMS and verify threaded history
        s1 = json.loads(subprocess.check_output([str(TELEPHONY), "sms-send", "+447700900123", "Hello", "from", "OSmund"], text=True, env=env))
        assert s1["ok"] is True and s1["message"]["text"] == "Hello from OSmund"
        r1 = json.loads(subprocess.check_output([str(TELEPHONY), "sms-receive", "+447700900123", "Loud", "and", "clear"], text=True, env=env))
        assert r1["ok"] is True and r1["message"]["direction"] == "incoming"
        lst = json.loads(subprocess.check_output([str(TELEPHONY), "sms-list"], text=True, env=env))
        assert lst["ok"] is True and len(lst["threads"]) == 1 and lst["threads"][0]["count"] == 2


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
        env["OSMUND_CAMERA_DIR"] = str(root / "pics")
        env["OSMUND_CAMERA_DRY_RUN"] = "1"

        # Privacy-first defaults: camera & mic on, location OFF by default
        st = json.loads(subprocess.check_output([str(PRIVACY_SWITCHES), "status"], text=True, env=env))
        assert st["ok"] is True and st["camera"] is True and st["microphone"] is True and st["location"] is False

        # Capture Pro RAW DNG photo with manual ISO/EV/timer & EXIF GPS stripped by default
        cap = json.loads(
            subprocess.check_output(
                [str(CAMERA), "capture", "--mode", "pro_raw", "--lens", "4x", "--aspect", "16:9", "--timer", "3", "--iso", "400", "--ev", "-0.5"],
                text=True, env=env,
            )
        )
        assert cap["ok"] is True and cap["raw_dng"] is True and cap["exif_gps_stripped"] is True
        assert cap["aspect"] == "16:9" and cap["timer_seconds"] == 3 and cap["iso"] == "400"
        assert pathlib.Path(cap["path"]).is_file()

        # Built-in offline QR scanner classifies Wi-Fi, eSIM LPA, and URLs safely (auto_open=False)
        qr_wifi = json.loads(subprocess.check_output([str(CAMERA), "qr-scan", "--payload", "WIFI:T:WPA;S:OSmund;P:secret;;"], text=True, env=env))
        assert qr_wifi["ok"] is True and qr_wifi["kind"] == "wifi" and qr_wifi["auto_open"] is False
        qr_esim = json.loads(subprocess.check_output([str(CAMERA), "qr-scan", "--payload", "LPA:1$smdp.uk$MATCHING-ID"], text=True, env=env))
        assert qr_esim["ok"] is True and qr_esim["kind"] == "esim" and qr_esim["auto_open"] is False
        qr_url = json.loads(subprocess.check_output([str(CAMERA), "qr-scan", "--payload", "https://osmund.uk/mobile/"], text=True, env=env))
        assert qr_url["ok"] is True and qr_url["kind"] == "url" and qr_url["auto_open"] is False

        # Kill Microphone -> 4K60 video records silently (audio_recorded == False)
        mic_off = json.loads(subprocess.check_output([str(PRIVACY_SWITCHES), "set", "microphone", "off"], text=True, env=env))
        assert mic_off["ok"] is True and mic_off["microphone"] is False
        rec = json.loads(subprocess.check_output([str(CAMERA), "record-start", "--lens", "1x", "--res", "4k60"], text=True, env=env))
        assert rec["ok"] is True and rec["audio_recorded"] is False

        # Kill Camera -> capture MUST fail closed!
        cam_off = json.loads(subprocess.check_output([str(PRIVACY_SWITCHES), "set", "camera", "off"], text=True, env=env))
        assert cam_off["ok"] is True and cam_off["camera"] is False
        blocked = subprocess.run([str(CAMERA), "capture", "--mode", "photo", "--lens", "1x"], text=True, capture_output=True, env=env)
        assert blocked.returncode != 0 and "kill-switch" in blocked.stdout.lower()

        # Toggle Location on & back off cleanly
        loc_on = json.loads(subprocess.check_output([str(PRIVACY_SWITCHES), "set", "location", "on"], text=True, env=env))
        assert loc_on["ok"] is True and loc_on["location"] is True
        loc_off = json.loads(subprocess.check_output([str(PRIVACY_SWITCHES), "set", "location", "off"], text=True, env=env))
        assert loc_off["ok"] is True and loc_off["location"] is False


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
    test_ota_update_helper()
    test_telephony_helper()
    test_network_files_helper()
    test_privacy_switches_and_camera_helpers()
    test_ai_clis_helper()
    print("OK: OSmund Mobile helpers (android-apps, bootloader, OTA, telephony, Tailscale/netfiles, privacy, camera, ai-clis) verified.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
