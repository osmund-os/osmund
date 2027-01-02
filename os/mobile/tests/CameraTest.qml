// SPDX-License-Identifier: MIT
// Drives the real PhoneCamera.qml. Run by test-phone-camera.sh from a copy of core/ui/quickshell.
import Quickshell
import Quickshell.Io
import QtQuick
import qs.panels

ShellRoot {
    id: t
    property int n: 0
    property int waited: 0
    property string first: ""
    readonly property bool oneFile: Quickshell.env("OSMUND_CAMERA_LIVE") === "frame"
    // With a shell that can't show frame:// yet, the script gives the picture a pretend "stale"
    function still(yes) { if (t.oneFile) cam.testStale = yes; }
    // What to do, then what must become true within ten seconds
    property var steps: [
        ["no camera: it says so", () => t.world("none"), () => cam.looked && !cam.ready && cam.trouble === "" && cam.lenses.length === 0],
        ["no camera: the shutter does nothing", () => cam.shoot(), () => !cam.busy && !cam.recording && cam.note === ""],
        ["switched off: it says so", () => t.world("off"), () => cam.looked && !cam.cameraAllowed && !cam.ready],
        ["a driver that won't start: its own words", () => t.world("broken"), () => cam.trouble === "The sensor doesn't answer" && !cam.ready],
        ["a camera that dies: no frozen picture", () => t.world("dies"), () => cam.looked && cam.lenses.length === 1 && !cam.ready && cam.trouble.indexOf("stopped") > 0],
        ["a working camera: a picture", () => t.world("works"), () => cam.ready && cam.lens === "0.7x" && cam.trouble === ""],
        ["the picture moves on", () => { t.first = cam.live; }, () => t.oneFile ? cam.live === "frame://" + cam.liveFile : cam.live !== t.first],
        ["a picture that stands still: it says so", () => t.still(true), () => t.oneFile ? cam.stopped && !cam.ready : cam.ready],
        ["and goes on when it does", () => t.still(false), () => cam.ready && !cam.stopped],
        ["another size of picture is asked for", () => { if (t.oneFile) { cam.testWide = 600; cam.testHigh = 800; } }, () => cam.ready && cam.note === "" && cam.askedSize === (t.oneFile ? "300x400" : "")],
        ["photo", () => cam.shoot(), () => cam.note === "Photo saved" && !cam.busy && cam.lastThumb !== ""],
        ["zoom, ratio, EV and metering controls", () => { cam.setZoom(2.0); cam.cycleRatio(); cam.setEv(0.5); cam.meterAt(0.4, 0.6, true); }, () => cam.ready && cam.zoom === 2.0 && cam.ratio === "16:9" && cam.ev === 0.5 && cam.aeLocked && cam.note === "Photo saved"],
        ["reset metering and ratio", () => { cam.clearMeter(); cam.cycleRatio(); cam.cycleRatio(); cam.setZoom(1.0); cam.setEv(0.0); }, () => cam.ready && !cam.aeLocked && cam.ratio === "4:3" && cam.zoom === 1.0 && cam.ev === 0.0],
        ["photo by timer", () => { cam.note = ""; cam.timerSeconds = 3; cam.shoot(); }, () => cam.countdown === 0 && cam.note === "Photo saved"],
        ["video starts when it really does", () => { cam.timerSeconds = 0; cam.setMode("video"); cam.shoot(); }, () => cam.recording && cam.seconds >= 2],
        ["no lens change meanwhile", () => cam.choose("4x"), () => cam.lens === "0.7x" && cam.recording],
        ["video stops and is saved", () => cam.shoot(), () => !cam.recording && cam.note === "Video saved"],
        ["leaving in the middle of a video", () => cam.shoot(), () => cam.recording && cam.seconds >= 1],
        ["ends the camera", () => { cam.visible = false; }, () => !cam.recording && !cam.ready]
    ]
    function report(s) { Quickshell.execDetached(["sh", "-c", "echo \"$1\" >> \"$CAMERA_TEST_DIR/result\"", "sh", s]); }
    function world(w) { cam.visible = false; setWorld.command = ["sh", "-c", "echo " + w + " > \"$CAMERA_TEST_DIR/world\""]; setWorld.running = true; }

    Process { id: setWorld; onExited: (code, status) => { cam.visible = true; } }
    PanelWindow {
        anchors { top: true; bottom: true; left: true; right: true }
        PhoneCamera { id: cam; anchors.fill: parent; visible: false }
    }
    Timer {
        interval: 500
        running: true
        repeat: true
        onTriggered: {
            if (t.n > 0) {
                const good = t.waited >= 2 && t.steps[t.n - 1][2]();
                t.waited += 1;
                if (!good && t.waited < 20) return;
                t.report((good ? "ok   " : "FAIL ") + t.steps[t.n - 1][0] + (good ? "" : "  [ready " + cam.ready + ", lens " + cam.lens + ", recording " + cam.recording + ", note " + cam.note + ", trouble " + cam.trouble + "]"));
            }
            if (t.n >= t.steps.length) { t.report("end"); running = false; return; }
            t.waited = 0;
            t.steps[t.n][1]();
            t.n += 1;
        }
    }
}
