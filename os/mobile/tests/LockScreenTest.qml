// SPDX-License-Identifier: MIT
// Drives the real PhoneLock.qml and PhoneSetup.qml. Run by test-lock-screen.sh from a copy of
// core/ui/quickshell; it owns the user, the PIN (482615) and the stand-in commands.
import Quickshell
import Quickshell.Io
import QtQuick
import qs.installer
import qs.overlays

ShellRoot {
    id: t
    property int unlocks: 0
    property int n: 0
    property bool locked: true
    property var steps: [
        ["wrong PIN stays locked", () => { lock.pin = "111222"; lock.submit(); }, () => unlocks === 0 && lock.failedAttempts === 1],
        ["short PIN is not tried", () => { lock.pin = "48"; lock.submit(); }, () => unlocks === 0 && lock.failedAttempts === 1],
        ["finger cannot do the first unlock", () => { lock.pin = ""; finger("match"); }, () => unlocks === 0 && !lock.fingerOn],
        ["right PIN unlocks", () => { finger("no"); lock.pin = "482615"; lock.submit(); }, () => unlocks === 1 && lock.pin === ""],
        ["unknown finger stays locked", () => { t.locked = true; }, () => unlocks === 1 && lock.fingerFails === 1],
        ["the target is where the sensor is", () => {}, () => { const f = target(); return f && f.visible && Math.abs(f.x + f.width / 2 - lock.width / 2) < 2 && Math.abs(f.y + f.height / 2 - lock.height * 2361 / 3120) < 2; }],
        ["no finger while the PIN pad is open", () => { lock.pinOpen = true; finger("match"); }, () => unlocks === 1 && !lock.fingerOn && !target().visible],
        ["and again once it is closed", () => { finger(""); lock.pinOpen = false; }, () => unlocks === 1 && lock.fingerOn],
        ["enrolled finger unlocks", () => finger("match"), () => unlocks === 2],
        ["five bad fingers need the PIN", () => { finger("bad"); t.locked = true; }, () => unlocks === 2 && lock.fingerFails === 5 && !lock.fingerOn],
        ["then a good finger is ignored", () => finger("match"), () => unlocks === 2],
        ["five wrong PINs mean waiting", () => { lock.failedAttempts = 4; lock.pin = "000001"; lock.submit(); }, () => lock.waitSeconds > 20 && unlocks === 2],
        ["even the right PIN waits", () => { lock.pin = "482615"; lock.submit(); }, () => unlocks === 2],
        ["setup hands the form to its helper", () => setup.ask("create", { name: "Sam", pin: "482615" }), () => !setup.busy && got.text().indexOf("create {") === 0 && got.text().indexOf("482615") > 0]
    ]
    function finger(what) { Quickshell.execDetached(["sh", "-c", "echo " + what + " > /tmp/finger"]); }
    function target() { return lock.children.find(c => c.objectName === "finger-target"); }
    function report(s) { Quickshell.execDetached(["sh", "-c", "echo '" + s + "' >> /tmp/result"]); }

    PanelWindow {
        anchors { top: true; bottom: true; left: true; right: true }
        PhoneLock {
            id: lock
            anchors.fill: parent
            visible: t.locked
            onUnlocked: { t.unlocks += 1; t.locked = false; }
        }
    }
    PhoneSetup { id: setup; visible: false }
    FileView { id: got; path: "/tmp/setup-got"; watchChanges: true; printErrors: false; onFileChanged: reload() }
    Timer {
        interval: 6000
        running: true
        repeat: true
        onTriggered: {
            if (t.n > 0) t.report((t.steps[t.n - 1][2]() ? "ok   " : "FAIL ") + t.steps[t.n - 1][0]
                + "  [unlocks " + t.unlocks + ", wrong " + lock.failedAttempts + ", fingers " + lock.fingerFails + ", wait " + lock.waitSeconds + ", checking " + lock.checking + ", pin " + lock.pin.length + "]");
            if (t.n >= t.steps.length) { t.report("end"); running = false; return; }
            t.steps[t.n][1]();
            t.n += 1;
        }
    }
}
