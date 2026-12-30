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

    // Fingerprint. As on other phones, the first unlock after a start needs the PIN,
    // and so does unlocking after five fingers that didn't match.
    property bool pinNeeded: true
    property int fingerFails: 0
    property string fingerSeen: ""
    readonly property bool fingerOn: visible && !pinNeeded && fingerFails < 5 && fingerReady
    property bool fingerReady: false

    signal unlocked()

    function open() {
        failedAttempts = 0;
        fingerFails = 0;
        pinNeeded = false;
        pin = "";
        message = "";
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
    onVisibleChanged: if (visible && !pinNeeded) readerCheck.running = true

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
        y: 26
        size: 26
    }

    Column {
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 44
        spacing: 20
        Text {
            anchors.horizontalCenter: parent.horizontalCenter
            text: lockRoot.waitSeconds > 0 ? "Try again in " + lockRoot.waitSeconds + " s"
                : lockRoot.checking ? "Checking" : lockRoot.message !== "" ? lockRoot.message
                : lockRoot.fingerOn ? "Touch the reader or enter your PIN" : "Enter your PIN"
            color: Theme.c.fg
            font.family: Theme.font
            font.pixelSize: Theme.text
            font.weight: lockRoot.message !== "" || lockRoot.waitSeconds > 0 ? Font.DemiBold : Font.Normal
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
