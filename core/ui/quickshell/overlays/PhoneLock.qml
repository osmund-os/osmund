import Quickshell
import Quickshell.Io
import QtQuick
import qs.controls
import qs.theme

// OSmund Mobile lock screen. The PIN is the user's own password, checked by
// Ubuntu's password checker (unix_chkpwd); this file never decides by itself.
Item {
    id: lockRoot
    objectName: "lock-screen"
    Accessible.role: Accessible.Pane
    Accessible.name: "Lock screen"

    property string pin: ""
    property string message: ""
    property int failedAttempts: 0
    property int waitSeconds: 0
    property bool checking: false
    property string timeText: Qt.formatTime(new Date(), "HH:mm")
    property string dateText: Qt.formatDate(new Date(), "dddd d MMMM")

    // Fingerprint (Android / GrapheneOS model):
    // - First unlock after boot (BFU) ALWAYS requires primary PIN.
    // - Lockdown mode immediately disables biometrics until primary PIN is entered.
    // - Five failed biometric reads fall back to primary PIN.
    // - Never while the PIN pad is open: on a phone with the sensor under the screen, its keys are on top of it.
    property bool pinNeeded: true
    property bool pinOpen: false
    property bool lockdownActive: false
    property int fingerFails: 0
    property string fingerSeen: ""
    readonly property bool fingerOn: visible && !pinOpen && !pinNeeded && !lockdownActive && fingerFails < 5 && fingerReady
    property bool fingerReady: false
    // Where the sensor is under the screen: { x, y, r } on a screen of w by h. null when it is not under it
    property var sensor: null
    readonly property var fingerCommand: [Quickshell.env("OSMUND_FINGER") || "/usr/local/bin/osmund-fingerprint", "finger"]
    // Set when we end a read ourselves, so that end is not taken for a broken reader
    property bool fingerDropped: false
    onFingerOnChanged: {
        fingerRetry.stop();
        if (fingerOn && !fingerDropped) fingerCheck.running = true;
        else if (!fingerOn && fingerCheck.running) { fingerDropped = true; fingerCheck.running = false; }
    }

    signal unlocked()

    function enterLockdown() {
        lockdownActive = true;
        pinNeeded = true;
        message = "Lockdown active — biometrics disabled";
    }

    function open() {
        failedAttempts = 0;
        fingerFails = 0;
        pinNeeded = false;
        lockdownActive = false;
        pin = "";
        message = "";
        pinOpen = false;
        unlocked();
    }
    function fingerAnswered(code) {
        const matched = code === 0 && fingerSeen === "verify-match";
        const result = fingerSeen;
        fingerSeen = "";
        if (fingerDropped) {
            fingerDropped = false;
            if (fingerOn) fingerCheck.running = true;
            return;
        }
        if (!fingerOn) return;
        if (matched) { open(); return; }
        if (result === "verify-no-match") { fingerFails += 1; message = "Finger not recognised"; }
        else if (result === "verify-blocked") { fingerFails = 5; message = "Too many tries. Enter your PIN"; }
        else if (result !== "verify-timeout") fingerReady = false;
        if (fingerOn) fingerRetry.restart();
    }
    // Asked afresh each time the lock screen shows: a finger may have been added or removed
    onVisibleChanged: { fingerReady = false; if (visible && !pinNeeded) readerCheck.running = true; }

    Process {
        id: readerCheck
        command: lockRoot.fingerCommand.concat(["list"])
        stdout: StdioCollector { id: readerList }
        onExited: (code, status) => {
            let r = {};
            try { r = JSON.parse(readerList.text); } catch (e) {}
            lockRoot.sensor = r.r > 0 && r.w > 0 && r.h > 0 ? r : null;
            lockRoot.fingerReady = code === 0 && r.enrolled > 0;
        }
    }
    Process {
        id: fingerCheck
        command: lockRoot.fingerCommand.concat(["verify"])
        stdout: SplitParser {
            onRead: line => {
                const m = line.match(/verify-[a-z-]+/);
                if (m) lockRoot.fingerSeen = m[0];
            }
        }
        onExited: (code, status) => lockRoot.fingerAnswered(code)
    }
    Timer { id: fingerRetry; interval: 600; onTriggered: if (lockRoot.fingerOn) fingerCheck.running = true }

    function submit() {
        if (checking || waitSeconds > 0 || pin.length < 4) return;
        checking = true;
        message = "";
        checker.stdinText = pin + "\0";
        checker.running = true;
    }

    function answered(code) {
        checker.stdinText = "";
        pin = "";
        checking = false;
        if (code === 0) { open(); return; }
        failedAttempts += 1;
        message = "Wrong PIN";
        // Five tries, then 30 seconds, doubling up to an hour
        if (failedAttempts >= 5) waitSeconds = Math.min(3600, 30 * Math.pow(2, failedAttempts - 5));
    }

    Process {
        id: checker
        property string stdinText: ""
        command: ["/usr/sbin/unix_chkpwd", Quickshell.env("USER"), "nonull"]
        onExited: (code, status) => lockRoot.answered(code)
    }

    Timer {
        interval: 1000
        running: true
        repeat: true
        onTriggered: {
            lockRoot.timeText = Qt.formatTime(new Date(), "HH:mm");
            lockRoot.dateText = Qt.formatDate(new Date(), "dddd d MMMM");
            if (lockRoot.waitSeconds > 0) lockRoot.waitSeconds -= 1;
        }
    }

    PhoneBackdrop {
        anchors.fill: parent
        timeText: lockRoot.timeText
        dateText: lockRoot.dateText
    }
    OsmundWordmark {
        anchors.horizontalCenter: parent.horizontalCenter
        y: 52
        size: 28
    }

    MouseArea {
        anchors.fill: parent
        enabled: !lockRoot.pinOpen
        property real from: 0
        // A finger on the sensor is for the sensor
        onPressed: m => { from = m.y; if (target.visible && target.has(m.x, m.y)) m.accepted = false; }
        onReleased: m => { if (from - m.y > 72) lockRoot.pinOpen = true; }
        onClicked: lockRoot.pinOpen = true
    }

    Text {
        visible: !lockRoot.pinOpen
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 56
        text: lockRoot.message !== "" ? lockRoot.message : lockRoot.fingerOn ? "Touch the sensor, or swipe up for your PIN" : "Swipe up to unlock"
        color: Theme.c.fg
        font.family: Theme.font
        font.pixelSize: Theme.textLg
    }

    // The sensor. Under the screen, it shows exactly where to touch
    Rectangle {
        id: target
        objectName: "finger-target"
        readonly property real across: lockRoot.sensor ? lockRoot.width / lockRoot.sensor.w : 1
        readonly property real down: lockRoot.sensor ? lockRoot.height / lockRoot.sensor.h : 1
        function has(px, py) { return Math.hypot(px - x - radius, py - y - radius) <= radius * 1.25; }
        visible: lockRoot.fingerOn
        radius: lockRoot.sensor ? Math.round(lockRoot.sensor.r * across) : 32
        width: radius * 2
        height: radius * 2
        x: lockRoot.sensor ? Math.round(lockRoot.sensor.x * across) - radius : (lockRoot.width - width) / 2
        y: lockRoot.sensor ? Math.round(lockRoot.sensor.y * down) - radius : lockRoot.height - 200
        color: Theme.alpha(Theme.c.accent, Theme.selectedAlpha)
        border.width: 2
        border.color: Theme.c.accent
        Accessible.role: Accessible.StaticText
        Accessible.name: "Fingerprint sensor"
        Glyph {
            anchors.centerIn: parent
            name: "finger"
            size: Math.round(target.width * 0.55)
            ink: Theme.c.fg
        }
    }

    Column {
        visible: lockRoot.pinOpen
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 36
        spacing: 18
        Text {
            anchors.horizontalCenter: parent.horizontalCenter
            text: lockRoot.waitSeconds > 0 ? "Try again in " + lockRoot.waitSeconds + " s"
                : lockRoot.checking ? "Checking" : lockRoot.message !== "" ? lockRoot.message
                : lockRoot.lockdownActive ? "Lockdown — enter your PIN"
                : lockRoot.pinNeeded ? "Enter your PIN after restart" : "Enter your PIN"
            color: Theme.c.fg
            font.family: Theme.font
            font.pixelSize: Theme.textLg
            font.weight: lockRoot.message !== "" || lockRoot.waitSeconds > 0 || lockRoot.lockdownActive ? Font.DemiBold : Font.Normal
        }
        PinPad {
            anchors.horizontalCenter: parent.horizontalCenter
            entered: lockRoot.pin.length
            busy: lockRoot.checking || lockRoot.waitSeconds > 0
            onDigit: value => { if (lockRoot.pin.length < 16) lockRoot.pin += value; lockRoot.message = ""; }
            onBackspace: lockRoot.pin = lockRoot.pin.slice(0, -1)
            onAccepted: lockRoot.submit()
        }
    }
}
