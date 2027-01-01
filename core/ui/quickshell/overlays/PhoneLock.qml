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
    property bool pinNeeded: true
    property bool pinOpen: false
    property bool lockdownActive: false
    property int fingerFails: 0
    property string fingerSeen: ""
    readonly property bool fingerOn: visible && !pinNeeded && !lockdownActive && fingerFails < 5 && fingerReady
    property bool fingerReady: false
    property string nextAlarm: ""      // when it rings, or nothing

    property string after: ""          // an app asked for here, opened once the phone is unlocked
    property bool torch: false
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
        fingerCheck.running = false;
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
        if (!visible || pinNeeded) return;
        if (matched) { open(); return; }
        if (result === "verify-no-match") { fingerFails += 1; message = "Finger not recognised"; }
        else fingerReady = false;
        if (fingerOn) fingerRetry.restart();
    }
    onVisibleChanged: { lockRoot.helpOpen = false; if (visible) lockRoot.tellTime(); if (visible && !pinNeeded) readerCheck.running = true; }

    Process {
        id: readerCheck
        command: ["fprintd-list", Quickshell.env("USER")]
        stdout: StdioCollector { id: readerList }
        // "#0: right-index-finger" is printed only for a finger that is enrolled
        onExited: (code, status) => {
            lockRoot.fingerReady = code === 0 && readerList.text.indexOf("#0:") >= 0;
            if (lockRoot.fingerOn) fingerCheck.running = true;
        }
    }
    Process {
        id: fingerCheck
        command: ["fprintd-verify", Quickshell.env("USER")]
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
        if (code === 0) { fingerCheck.running = false; open(); return; }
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
        y: DisplaySafeArea.low ? 136 : DisplaySafeArea.beside(232, height, 160, lockRoot.height)
        spacing: DisplaySafeArea.low ? -34 : -60
        Repeater {
            model: 2
            delegate: Text {
                required property int index
                width: lockRoot.width
                horizontalAlignment: Text.AlignHCenter
                text: lockRoot.timeText.split(":")[index] || ""
                color: Theme.c.accent
                font.family: Theme.font
                font.pixelSize: DisplaySafeArea.low ? 100 : 190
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
        onPressed: m => { from = m.y; }
        onReleased: m => { if (from - m.y > 72) lockRoot.pinOpen = true; }
        onClicked: lockRoot.pinOpen = true
    }

    Text {
        visible: !lockRoot.pinOpen
        anchors.horizontalCenter: parent.horizontalCenter
        y: DisplaySafeArea.beside(parent.height - height - (Theme.phoneOsmund ? 56 : 32), height, 0, parent.height)
        text: Theme.phoneIos ? "Swipe up to open" : "Swipe up to unlock"
        color: Theme.c.fg
        font.family: Theme.font
        font.pixelSize: Theme.phoneOsmund ? Theme.textLg : Theme.text
    }
    // iOS: torch and camera in the corners. The camera still asks for the PIN first.
    PhoneRound { visible: Theme.phoneIos && !lockRoot.pinOpen; key: "lock-torch"; name: "Torch"; icon: "torch"; width: 60; x: 48; y: DisplaySafeArea.beside(parent.height - 132, 60, 0, parent.height); unlit: Theme.alpha(Theme.c.bg, 0.5); lit: "white"; on: lockRoot.torch; onPressed: lockRoot.flipTorch() }
    PhoneRound { visible: Theme.phoneIos && !lockRoot.pinOpen; key: "lock-camera"; name: "Camera"; icon: "camera"; width: 60; x: parent.width - 108; y: DisplaySafeArea.beside(parent.height - 132, 60, 0, parent.height); unlit: Theme.alpha(Theme.c.bg, 0.5); onPressed: { lockRoot.after = "camera"; lockRoot.pinOpen = true; } }
    Rectangle { visible: Theme.phoneGestures; anchors.horizontalCenter: parent.horizontalCenter; y: parent.height - 14; width: 150; height: 5; radius: 2.5; color: Theme.c.fg }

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
                : lockRoot.pinNeeded ? "Enter your PIN after restart"
                : lockRoot.fingerOn ? "Touch the fingerprint sensor or enter your PIN" : "Enter your PIN"
            color: Theme.c.fg
            font.family: Theme.font
            font.pixelSize: Theme.textLg
            font.weight: lockRoot.message !== "" || lockRoot.waitSeconds > 0 || lockRoot.lockdownActive ? Font.DemiBold : Font.Normal
        }
        Rectangle {
            visible: lockRoot.fingerOn && !DisplaySafeArea.low
            anchors.horizontalCenter: parent.horizontalCenter
            width: 64
            height: 64
            radius: 32
            color: Theme.alpha(Theme.c.accent, Theme.selectedAlpha)
            border.width: 2
            border.color: Theme.c.accent
            Glyph {
                anchors.centerIn: parent
                name: "finger"
                size: 34
                ink: Theme.c.fg
            }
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
