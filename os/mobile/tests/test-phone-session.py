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
import struct
import subprocess
import tempfile
import time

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


def test_buttons_answer_a_question():
    keys = load("osmund-mobile-keys")
    with tempfile.TemporaryDirectory() as tmp:
        keys.PHONE_RUNTIME = tmp
        ask = pathlib.Path(tmp) / "ask.json"
        assert not keys.asked(), "no question"
        for text, yes in ((json.dumps({"until": (time.time() + 5) * 1000}), True), (json.dumps({"until": 0}), False), ("{", False), ("[]", False), ('{"until": "x"}', False),
                          (json.dumps({"until": (time.time() + 3600) * 1000}), False)):
            ask.write_text(text)
            assert keys.asked() == yes, text
        ask.write_text(json.dumps({"until": (time.time() + 5) * 1000}))
        keys.state["screen_off"] = True
        assert not keys.asked(), "a dark screen asks nothing: the power button lights it"
        keys.state["screen_off"] = False


def test_every_window_is_in_the_good_part():
    session = (REPO / "core/ui/quickshell/phone-session.qml").read_text()
    windows = session.split("PanelWindow {")[1:]
    assert len(windows) > 15
    for w in windows:
        name = re.search(r'namespace: "([\w-]+)"', w).group(1)
        margins = re.search(r"margins \{(.*)\}", w[:w.index("namespace")])
        assert margins, f"{name} has no margins, so it could lie on a broken part"
        sides = set(re.findall(r"(top|bottom|left|right): (?:DisplaySafeArea|root\.pageLift)", margins.group(1)))
        assert len(sides) >= 2, name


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


def test_session_files():
    qml = (REPO / "core/ui/quickshell/phone-session.qml").read_text()
    conf = (OVERLAY / "etc/osmund/mobile/compositor.conf").read_text()
    shell = (OVERLAY / "usr/lib/osmund/phone-shell").read_text()
    assert "phone-session.qml" in shell and "phone-shell; swaymsg exit" in conf, "when the shell ends by itself, so does the session"
    assert 'property bool locked: Quickshell.env("OSMUND_PHONE_VIEW") !== "home"' in qml, "must start locked"
    for helper in set(re.findall(r"/usr/lib/osmund/([a-z-]+)", qml + conf)):
        f = OVERLAY / "usr/lib/osmund" / helper
        assert f.is_file() and f.stat().st_mode & 0o111, f"{helper} is missing or not executable"
    unit = (OVERLAY / "etc/systemd/system/osmund-phone.service").read_text()
    assert "Restart=always" in unit, "a shell that ends must come back locked"


def test_calls_on_the_lock_screen():
    qml = REPO / "core/ui/quickshell"
    session, call = (qml / "phone-session.qml").read_text(), (qml / "panels/PhoneCall.qml").read_text()
    lock = session[session.index('"osmund-phone-lock"'):]
    assert "PhoneCall {" in lock, "a call shows on the lock screen"
    assert "locked" not in call and "unlock" not in re.sub(r"//.*", "", call), "the call screen can't unlock the phone"
    unlocks = re.findall(r".*root\.locked = false.*", session)
    assert len(unlocks) == 1 and "onUnlocked" in unlocks[0], "only the PIN or a finger unlocks"
    assert 'root.locked ? "New message" :' in session, "the lock screen never says who wrote"


def test_alarms_on_the_lock_screen():
    qml = REPO / "core/ui/quickshell"
    session, ring = (qml / "phone-session.qml").read_text(), (qml / "panels/PhoneClockRing.qml").read_text()
    lock = session[session.index('"osmund-phone-lock"'):session.index('"osmund-phone-ring-card"')]
    assert "PhoneClockRing {" in lock, "an alarm shows on the lock screen"
    assert "locked" not in ring and "unlock" not in re.sub(r"//.*", "", ring), "an alarm can't unlock the phone"
    assert "!root.litForRing" in session, "an alarm lights a dark screen"
    # Stopping takes a slide; nothing on this screen stops it with a tap
    for line in ring.splitlines():
        assert "alarms.stop()" not in line or "onDone" in line, line
    volume = (OVERLAY / "usr/lib/osmund/volume").read_text()
    sound = (ROOT / "crates/osmund-clock/src/sound.rs").read_text()
    assert "-lt 30" in volume and "LEAST: f64 = 30.0" in sound, "both keep the same least alarm volume"


def test_assistant_asks_and_shows_itself():
    qml, src = REPO / "core/ui/quickshell", ROOT / "crates/osmund-assistant/src"
    session = (qml / "phone-session.qml").read_text()
    handler = session[session.index('target: "assistant"'):]
    handler = handler[:handler.index("readonly property int missed")]
    for name in ("launch", "page", "goHome", "goBack"):
        assert f'function {name}(' in handler and "if (root.locked) return" in handler[handler.index(f"function {name}("):].split("\n", 2)[1] + handler[handler.index(f"function {name}("):].split("\n", 1)[0], name
    # Its own windows are not on the screen as far as its eyes go, or it could answer its own questions
    for window in ("osmund-phone-assistant", "osmund-phone-assistant-sign", "osmund-phone-hud"):
        part = session[session.index(f'"{window}"'):]
        assert "Accessible.ignored: true" in part[:part.index("\n    }\n")], window
    assert "root.assistBusy && !root.sheetShown" in session, "when the sheet is away, the sign with Stop is there"
    assert "!root.assistBusy" in session[session.index("readonly property bool dark"):].split("\n")[0], "it never listens behind a dark screen"
    # A yes comes from the card and nowhere else
    yes = [f.name for f in qml.rglob("*.qml") if "answerCard(true)" in f.read_text() or '"confirm", id' in f.read_text()]
    assert sorted(yes) == ["PhoneAssist.qml", "PhoneAssistant.qml"], yes
    for name in ("PhoneAssist", "PhoneAssistant", "PhoneAssistantSettings"):
        text = (qml / f"panels/{name}.qml").read_text()
        assert set(re.findall(r"command: (\[.*?\])", text)) <= {'[assist.helper, "serve"]'} and "execDetached" not in text, name
    assert "pub struct Allowed(Step);" in (src / "gate.rs").read_text(), "only the gate can make one"
    assert not [f for f in src.glob("*.rs") if f.name != "gate.rs" and "Allowed(step" in f.read_text()]


def test_labels_stay_out_of_the_process_list():
    panels = REPO / "core/ui/quickshell/panels"
    for name in ("PhoneAlarms", "PhoneClock", "PhoneAlarmEdit", "PhoneTimers", "PhoneStopwatch", "PhoneClockRing"):
        text = (panels / f"{name}.qml").read_text()
        assert set(re.findall(r"command: (\[.*?\])", text)) <= {'[alarms.helper, "watch"]'} and "execDetached" not in text, name


def test_numbers_and_texts_stay_out_of_the_process_list():
    panels = REPO / "core/ui/quickshell/panels"
    for name in ("PhoneAsk", "PhoneComms", "PhoneDialer", "PhoneMessages", "PhoneContacts", "PhoneCall"):
        text = (panels / f"{name}.qml").read_text()
        for command in re.findall(r"command: (\[.*?\])", text):
            assert command in ('[line.helper, "ask"]', '[comms.helper, "watch"]', '["wl-copy", "--type", "text/plain;charset=utf-8"]'), command
        assert "execDetached" not in text
    # Text from strangers is never read as rich text, which could fetch pictures
    messages = (panels / "PhoneMessages.qml").read_text()
    assert "PhoneText {\n                            id: said" in messages
    said = (REPO / "core/ui/quickshell/controls/PhoneText.qml").read_text()
    said = said[said.index("id: said"):]
    assert "textFormat: Text.PlainText" in said[:said.index("}")]


def test_picked_text_does_nothing_by_itself():
    qml = REPO / "core/ui/quickshell"
    session = (qml / "phone-session.qml").read_text()
    act = session[session.index("function wordsAct("):session.index("function openLink(")]
    # A number is filled in, never dialled, and no text is sent
    assert "dialerPanel.fill(v)" in act and "root.writeTo(v)" in act and not re.search(r"\.dial\(|\.send\(|\.save\(|sms|cmd: \"(?!page)", act), act
    assert "if (root.locked) return;" in act
    assert "act.warnings.length === 0" in act, "a link with something wrong asks first"
    select = (qml / "controls/PhoneSelect.qml").read_text()
    assert "box.editable && !box.secret" in select and "if (marks.picked && !box.secret) out.push({ id: \"copy-picked\"" in select, "a password is never copied"
    for name in ("PhoneText", "PhoneSelect", "PhoneWords", "PhoneEntry", "EditLine", "PhoneClip"):
        text = (qml / f"controls/{name}.qml").read_text()
        assert "execDetached" not in text and set(re.findall(r"command: (\[.*?\])", text)) <= {'["wl-copy", "--type", "text/plain;charset=utf-8"]', '["wl-paste", "--no-newline", "--type", "text"]'}, name


def test_no_pattern_that_stops_our_engine():
    """osmund-shell stops the whole shell when /[^...]/g without a + meets half a letter, such as the first byte of an e with an accent."""
    qml = REPO / "core/ui/quickshell"
    for f in [*qml.glob("panels/Phone*"), *qml.glob("panels/*.js"), *qml.glob("controls/*"), *qml.glob("home/*"), *qml.glob("installer/Phone*"), qml / "phone-session.qml", qml / "overlays/SpotlightHelpers.js"]:
        if f.is_file():
            assert not re.search(r"\[\^[^\]]*\]/[imu]*g", f.read_text()), f.name


def test_updates_and_backup():
    qml = REPO / "core/ui/quickshell"
    updates, backup = (qml / "panels/PhoneUpdates.qml").read_text(), (qml / "panels/PhoneBackup.qml").read_text()
    session = (qml / "phone-session.qml").read_text()
    # A passphrase goes in on stdin, and nothing here starts a program with one
    assert set(re.findall(r"command: (\[.*?\])", backup)) == {'["tailscale", "status", "--json"]'} and "execDetached" not in backup
    assert re.findall(r"execDetached\((.*?)\)", updates) == ['["systemctl", "reboot"]']
    # A new shell is locked whatever the old one was, and only says where it is when it was asked to
    assert 'Quickshell.env("OSMUND_SHELL_MARK")' in session and "locked" not in session[session.index('target: "keeper"'):].split("\n")[0]
    # No key is in here but those somebody made for us: 64 digits on a line
    keys = [l.split("#")[0].strip() for l in (OVERLAY / "usr/lib/osmund/update-keys").read_text().splitlines()]
    assert all(re.fullmatch(r"[0-9a-f]{64}", k) for k in keys if k)
    rules = json.loads((ROOT / "image/update-rules.json").read_text())
    boot = (ROOT / "image/osmund-generic-init.sh").read_text()
    # What the boot image writes into the phone at each start can't be an update's
    for path in re.findall(r"cp \S+ /newroot/(\S+) ", boot):
        if path.startswith(("usr/lib/osmund", "etc/systemd")):
            assert path in rules["leave"], path
    for name, target in (s.split(" ") for s in rules["start"]):
        assert (OVERLAY / "etc/systemd/system" / name).is_file() and f"WantedBy={target}" in (OVERLAY / "etc/systemd/system" / name).read_text(), name
    for path, _ in rules["needs"]:
        known = path.startswith(("usr/local/bin/", "usr/share/osmund/", "usr/share/obuntu/", "opt/", "usr/lib/modules/", "usr/lib/osmund/flea", "usr/lib/osmund/ladspa", "etc/udev", "usr/lib/osmund/camera-start", "etc/systemd/system/osmund-camera", "etc/systemd/system/osmund-battery-use"))
        assert known or list(OVERLAY.glob(path.rstrip("/") + "*")), f"{path} is nowhere in the phone's files"
    # A service that is a link loses its name when it is disabled
    assert '"disable"' not in re.sub(r"#.*", "", (OVERLAY / "usr/lib/osmund/mobile-factory-reset").read_text())


def test_files():
    panels = REPO / "core/ui/quickshell/panels"
    # File names go in on stdin, never into the process list, and names from anywhere are plain text
    for name in ("PhoneFiles", "PhoneFileList", "PhoneFileView", "PhoneFileStart", "PhoneFilesLink"):
        text = (panels / f"{name}.qml").read_text()
        assert set(re.findall(r"command: (\[.*?\])", text)) <= {'[link.helper, "serve", link.page]'} and "execDetached" not in text, name
        # In each Text that shows a name from outside
        for m in re.finditer(r"\btext: [^;\n]*(?:row\.n\b|view\.name|files\.title|files\.toast|busy\.text|view\.lines)", text):
            assert "textFormat: Text.PlainText" in text[m.start():m.start() + 420], (name, m.group()[:80])
    # Holding is the only way to select, and it takes as long as everywhere else on the phone
    glide = (REPO / "core/ui/quickshell/controls/PhoneGlide.qml").read_text()
    assert "interval: 450" in glide
    # Nothing needs Thunar any more
    for f in (ROOT / "image/phone-packages.txt", OVERLAY / "usr/share/osmund/mobile/system-packages"):
        assert "thunar" not in f.read_text(), f
    # The phone's own partitions can't be mounted with what the owner may do
    rules = (OVERLAY / "etc/polkit-1/rules.d/52-osmund-mobile-drives.rules").read_text()
    assert "filesystem-mount-system" not in rules

def test_taps():
    """The signals this phone's screen really sends: fingers with a number, and never BTN_TOUCH."""
    keys = load("osmund-mobile-keys")
    done = (0, 0, 0)
    slot, finger, across, down = 0x2f, 0x39, 0x35, 0x36

    def run(*steps):
        taps = keys.Taps()
        return [taps.feed(b"".join(struct.pack(keys.EVENT_FMT, 0, 0, *(e if e is done else (3, *e))) for e in events), when)
                for when, *events in steps]

    def tap(y, held=0.1):
        return (0, (finger, 5), (across, 700), (down, y), done), (held, (finger, -1), done)

    assert run(*tap(1500)) == [False, True]
    assert run(*tap(1500, 0.6)) == [False, False], "a hold is no tap"
    assert run(*tap(3050)) == [False, False], "the bar is not the app"
    assert run(tap(900)[0], (0.1, (down, 1400), done), (0.2, (finger, -1), done))[-1] is False, "a swipe is no tap"
    assert run(*tap(1500), (1, (finger, 6), done), (1.1, (finger, -1), done))[-1] is True, "the same place is not said again"
    assert not any(run(tap(900)[0], (0.05, (slot, 1), (finger, 6), done), (0.1, (finger, -1), done), (0.15, (slot, 0), (finger, -1), done))), "two fingers are no tap"
    # Every finger that lands counts, tap or not: the assistant stops for any of them
    taps = keys.Taps()
    taps.feed(b"".join(struct.pack(keys.EVENT_FMT, 0, 0, 3, *e) for e in ((finger, 5), (slot, 1), (finger, 6), (finger, -1))), 0)
    assert taps.landed == 2



def test_terminals_with_a_program_stay_awake():
    """What an app started is found without the kernel's children list, which the phone doesn't have."""
    apps = load("phone-apps")
    p = subprocess.Popen(["sh", "-c", "sleep 20 & wait"])
    try:
        for _ in range(50):
            names = [apps.name_of(k) for k in apps.children(p.pid)]
            if names == ["sleep"]:
                break
            time.sleep(0.05)
        assert names == ["sleep"], names
        assert apps.busy(p.pid, "foot") == "sleep"
    finally:
        for k in apps.children(p.pid):
            subprocess.run(["kill", str(k)], check=False)
        p.wait()


def test_help_from_the_lock_screen():
    """Anyone holding the phone can call for help: only these numbers, and not with one press."""
    page = (REPO / "core/ui/quickshell/overlays/PhoneEmergency.qml").read_text()
    lock = (REPO / "core/ui/quickshell/overlays/PhoneLock.qml").read_text()
    session = (REPO / "core/ui/quickshell/phone-session.qml").read_text()
    assert set(re.findall(r'(?:number: |called\()"(\d+)"', page)) == {"999", "112", "111", "101"}
    assert 'text: "Emergency"' in lock and "onClicked: lockRoot.helpOpen = true" in lock
    assert 'onEmergency: number => link.dial(number, "")' in session


if __name__ == "__main__":
    for name, fn in list(globals().items()):
        if name.startswith("test_"):
            fn()
    print("OK: phone session")
