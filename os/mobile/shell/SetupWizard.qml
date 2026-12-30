//@ pragma AppId uk.osmund.mobile.setup
// SPDX-License-Identifier: MIT
// OSmund Mobile first-time setup: welcome, Wi-Fi, name, PIN, appearance,
// fingerprint (when the phone has a reader Linux can use), finish.
// Shown once, before anyone can sign in. System changes go through
// /usr/lib/osmund/mobile-setup; this screen has no rights of its own.
import Quickshell
import Quickshell.Io
import QtQuick

ShellRoot {
    id: setup

    // OSMUND_SETUP_STEP opens one step, for screenshots and tests
    property int step: Number(Quickshell.env("OSMUND_SETUP_STEP") || 0)
    property string helper: Quickshell.env("OSMUND_SETUP_HELPER") || "/usr/lib/osmund/mobile-setup"
    property bool dark: true
    property var theme: dark
        ? ({ bg: "#040b1c", surface: "#0d1f42", fg: "#f8fafc", muted: "#a3b1c6", accent: "#c8102e", border: "#1e3e82" })
        : ({ bg: "#f7f5f0", surface: "#e6e1d5", fg: "#0d1b2a", muted: "#4b5b6b", accent: "#c8102e", border: "#d8d2c5" })

    property var networks: []
    property string ssid: ""
    property bool ssidSecure: false
    property string wifiPassword: ""
    property bool wifiJoined: false
    property string fullName: ""
    property string pin: ""
    property string firstPin: ""
    property bool busy: false
    property string message: ""
    property bool hasReader: false
    property int touches: 0
    property bool fingerDone: false

    readonly property bool typing: step === 2 || (step === 1 && ssid !== "" && ssidSecure && !wifiJoined)
    readonly property string heading: ["Welcome to OSmund", ssid !== "" && !wifiJoined ? ssid : "Connect to Wi-Fi",
        "What's your name?", firstPin === "" ? "Choose a PIN" : "Enter it again", "Pick a look",
        fingerDone ? "Fingerprint added" : "Add your fingerprint", "You're ready"][step]
    readonly property string blurb: ["Your phone, running real Linux. This takes about two minutes.",
        wifiJoined ? "Connected to " + ssid + "." : ssid !== "" ? "Enter the Wi-Fi password." : "Needed for updates and apps. You can skip it and connect later.",
        "It's used on this phone only. No account is needed.",
        firstPin === "" ? "4 to 16 digits. It unlocks the phone, and 6 or more is safer." : "So we know it's the one you meant.",
        "Choose dark or light.",
        fingerDone ? "You can use it from the second unlock. The first one after a restart needs your PIN."
            : "Touch the reader with your right index finger, lift, and repeat until it's done.",
        "Finish to go to the lock screen."][step]

    function go(n) { message = ""; step = n; if (n === 1 && !wifiJoined) scan(); }
    function ask(what, body) {
        busy = true;
        message = "";
        backend.what = what;
        backend.stdinText = JSON.stringify(body);
        backend.running = true;
    }
    function scan() { if (!busy) ask("wifi-list", {}); }

    function next() {
        if (busy) return;
        if (step === 0) go(1);
        else if (step === 1) {
            if (wifiJoined || ssid === "") go(2);
            else ask("wifi-connect", { ssid: ssid, password: wifiPassword });
        } else if (step === 2) {
            if (fullName.trim() === "") message = "Enter a name to continue";
            else go(3);
        } else if (step === 3) {
            if (pin.length < 4) message = "Use at least 4 digits";
            else if (firstPin === "") { firstPin = pin; pin = ""; message = ""; }
            else if (pin !== firstPin) { firstPin = ""; pin = ""; message = "Those didn't match. Choose a PIN again."; }
            else go(4);
        } else if (step === 4) {
            ask("create", { name: fullName.trim(), pin: firstPin, theme: dark ? "dark" : "light", timezone: "Europe/London" });
        } else if (step === 5) { enroll.running = false; go(6); }
        else ask("finish", {});
    }
    function back() {
        if (busy) return;
        if (step === 1 && ssid !== "" && !wifiJoined) { ssid = ""; wifiPassword = ""; message = ""; }
        else if (step === 3 && firstPin !== "") { firstPin = ""; pin = ""; message = ""; }
        else if (step >= 4) { enroll.running = false; firstPin = ""; pin = ""; go(3); }
        else if (step > 0) go(step - 1);
    }
    function typed(t) {
        message = "";
        if (step === 1) wifiPassword = (wifiPassword + t).slice(0, 64);
        else if (step === 2) fullName = (fullName + t).slice(0, 60);
    }
    function erase() {
        if (step === 1) wifiPassword = wifiPassword.slice(0, -1);
        else if (step === 2) fullName = fullName.slice(0, -1);
    }
    function answered(raw) {
        busy = false;
        backend.stdinText = "";
        let r = { ok: false, error: "Something went wrong. Try again." };
        try { r = JSON.parse(raw); } catch (e) {}
        if (!r.ok) {
            message = r.error;
            // A PIN the phone refused has to be chosen again
            if (backend.what === "create") { firstPin = ""; pin = ""; step = 3; }
            return;
        }
        if (backend.what === "wifi-list") networks = r.networks;
        else if (backend.what === "wifi-connect") { wifiJoined = true; wifiPassword = ""; go(2); }
        else if (backend.what === "create") {
            hasReader = r.fingerprint === true;
            go(hasReader ? 5 : 6);
            if (hasReader && !fingerDone) { touches = 0; enroll.running = true; }
        }
    }

    Process {
        id: backend
        property string what: ""
        property string stdinText: ""
        command: ["sudo", "-n", setup.helper, what]
        stdout: StdioCollector { id: reply }
        onExited: (code, status) => setup.answered(reply.text)
    }

    Process {
        id: enroll
        command: ["sudo", "-n", setup.helper, "fingerprint"]
        stdout: SplitParser {
            onRead: line => {
                if (line.indexOf("enroll-completed") >= 0) { setup.fingerDone = true; setup.message = ""; }
                else if (line.indexOf("enroll-stage-passed") >= 0) { setup.touches += 1; setup.message = ""; }
                else if (line.indexOf("enroll-duplicate") >= 0) setup.message = "That finger is already added";
                else if (line.indexOf("enroll-") >= 0) setup.message = "Didn't catch that. Touch the reader again.";
            }
        }
        onExited: (code, status) => {
            if (setup.step === 5 && !setup.fingerDone) setup.message = "The fingerprint wasn't added. Skip to carry on with your PIN.";
        }
    }

    PanelWindow {
        anchors { top: true; bottom: true; left: true; right: true }
        exclusionMode: ExclusionMode.Ignore
        color: setup.theme.bg

        Item {
            id: page
            objectName: "phone-setup"
            anchors.fill: parent

            Rectangle { anchors.fill: parent; color: setup.theme.bg }

            // Progress
            Row {
                anchors.top: parent.top
                anchors.topMargin: 56
                anchors.left: parent.left
                anchors.leftMargin: 28
                spacing: 6
                Repeater {
                    model: setup.hasReader ? 7 : 6
                    delegate: Rectangle {
                        required property int index
                        readonly property int at: setup.step === 6 && !setup.hasReader ? 5 : setup.step
                        width: index === at ? 26 : 8
                        height: 8
                        radius: 4
                        color: index <= at ? setup.theme.accent : setup.theme.surface
                    }
                }
            }

            Column {
                id: head
                anchors.top: parent.top
                anchors.topMargin: setup.step === 0 ? 250 : 96
                anchors.left: parent.left
                anchors.leftMargin: 28
                width: parent.width - 56
                spacing: 12

                Image {
                    visible: setup.step === 0
                    source: setup.dark ? "/usr/share/osmund/brand/svg/osmund-logo-dark.svg" : "/usr/share/osmund/brand/svg/osmund-logo-light.svg"
                    width: setup.step === 0 ? 96 : 0
                    height: setup.step === 0 ? 96 : 0
                    fillMode: Image.PreserveAspectFit
                }
                Text {
                    text: setup.heading
                    width: parent.width
                    color: setup.theme.fg
                    font.family: "Inter"
                    font.pixelSize: 32
                    font.weight: Font.DemiBold
                    elide: Text.ElideRight
                }
                Text {
                    text: setup.blurb
                    width: parent.width
                    color: setup.theme.muted
                    font.family: "Inter"
                    font.pixelSize: 16
                    wrapMode: Text.WordWrap
                }
                Text {
                    text: setup.busy ? "One moment" : setup.message
                    width: parent.width
                    color: setup.theme.fg
                    font.family: "Inter"
                    font.pixelSize: 15
                    font.weight: Font.DemiBold
                    wrapMode: Text.WordWrap
                }
            }

            // Wi-Fi networks
            Column {
                visible: setup.step === 1 && setup.ssid === ""
                anchors.top: head.bottom
                anchors.topMargin: 16
                anchors.left: parent.left
                anchors.leftMargin: 20
                width: parent.width - 40
                spacing: 8
                Repeater {
                    model: setup.networks.slice(0, 8)
                    delegate: Rectangle {
                        required property var modelData
                        width: parent.width
                        height: 58
                        radius: 16
                        color: setup.theme.surface
                        Text {
                            anchors.left: parent.left
                            anchors.leftMargin: 18
                            anchors.verticalCenter: parent.verticalCenter
                            text: modelData.ssid
                            color: setup.theme.fg
                            font.family: "Inter"
                            font.pixelSize: 17
                        }
                        Text {
                            anchors.right: parent.right
                            anchors.rightMargin: 18
                            anchors.verticalCenter: parent.verticalCenter
                            text: (modelData.secure ? "Locked  " : "Open  ") + modelData.signal + "%"
                            color: setup.theme.muted
                            font.family: "Inter"
                            font.pixelSize: 13
                        }
                        MouseArea {
                            anchors.fill: parent
                            onClicked: { setup.ssid = modelData.ssid; setup.ssidSecure = modelData.secure; setup.message = ""; }
                        }
                    }
                }
            }

            // Text being typed: Wi-Fi password or name
            Rectangle {
                visible: setup.typing
                anchors.top: head.bottom
                anchors.topMargin: 20
                anchors.left: parent.left
                anchors.leftMargin: 28
                width: parent.width - 56
                height: 60
                radius: 16
                color: setup.theme.surface
                border.width: 2
                border.color: setup.theme.accent
                Text {
                    anchors.left: parent.left
                    anchors.leftMargin: 18
                    anchors.verticalCenter: parent.verticalCenter
                    text: (setup.step === 1 ? setup.wifiPassword : setup.fullName) + "|"
                    color: setup.theme.fg
                    font.family: "Inter"
                    font.pixelSize: 19
                }
            }

            // PIN
            Column {
                visible: setup.step === 3
                anchors.horizontalCenter: parent.horizontalCenter
                anchors.bottom: parent.bottom
                anchors.bottomMargin: 128
                spacing: 26
                Row {
                    anchors.horizontalCenter: parent.horizontalCenter
                    spacing: 12
                    Repeater {
                        model: Math.max(4, setup.pin.length)
                        delegate: Rectangle {
                            required property int index
                            width: 14
                            height: 14
                            radius: 7
                            color: index < setup.pin.length ? setup.theme.fg : "transparent"
                            border.width: 1.5
                            border.color: index < setup.pin.length ? setup.theme.fg : setup.theme.muted
                        }
                    }
                }
                PinPad {
                    anchors.horizontalCenter: parent.horizontalCenter
                    theme: setup.theme
                    dark: setup.dark
                    busy: setup.busy
                    onDigit: value => { if (setup.pin.length < 16) setup.pin += value; setup.message = ""; }
                    onBackspace: setup.pin = setup.pin.slice(0, -1)
                    onAccepted: setup.next()
                }
            }

            // Fingerprint
            Rectangle {
                visible: setup.step === 5
                anchors.centerIn: parent
                width: 190
                height: 190
                radius: 95
                color: setup.fingerDone ? setup.theme.accent : setup.theme.surface
                border.width: 3
                border.color: setup.theme.accent
                Text {
                    anchors.centerIn: parent
                    text: setup.fingerDone ? "Done" : setup.touches === 0 ? "Touch" : String(setup.touches)
                    color: setup.fingerDone ? "#ffffff" : setup.theme.fg
                    font.family: "Inter"
                    font.pixelSize: 34
                    font.weight: Font.DemiBold
                }
            }

            // Dark or light
            Row {
                visible: setup.step === 4
                anchors.top: head.bottom
                anchors.topMargin: 28
                anchors.horizontalCenter: parent.horizontalCenter
                spacing: 18
                Repeater {
                    model: [{ name: "Dark", dark: true, bg: "#040b1c", fg: "#f8fafc" }, { name: "Light", dark: false, bg: "#f7f5f0", fg: "#0d1b2a" }]
                    delegate: Rectangle {
                        required property var modelData
                        width: 168
                        height: 290
                        radius: 26
                        color: modelData.bg
                        border.width: modelData.dark === setup.dark ? 4 : 1
                        border.color: modelData.dark === setup.dark ? setup.theme.accent : setup.theme.muted
                        Text {
                            anchors.centerIn: parent
                            text: modelData.name
                            color: modelData.fg
                            font.family: "Inter"
                            font.pixelSize: 20
                            font.weight: Font.DemiBold
                        }
                        MouseArea { anchors.fill: parent; onClicked: setup.dark = modelData.dark }
                    }
                }
            }

            VirtualKeyboard {
                id: keyboard
                visible: setup.typing
                anchors.bottom: parent.bottom
                anchors.bottomMargin: 112
                anchors.left: parent.left
                anchors.leftMargin: 6
                width: parent.width - 12
                height: 262
                theme: setup.theme
                dark: setup.dark
                liquidGlass: false
                onKeyPressed: text => { setup.typed(text); keyboard.shifted = false; }
                onBackspacePressed: setup.erase()
                onEnterPressed: setup.next()
            }

            // Back and Next
            Rectangle {
                visible: setup.step > 0
                anchors.left: parent.left
                anchors.leftMargin: 24
                anchors.bottom: parent.bottom
                anchors.bottomMargin: 36
                width: 120
                height: 56
                radius: 28
                color: setup.theme.surface
                Text { anchors.centerIn: parent; text: "Back"; color: setup.theme.fg; font.family: "Inter"; font.pixelSize: 17 }
                MouseArea { anchors.fill: parent; onClicked: setup.back() }
            }
            Rectangle {
                anchors.right: parent.right
                anchors.rightMargin: 24
                anchors.bottom: parent.bottom
                anchors.bottomMargin: 36
                width: setup.step === 0 ? page.width - 48 : 160
                height: 56
                radius: 28
                opacity: setup.busy ? 0.5 : 1.0
                color: setup.theme.accent
                Text {
                    anchors.centerIn: parent
                    text: setup.step === 0 ? "Start" : setup.step === 6 ? "Finish"
                        : setup.step === 5 && !setup.fingerDone ? "Skip"
                        : setup.step === 1 && setup.ssid === "" ? "Skip" : setup.step === 1 && !setup.wifiJoined ? "Connect" : "Next"
                    color: "#ffffff"
                    font.family: "Inter"
                    font.pixelSize: 17
                    font.weight: Font.DemiBold
                }
                MouseArea { anchors.fill: parent; onClicked: setup.next() }
            }
        }
    }
}
