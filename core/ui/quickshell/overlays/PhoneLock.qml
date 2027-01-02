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
    property bool helpOpen: false      // the page for emergency calls
    property string callsProblem: ""
    signal emergency(string number)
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
    property bool fingerTouching: false
    property bool fingerError: false
    property bool fingerMatched: false
    readonly property bool fingerOn: visible && !pinOpen && !pinNeeded && !lockdownActive && fingerFails < 5 && fingerReady
    readonly property bool aodFingerReady: fingerReady && !pinNeeded && !lockdownActive && fingerFails < 5
    property bool fingerReady: false
    // Where the sensor is under the screen: { x, y, r, w, h, hbm }. null when it is not under it
    property var sensor: null
    readonly property var fingerCommand: [Quickshell.env("OSMUND_FINGER") || "/usr/local/bin/osmund-fingerprint", "finger"]
    // Set when we end a read ourselves, so that end is not taken for a broken reader
    property bool fingerDropped: false
    onFingerOnChanged: {
        fingerRetry.stop();
        if (fingerOn && !fingerDropped) fingerCheck.running = true;
        else if (!fingerOn && fingerCheck.running) { fingerDropped = true; fingerCheck.running = false; }
        if (!fingerOn) fingerTouching = false;
    }

    function haptic(kind) {
        Quickshell.execDetached(["/usr/lib/osmund/phone-haptics", kind]);
    }
    property string nextAlarm: ""      // when it rings, or nothing

    property string after: ""          // an app asked for here, opened once the phone is unlocked
    property bool torch: false
    property bool crowded: false       // notifications under the clock
    readonly property bool smallClock: DisplaySafeArea.low && lockRoot.crowded
    signal unlocked()
    Process { id: torchProc; onExited: (code, status) => { if (code !== 0) lockRoot.torch = false; } }
    function flipTorch() {
        lockRoot.torch = !lockRoot.torch;
        torchProc.command = ["/usr/lib/osmund/torch", lockRoot.torch ? "on" : "off"];
        torchProc.running = true;
    }

    function enterLockdown() {
        lockdownActive = true;
        pinNeeded = true;
        message = "Lockdown active — biometrics disabled";
    }

    function open() {
        failedAttempts = 0;
        fingerFails = 0;
        fingerTouching = false;
        fingerError = false;
        fingerMatched = false;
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
        fingerTouching = false;
        if (fingerDropped) {
            fingerDropped = false;
            if (fingerOn) fingerCheck.running = true;
            return;
        }
        if (!fingerOn) return;
        if (matched) {
            fingerError = false;
            fingerMatched = true;
            haptic("confirm");
            open();
            return;
        }
        if (result === "verify-no-match") {
            fingerFails += 1;
            fingerError = true;
            target.shake();
            haptic("reject");
            if (fingerFails >= 5) {
                message = "Too many tries. Enter your PIN";
                pinOpen = true;
            } else {
                message = "Finger not recognised";
            }
        } else if (result === "verify-blocked") {
            fingerFails = 5;
            fingerError = true;
            target.shake();
            haptic("reject");
            message = "Too many tries. Enter your PIN";
            pinOpen = true;
        } else if (result !== "verify-timeout") {
            fingerReady = false;
        }
        if (fingerOn) fingerRetry.restart();
    }
    // Asked afresh each time the lock screen shows: a finger may have been added or removed
    onVisibleChanged: { lockRoot.helpOpen = false; if (visible) lockRoot.tellTime(); fingerReady = false; if (visible && !pinNeeded) readerCheck.running = true; }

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
                const trimmed = line.trim();
                if (trimmed === "touch-down") {
                    lockRoot.fingerTouching = true;
                    lockRoot.fingerError = false;
                    lockRoot.haptic("tick");
                } else if (trimmed === "touch-up") {
                    lockRoot.fingerTouching = false;
                } else if (trimmed.indexOf("touch-again") === 0) {
                    lockRoot.message = "Hold your finger steady on the sensor";
                }
                const m = trimmed.match(/verify-[a-z-]+/);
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
        id: beat
        interval: 1000
        // In the dark only a wait after wrong PINs goes on counting
        running: lockRoot.visible || lockRoot.waitSeconds > 0
        repeat: true
        onTriggered: {
            lockRoot.tellTime();
            if (lockRoot.waitSeconds > 0) lockRoot.waitSeconds -= 1;
            beat.interval = lockRoot.waitSeconds > 0 ? 1000 : Theme.untilMinute();
        }
    }
    onWaitSecondsChanged: if (waitSeconds > 0) beat.interval = 1000
    function tellTime() {
        lockRoot.timeText = Qt.formatTime(new Date(), "HH:mm");
        lockRoot.dateText = Qt.formatDate(new Date(), "dddd d MMMM");
    }

    PhoneBackdrop {
        anchors.fill: parent
        timeText: Theme.phoneOsmund && !(DisplaySafeArea.low && lockRoot.pinOpen) ? lockRoot.timeText : ""
        dateText: Theme.phoneOsmund ? lockRoot.dateText : ""
    }
    Rectangle { visible: lockRoot.pinOpen && !Theme.phoneOsmund; anchors.fill: parent; color: Theme.alpha(Theme.c.bg, 0.5) }
    // iOS: the date over one bold line. Android: the date on the left, hours over minutes.
    Column {
        visible: Theme.phoneIos && !lockRoot.pinOpen
        id: iosClock
        width: parent.width
        y: DisplaySafeArea.beside(84, height, 24, lockRoot.height)
        spacing: -6
        Text { width: parent.width; horizontalAlignment: Text.AlignHCenter; text: lockRoot.dateText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: 22; font.weight: Font.DemiBold }
        Text { width: parent.width; horizontalAlignment: Text.AlignHCenter; text: lockRoot.timeText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: 118; font.weight: Font.Bold }
    }
    Text { visible: Theme.phoneAndroid && !lockRoot.pinOpen; x: 28; y: DisplaySafeArea.beside(72, height, 24, lockRoot.height); text: Qt.formatDate(new Date(), "ddd, d MMM") + (lockRoot.dateText === "" ? " " : ""); color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textXl }
    Column {
        visible: Theme.phoneAndroid && !lockRoot.pinOpen
        width: parent.width
        y: lockRoot.smallClock ? 104 : DisplaySafeArea.low ? 136 : DisplaySafeArea.beside(232, height, 160, lockRoot.height)
        spacing: lockRoot.smallClock ? -24 : DisplaySafeArea.low ? -34 : -60
        Repeater {
            model: 2
            delegate: Text {
                required property int index
                width: lockRoot.width
                horizontalAlignment: Text.AlignHCenter
                text: lockRoot.timeText.split(":")[index] || ""
                color: Theme.c.accent
                font.family: Theme.font
                font.pixelSize: lockRoot.smallClock ? 74 : DisplaySafeArea.low ? 100 : 190
                font.weight: Font.Medium
            }
        }
    }
    Row {
        visible: lockRoot.nextAlarm !== "" && !(DisplaySafeArea.low && lockRoot.pinOpen)
        anchors.horizontalCenter: parent.horizontalCenter
        y: DisplaySafeArea.beside(Theme.phoneIos ? iosClock.y + 178 : Theme.phoneAndroid ? 116 : 144, 24, 24, lockRoot.height)
        spacing: Theme.space2
        Glyph { anchors.verticalCenter: parent.verticalCenter; name: "bell"; size: Theme.icon; ink: Theme.c.fg }
        Text { anchors.verticalCenter: parent.verticalCenter; text: lockRoot.nextAlarm; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; Accessible.role: Accessible.StaticText; Accessible.name: "Next alarm " + text }
    }
    OsmundWordmark {
        visible: Theme.phoneOsmund && !DisplaySafeArea.low
        anchors.horizontalCenter: parent.horizontalCenter
        y: DisplaySafeArea.beside(52, 28, 0, lockRoot.height)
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
        y: DisplaySafeArea.beside(parent.height - height - (Theme.phoneOsmund ? 56 : 32), height, 0, parent.height)
        text: lockRoot.message !== "" ? lockRoot.message
            : lockRoot.fingerOn ? "Touch the sensor, or swipe up for your PIN"
            : Theme.phoneIos ? "Swipe up to open" : "Swipe up to unlock"
        color: Theme.c.fg
        font.family: Theme.font
        font.pixelSize: Theme.phoneOsmund ? Theme.textLg : Theme.text
    }
    // iOS: torch and camera in the corners. The camera still asks for the PIN first.
    PhoneRound { visible: Theme.phoneIos && !lockRoot.pinOpen; key: "lock-torch"; name: "Torch"; icon: "torch"; width: 60; x: 48; y: DisplaySafeArea.beside(parent.height - 132, 60, 0, parent.height); unlit: Theme.alpha(Theme.c.bg, 0.5); lit: "white"; on: lockRoot.torch; onPressed: lockRoot.flipTorch() }
    PhoneRound { visible: Theme.phoneIos && !lockRoot.pinOpen; key: "lock-camera"; name: "Camera"; icon: "camera"; width: 60; x: parent.width - 108; y: DisplaySafeArea.beside(parent.height - 132, 60, 0, parent.height); unlit: Theme.alpha(Theme.c.bg, 0.5); onPressed: { lockRoot.after = "camera"; lockRoot.pinOpen = true; } }
    Rectangle { visible: Theme.phoneGestures; anchors.horizontalCenter: parent.horizontalCenter; y: parent.height - 14; width: 150; height: 5; radius: 2.5; color: Theme.c.fg }

    // Android-style under-display optical fingerprint target positioned over the physical sensor
    FingerprintIcon {
        id: target
        objectName: "finger-target"
        readonly property real across: lockRoot.sensor ? lockRoot.width / lockRoot.sensor.w : 1
        readonly property real down: lockRoot.sensor ? lockRoot.height / lockRoot.sensor.h : 1
        function has(px, py) { return Math.hypot(px - x - sensorRadius, py - y - sensorRadius) <= sensorRadius * 1.25; }
        visible: lockRoot.fingerOn
        sensorRadius: lockRoot.sensor ? Math.round(lockRoot.sensor.r * across) : 34
        x: lockRoot.sensor ? Math.round(lockRoot.sensor.x * across) - sensorRadius : (lockRoot.width - width) / 2
        y: lockRoot.sensor ? Math.round(lockRoot.sensor.y * down) - sensorRadius : lockRoot.height - 200
        stateMode: lockRoot.fingerMatched ? "success"
            : lockRoot.fingerError ? "error"
            : (lockRoot.fingerTouching || targetTouch.pressed) ? "scanning"
            : "idle"
        hbmSpot: lockRoot.sensor !== null
        Accessible.role: Accessible.StaticText
        Accessible.name: "Fingerprint sensor"
        MouseArea {
            id: targetTouch
            anchors.fill: parent
            onPressed: {
                lockRoot.fingerError = false;
                lockRoot.haptic("tick");
            }
        }
    }

    Column {
        visible: lockRoot.pinOpen
        anchors.horizontalCenter: parent.horizontalCenter
        y: DisplaySafeArea.beside(parent.height - height - (DisplaySafeArea.low ? 24 : Theme.phoneIos ? 120 : 100), height, 24, parent.height)
        spacing: DisplaySafeArea.low ? 10 : 18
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
        FingerprintIndicator {
            visible: lockRoot.fingerOn && !DisplaySafeArea.low
            anchors.horizontalCenter: parent.horizontalCenter
            opticalSensor: true
            state: lockRoot.message === "Finger not recognised" ? "error" : "scanning"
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

    // Anyone can call for help without the PIN
    ObButton {
        visible: lockRoot.pinOpen && !lockRoot.helpOpen
        semanticId: "lock-emergency"
        x: DisplaySafeArea.low ? parent.width - width - 12 : Math.round((parent.width - width) / 2)
        y: DisplaySafeArea.low ? 8 : DisplaySafeArea.beside(parent.height - 76, height, 0, parent.height)
        width: 140
        height: 52
        kind: "ghost"
        text: "Emergency"
        onClicked: lockRoot.helpOpen = true
    }
    PhoneEmergency {
        visible: lockRoot.helpOpen
        anchors.fill: parent
        problem: lockRoot.callsProblem
        onCalled: number => { lockRoot.helpOpen = false; lockRoot.emergency(number); }
        onCloseRequested: lockRoot.helpOpen = false
    }
}
