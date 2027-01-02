#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""The phone session's plumbing: button events, Wi-Fi list and the session files agree with each other."""
import contextlib
import importlib.machinery
import importlib.util
import io
import json
import pathlib
import re
import subprocess
import tempfile

ROOT = pathlib.Path(__file__).resolve().parents[1]
REPO = ROOT.parents[1]
OVERLAY = ROOT / "rootfs-overlay"


def load(name):
    loader = importlib.machinery.SourceFileLoader(name.replace("-", "_"), str(OVERLAY / "usr/lib/osmund" / name))
    mod = importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name, loader))
    loader.exec_module(mod)
    return mod


def test_buttons():
    keys = load("osmund-mobile-keys")
    with tempfile.TemporaryDirectory() as tmp, contextlib.redirect_stdout(io.StringIO()):
        keys.RUN = pathlib.Path(tmp)
        keys.STATE = keys.RUN / "buttons.json"
        read = lambda: json.loads(keys.STATE.read_text())
        keys.toggle_screen()
        first = read()
        inode = keys.STATE.stat().st_ino
        assert first["screen_off"] and first["event"] == "power"
        keys.toggle_screen()
        assert not read()["screen_off"] and read()["seq"] > first["seq"]
        assert keys.STATE.stat().st_ino == inode, "the shell watches this file, so it must not be replaced"


def test_joined_network_is_marked():
    wifi = load("mobile-wifi")
    rows = "no:Home:90:WPA2:2437 MHz\nyes:Home:80:WPA2:5540 MHz\nno:Other:70::2437 MHz\n"
    wifi.run_cmd = lambda argv, **kw: subprocess.CompletedProcess(
        argv, 0, "aware_nmi0:wifi\nwlan0:wifi\n" if "DEVICE,TYPE" in argv else rows, "")
    out = io.StringIO()
    with contextlib.redirect_stdout(out):
        wifi.cmd_list(False)
    nets = json.loads(out.getvalue())["networks"]
    assert wifi.wifi_device() == "wlan0"
    assert [(n["ssid"], n["active"]) for n in nets] == [("Home", True), ("Other", False)], nets


def test_haptics_helper():
    haptics = load("phone-haptics")
    eff = haptics.pack_rumble_effect(30, 0x6000, 0x8000)
    assert len(eff) == 48, f"expected 48-byte ff_effect, got {len(eff)}"
    ev = haptics.pack_play_event(0, 1)
    assert len(ev) == 24, f"expected 24-byte input_event, got {len(ev)}"
    with tempfile.TemporaryDirectory() as tmp:
        assert haptics.find_vibrator(pathlib.Path(tmp), pathlib.Path(tmp)) is None
        assert haptics.play_pattern("reject", dev_path=pathlib.Path(tmp) / "missing") is False


def test_fingerprint_never_starts_by_itself():
    """Its first start writes storage that can never be put back, so only the owner turns it on."""
    units = OVERLAY / "etc/systemd/system"
    assert not [p for p in units.rglob("*.wants/*") if "finger" in p.name]
    assert "ConditionPathExists=/var/lib/osmund/fingerprint/record\n" in (units / "osmund-fingerprint.service").read_text()
    image = (ROOT / "image/build-osmund-mobile-os.sh").read_text()
    assert "osmund-fingerprint.service" not in image and "osmund-finger.service" not in image
    blocked = (OVERLAY / "etc/modprobe.d/osmund-raven.conf").read_text().splitlines()
    assert {"blacklist sg", "blacklist goodix_fp"} <= set(blocked)
    published = subprocess.run(["git", "ls-files", str(ROOT)], cwd=REPO, text=True, capture_output=True).stdout.split("\n")
    for f in map(pathlib.Path, published):
        assert f.suffix != ".app" and f.name not in ("fp-bridge", "standins.so"), f"{f} must not be published"


def test_session_files():
    qml = (REPO / "core/ui/quickshell/phone-session.qml").read_text()
    conf = (OVERLAY / "etc/osmund/mobile/compositor.conf").read_text()
    assert "phone-session.qml" in conf
    assert 'property bool locked: Quickshell.env("OSMUND_PHONE_VIEW") !== "home"' in qml, "must start locked"
    for helper in set(re.findall(r"/usr/lib/osmund/([a-z-]+)", qml + conf)):
        f = OVERLAY / "usr/lib/osmund" / helper
        assert f.is_file() and f.stat().st_mode & 0o111, f"{helper} is missing or not executable"
    unit = (OVERLAY / "etc/systemd/system/osmund-phone.service").read_text()
    assert "Restart=always" in unit, "a shell that ends must come back locked"


if __name__ == "__main__":
    for name, fn in list(globals().items()):
        if name.startswith("test_"):
            fn()
    print("OK: phone session")
