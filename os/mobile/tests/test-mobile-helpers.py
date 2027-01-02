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


def test_tailscale_dev_projects_helper() -> None:
    """Verify `osmund-headless dev` project discovery and join-command validation in network-files."""
    with tempfile.TemporaryDirectory() as tmp:
        root = pathlib.Path(tmp)
        bindir = root / "bin"
        bindir.mkdir()
        ts_state = root / "ts-status.json"
        dev_out = root / "dev-out.txt"
        dev_code = root / "dev-code.txt"
        dev_calls = root / "dev-calls.log"

        ts_bin = bindir / "tailscale"
        ts_bin.write_text(
            f"#!/bin/sh\n"
            f"if [ \"$1\" = status ] && [ \"$2\" = --json ]; then\n"
            f"  cat {ts_state}\n"
            f"  exit 0\n"
            f"fi\n"
            f"exit 1\n",
            encoding="utf-8",
        )
        ts_bin.chmod(0o755)

        dev_bin = bindir / "osmund-headless"
        dev_bin.write_text(
            f"#!/bin/sh\n"
            f"printf '%s\\n' \"$*\" >> {dev_calls}\n"
            f"cat {dev_out}\n"
            f"exit $(cat {dev_code})\n",
            encoding="utf-8",
        )
        dev_bin.chmod(0o755)

        base_env = os.environ.copy()
        base_env["PATH"] = f"{bindir}:{base_env.get('PATH', '')}"
        base_env["OSMUND_NETFILES_STATE_DIR"] = str(root / "state")
        base_env["OSMUND_NETFILES_DRY_RUN"] = "0"
        base_env["OSMUND_DEV_HELPER"] = str(dev_bin)

        # 1. Fail-closed on invalid peer or project names
        for bad_peer in ("../escape", "--flag", "bad name", ""):
            r = subprocess.run([str(NETFILES), "dev-projects", bad_peer], text=True, capture_output=True, env=base_env)
            assert r.returncode == 2 and json.loads(r.stdout)["error"] == "invalid-peer-name", (bad_peer, r.stdout)

        r_bad_proj = subprocess.run([str(NETFILES), "dev-join-cmd", "laptop", "../secret"], text=True, capture_output=True, env=base_env)
        assert r_bad_proj.returncode == 2 and json.loads(r_bad_proj.stdout)["error"] == "invalid-project-name"

        # 2. Fail-closed when Tailscale is disconnected
        ts_state.write_text(json.dumps({
            "BackendState": "Stopped",
            "Self": {"DNSName": "pixel.tail.ts.net.", "TailscaleIPs": ["100.64.0.2"]},
            "Peer": {"k1": {"HostName": "laptop", "DNSName": "laptop.tail.ts.net.", "TailscaleIPs": ["100.64.0.3"], "Online": True}},
        }), encoding="utf-8")
        r_off = subprocess.run([str(NETFILES), "dev-projects", "laptop"], text=True, capture_output=True, env=base_env)
        off_json = json.loads(r_off.stdout)
        assert r_off.returncode == 1 and off_json["ok"] is False and off_json["error"] == "tailscale-disconnected" and off_json["projects"] == []

        r_join_off = subprocess.run([str(NETFILES), "dev-join-cmd", "laptop", "shop"], text=True, capture_output=True, env=base_env)
        assert r_join_off.returncode == 1 and json.loads(r_join_off.stdout)["error"] == "tailscale-disconnected"

        st_off = json.loads(subprocess.check_output([str(NETFILES), "status"], text=True, env=base_env))
        assert st_off["tailscale"]["connected"] is False and st_off["tailscale"]["peers"] == []

        # 3. Connected: discovers projects using exact `osmund-headless dev projects <peer>` grammar and filters unsafe names
        ts_state.write_text(json.dumps({
            "BackendState": "Running",
            "Self": {"DNSName": "pixel.tail.ts.net.", "TailscaleIPs": ["100.64.0.2"]},
            "CurrentTailnet": {"Name": "osmund.ts.net"},
            "Peer": {
                "k1": {"HostName": "laptop", "DNSName": "laptop.tail.ts.net.", "OS": "linux", "TailscaleIPs": ["100.64.0.3"], "Online": True},
                "k2": {"HostName": "desk", "DNSName": "desk.tail.ts.net.", "OS": "linux", "TailscaleIPs": ["100.64.0.4"], "Online": False},
            },
        }), encoding="utf-8")
        dev_out.write_text("shop\n../evil\napi_v2\nshop\n-bad\n", encoding="utf-8")
        dev_code.write_text("0", encoding="utf-8")

        r_ok = subprocess.run([str(NETFILES), "dev-projects", "laptop"], text=True, capture_output=True, env=base_env)
        ok_json = json.loads(r_ok.stdout)
        assert r_ok.returncode == 0 and ok_json["ok"] is True
        assert ok_json["projects"] == ["shop", "api_v2"], ok_json
        assert ok_json["own_name"] == "pixel"
        assert dev_calls.read_text(encoding="utf-8").splitlines()[-1] == "dev projects laptop"

        # 4. Connected: join-cmd produces exact `osmund-headless dev join <peer> <project>` argv
        r_join = subprocess.run([str(NETFILES), "dev-join-cmd", "laptop", "shop"], text=True, capture_output=True, env=base_env)
        join_json = json.loads(r_join.stdout)
        assert r_join.returncode == 0 and join_json["ok"] is True
        assert join_json["argv"] == [str(dev_bin), "dev", "join", "laptop", "shop"]

        # 5. Connected: peer shares nothing -> returns clear share hint
        dev_out.write_text("laptop: nothing is shared with this device\n", encoding="utf-8")
        dev_code.write_text("1", encoding="utf-8")
        r_none = subprocess.run([str(NETFILES), "dev-projects", "laptop"], text=True, capture_output=True, env=base_env)
        none_json = json.loads(r_none.stdout)
        assert r_none.returncode == 0 and none_json["projects"] == [] and none_json["reason"] == "nothing-shared"
        assert "osmund-headless dev share <folder> --with pixel" in none_json["hint"]

        # 6. Connected: peer doesn't answer -> fail-closed unreachable
        dev_out.write_text("laptop: doesn't answer\n", encoding="utf-8")
        dev_code.write_text("1", encoding="utf-8")
        r_down = subprocess.run([str(NETFILES), "dev-projects", "laptop"], text=True, capture_output=True, env=base_env)
        assert r_down.returncode == 1 and json.loads(r_down.stdout)["reason"] == "peer-unreachable"

        # 7. Connected: missing osmund-headless binary -> fail-closed
        missing_env = dict(base_env, OSMUND_DEV_HELPER=str(root / "missing-headless"))
        r_miss = subprocess.run([str(NETFILES), "dev-projects", "laptop"], text=True, capture_output=True, env=missing_env)
        assert r_miss.returncode == 1 and json.loads(r_miss.stdout)["error"] == "dev-helper-missing"


def main() -> int:
    test_android_apps_helper()
    test_bootloader_helper()
    test_network_files_helper()
    test_privacy_switches_and_camera_helpers()
    test_ai_clis_helper()
    test_tailscale_dev_projects_helper()
    print("OK: OSmund Mobile helpers (android-apps, bootloader, Tailscale/netfiles, privacy, camera, ai-clis) verified.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
