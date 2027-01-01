import Quickshell
import Quickshell.Io
import QtQuick
import qs.controls
import qs.theme

// First-time setup on a phone: welcome, Wi-Fi, name, PIN, look, fingerprint (when the phone
// has a reader Linux can use), finish. System changes go through /usr/lib/osmund/mobile-setup;
// this screen has no rights of its own.
Item {
    id: setup
    objectName: "phone-setup"
    Accessible.role: Accessible.Pane
    Accessible.name: "OSmund setup"

    // OSMUND_SETUP_STEP opens one step, for screenshots and tests
    property int step: Number(Quickshell.env("OSMUND_SETUP_STEP") || 0)
    property string helper: Quickshell.env("OSMUND_SETUP_HELPER") || "/usr/lib/osmund/mobile-setup"

    property var networks: []
    property bool scanned: false
    property string ssid: ""
    property bool ssidSecure: false
    property string wifiPassword: ""
    property bool showPassword: false
    property bool wifiJoined: false
    property string fullName: ""
    property string selectedLang: "English (United Kingdom)"
    property string selectedLocale: "en_GB.UTF-8"
    property bool langPickerOpen: false
    readonly property var languages: [
        { label: "English (United Kingdom)", locale: "en_GB.UTF-8" },
        { label: "English (United States)", locale: "en_US.UTF-8" },
        { label: "Cymraeg (Welsh)", locale: "cy_GB.UTF-8" },
        { label: "Gàidhlig (Scottish Gaelic)", locale: "gd_GB.UTF-8" },
        { label: "Français", locale: "fr_FR.UTF-8" },
        { label: "Deutsch", locale: "de_DE.UTF-8" },
        { label: "Español", locale: "es_ES.UTF-8" },
        { label: "Italiano", locale: "it_IT.UTF-8" },
        { label: "Português", locale: "pt_PT.UTF-8" },
        { label: "Nederlands", locale: "nl_NL.UTF-8" },
        { label: "Polski", locale: "pl_PL.UTF-8" },
        { label: "Svenska", locale: "sv_SE.UTF-8" },
        { label: "日本語", locale: "ja_JP.UTF-8" },
        { label: "한국어", locale: "ko_KR.UTF-8" },
        { label: "العربية", locale: "ar_SA.UTF-8" },
        { label: "中文 (简体)", locale: "zh_CN.UTF-8" }
    ]
    property string pin: ""
    property string firstPin: ""
    property bool busy: false
    property string message: ""
    property bool hasReader: false
    property int touches: 0
    property bool fingerDone: false
    property bool fingerError: false

    // Safe area: the same insets Hyprland reserves (curved edges, camera, gesture bar)
    readonly property int padL: 24 + Number(Quickshell.env("OSMUND_SAFE_AREA_LEFT_DP") || 0)
    readonly property int padR: 24 + Number(Quickshell.env("OSMUND_SAFE_AREA_RIGHT_DP") || 0)
    readonly property int padT: 16 + Number(Quickshell.env("OSMUND_SAFE_AREA_TOP_DP") || 28)
    readonly property int padB: 20 + Number(Quickshell.env("OSMUND_SAFE_AREA_BOTTOM_DP") || 16)
    readonly property int innerW: width - padL - padR

    readonly property bool landscape: width > height
    readonly property bool splash: step === 0 || step === 6
    readonly property bool typing: step === 2 || (step === 1 && ssid !== "" && ssidSecure && !wifiJoined)
    readonly property int steps: hasReader ? 5 : 4               // between welcome and finish
    readonly property string heading: ["Welcome to OSmund", ssid !== "" && !wifiJoined ? ssid : "Connect to Wi-Fi",
        "What's your name?", firstPin === "" ? "Choose a PIN" : "Enter it again", "Pick a look",
        fingerDone ? "Fingerprint added" : "Add your fingerprint", fullName.trim() !== "" ? "You're ready, " + fullName.trim().split(" ")[0] : "You're ready"][step]
    readonly property string blurb: ["Private, fast, and made in Britain. Setup takes about two minutes.",
        wifiJoined ? "Connected to " + ssid + "." : ssid !== "" ? (ssidSecure ? "Enter the Wi-Fi password." : "This network has no password.") : "Needed for updates and apps. You can skip it and connect later.",
        "It's used on this phone only. No account is needed.",
        firstPin === "" ? "4 to 16 digits. It unlocks the phone, and 6 or more is safer." : "So we know it's the one you meant.",
        "The same two looks as OSmund on a computer. You can switch at any time.",
        fingerDone ? "You can use it from the second unlock. The first one after a restart needs your PIN."
            : "Touch the reader with your right index finger, lift, and repeat until it's done.",
        "Next is the lock screen. Unlock it with your PIN."][step]

    Component.onCompleted: if (step === 1) scan()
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
            ask("create", { name: fullName.trim(), pin: firstPin, theme: Theme.dark ? "dark" : "light", timezone: "Europe/London", locale: selectedLocale });
        } else if (step === 5) {
            if (!fingerDone && !fingerError) {
                message = "Enrol your fingerprint first (required when a sensor is present)";
                return;
            }
            enroll.running = false;
            go(6);
        }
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
        typedLine.insert(t);
    }
    function erase() {
        typedLine.erase();
    }
    function answered(raw) {
        busy = false;
        backend.stdinText = "";
        let r = { ok: false, error: "Something went wrong. Try again." };
        try { r = JSON.parse(raw); } catch (e) {}
        if (backend.what === "wifi-list") scanned = true;
        if (!r.ok) {
            message = r.error;
            // A PIN the phone refused has to be chosen again
            if (backend.what === "create") { firstPin = ""; pin = ""; step = 3; }
            return;
        }
        if (backend.what === "wifi-list") networks = r.networks;
        else if (backend.what === "wifi-connect" || backend.what === "wifi-qr") {
            if (r.ssid) ssid = r.ssid;
            wifiJoined = true;
            wifiPassword = "";
            go(2);
        }
        else if (backend.what === "create") {
            hasReader = r.fingerprint === true;
            go(hasReader ? 5 : 6);
            if (hasReader && !fingerDone) { touches = 0; enroll.running = true; }
        }
        else if (backend.what === "finish") {
            message = "Setup is finished";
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
            if (setup.step === 5 && !setup.fingerDone) {
                setup.fingerError = true;
                setup.message = "The fingerprint reader returned an error. You may retry or continue with your PIN.";
            }
        }
    }

    Rectangle { anchors.fill: parent; color: Theme.c.bg }
    PhoneBackdrop { id: backdrop; anchors.fill: parent; visible: setup.splash }

    // The mark on every step, and how far along
    OsmundWordmark { id: brand; visible: !setup.splash; x: setup.padL; y: setup.padT; size: 26 }
    Text {
        visible: !setup.splash
        anchors.right: parent.right
        anchors.rightMargin: setup.padR
        anchors.verticalCenter: brand.verticalCenter
        text: setup.step + " of " + setup.steps
        color: Theme.c.muted
        font.family: Theme.mono
        font.pixelSize: Theme.textSm
    }
    Rectangle {
        visible: !setup.splash
        x: setup.padL
        y: brand.y + brand.height + 18
        width: setup.innerW
        height: 3
        radius: 1.5
        color: Theme.c.border
        Rectangle {
            width: parent.width * Math.min(1, setup.step / setup.steps)
            height: 3
            radius: 1.5
            color: Theme.c.accent
            Behavior on width { NumberAnimation { duration: Theme.normal; easing.type: Theme.easing } }
        }
    }

    Column {
        id: head
        x: setup.padL
        y: setup.splash
            ? (setup.landscape ? Math.round(setup.height * 0.14) : Math.round(setup.height * 0.47))
            : brand.y + brand.height + (setup.landscape ? 20 : 44)
        width: setup.innerW
        spacing: setup.splash ? 14 : 10
        Text {
            width: parent.width
            horizontalAlignment: setup.splash ? Text.AlignHCenter : Text.AlignLeft
            text: setup.heading
            color: Theme.c.fg
            font.family: Theme.font
            font.pixelSize: setup.splash ? 36 : 30
            font.weight: Font.Bold
            wrapMode: Text.WordWrap
            maximumLineCount: 2
            elide: Text.ElideRight
            Accessible.role: Accessible.Heading
            Accessible.name: text
        }
        Text {
            width: parent.width
            horizontalAlignment: setup.splash ? Text.AlignHCenter : Text.AlignLeft
            text: setup.blurb
            color: Theme.c.muted
            font.family: Theme.font
            font.pixelSize: Theme.text
            lineHeight: 1.25
            wrapMode: Text.WordWrap
        }
        Text {
            visible: text !== ""
            width: parent.width
            text: setup.busy ? (setup.step === 1 && setup.ssid === "" ? "Looking for networks" : "One moment") : setup.message
            color: setup.busy ? Theme.c.muted : Theme.c.fg
            font.family: Theme.font
            font.pixelSize: Theme.text
            font.weight: Font.DemiBold
            wrapMode: Text.WordWrap
        }
    }

    // Wi-Fi networks
    Rectangle {
        id: wifiCard
        visible: setup.step === 1 && setup.ssid === "" && setup.networks.length > 0
        x: setup.padL - 8
        anchors.top: head.bottom
        anchors.topMargin: 20
        width: setup.innerW + 16
        height: wifiList.height
        radius: Theme.radiusLg
        color: Theme.c.surface
        border.width: 1
        border.color: Theme.c.border
        Column {
            id: wifiList
            width: parent.width
            Repeater {
                model: setup.networks.slice(0, 9)
                delegate: Item {
                    id: net
                    required property var modelData
                    required property int index
                    objectName: "wifi-" + index
                    Accessible.role: Accessible.Button
                    Accessible.name: modelData.ssid + (modelData.secure ? ", needs a password" : ", open")
                    Accessible.onPressAction: net.pick()
                    function pick() { setup.ssid = modelData.ssid; setup.ssidSecure = modelData.secure; setup.message = ""; }
                    width: parent.width
                    height: 58
                    Rectangle {
                        anchors.fill: parent
                        anchors.margins: 4
                        radius: Theme.radius
                        color: netMa.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : "transparent"
                    }
                    Rectangle { visible: net.index > 0; x: 54; width: parent.width - 54; height: 1; color: Theme.c.border }
                    Glyph {
                        x: 18
                        anchors.verticalCenter: parent.verticalCenter
                        name: "wifi"
                        size: 22
                        opacity: net.modelData.signal < 40 ? 0.5 : 1
                    }
                    Text {
                        x: 54
                        width: parent.width - 54 - 76
                        anchors.verticalCenter: parent.verticalCenter
                        text: net.modelData.ssid
                        color: Theme.c.fg
                        font.family: Theme.font
                        font.pixelSize: 17
                        elide: Text.ElideRight
                    }
                    Glyph { visible: net.modelData.secure; anchors.right: parent.right; anchors.rightMargin: 44; anchors.verticalCenter: parent.verticalCenter; name: "lock"; size: 17; ink: Theme.c.muted }
                    Glyph { anchors.right: parent.right; anchors.rightMargin: 16; anchors.verticalCenter: parent.verticalCenter; name: "next"; size: 17; ink: Theme.c.muted }
                    MouseArea { id: netMa; anchors.fill: parent; onClicked: net.pick() }
                }
            }
        }
    }
    Row {
        visible: setup.step === 1 && setup.ssid === "" && !setup.busy && setup.scanned
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.top: wifiCard.visible ? wifiCard.bottom : head.bottom
        anchors.topMargin: 16
        spacing: 12
        ObButton {
            kind: "ghost"
            text: setup.networks.length ? "Look again" : "No networks found. Look again"
            onClicked: setup.scan()
        }
        ObButton {
            objectName: "wifi-qr-scan"
            kind: "secondary"
            text: "Scan Wi-Fi QR"
            onClicked: setup.ask("wifi-qr", { camera: true })
        }
    }

    // Text being typed: Wi-Fi password or name
    Rectangle {
        visible: setup.typing
        x: setup.padL
        anchors.top: head.bottom
        anchors.topMargin: 22
        width: setup.innerW
        height: 58
        radius: Theme.radiusLg
        color: Theme.c.surface
        border.width: Theme.focusWidth
        border.color: Theme.c.accent
        Glyph { x: 16; anchors.verticalCenter: parent.verticalCenter; name: setup.step === 1 ? "lock" : "user"; size: 20; ink: Theme.c.muted }
        EditLine {
            id: typedLine
            x: 48
            width: parent.width - 48 - (setup.step === 1 ? 58 : 12)
            height: parent.height
            size: 19
            limit: setup.step === 1 ? 64 : 60
            hidden: setup.step === 1 && !setup.showPassword
            onEdited: { if (setup.step === 1) setup.wifiPassword = text; else setup.fullName = text; }
        }
        // Each box opens with what was typed in it before
        readonly property string which: setup.typing ? setup.step + setup.ssid : ""
        onWhichChanged: { typedLine.text = setup.step === 1 ? setup.wifiPassword : setup.fullName; typedLine.cursor = typedLine.text.length; }
        Item {
            visible: setup.step === 1
            objectName: "show-password"
            Accessible.role: Accessible.CheckBox
            Accessible.name: "Show password"
            Accessible.checked: setup.showPassword
            anchors.right: parent.right
            width: 58
            height: parent.height
            Glyph { anchors.centerIn: parent; name: "eye"; size: 22; ink: setup.showPassword ? Theme.c.accent : Theme.c.muted }
            MouseArea { anchors.fill: parent; onClicked: setup.showPassword = !setup.showPassword }
        }
    }

    PinPad {
        visible: setup.step === 3
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: buttons.top
        anchors.bottomMargin: 36
        entered: setup.pin.length
        busy: setup.busy
        onDigit: value => { if (setup.pin.length < 16) setup.pin += value; setup.message = ""; }
        onBackspace: setup.pin = setup.pin.slice(0, -1)
        onAccepted: setup.next()
    }

    // The two looks, shown with their own wallpaper
    Row {
        visible: setup.step === 4
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.top: head.bottom
        anchors.topMargin: 28
        spacing: 16
        Repeater {
            model: [
                { dark: true, name: "Admiralty", kind: "Dark", colors: Theme.admiralty, wall: "osmund-admiralty-phone.png" },
                { dark: false, name: "White Cliffs", kind: "Light", colors: Theme.doverChalk, wall: "osmund-dover-chalk-phone.png" }
            ]
            delegate: Rectangle {
                id: look
                required property var modelData
                readonly property bool on: modelData.dark === Theme.dark
                objectName: "look-" + modelData.kind.toLowerCase()
                Accessible.role: Accessible.RadioButton
                Accessible.name: modelData.name + ", " + modelData.kind.toLowerCase()
                Accessible.checked: on
                Accessible.onPressAction: Theme.setLook(modelData.dark)
                width: Math.floor((setup.width - 64) / 2)
                height: preview.height + 84
                radius: Theme.radiusLg
                color: on ? Theme.alpha(Theme.c.accent, Theme.selectedAlpha) : Theme.c.surface
                border.width: on ? 2 : 1
                border.color: on ? Theme.c.accent : Theme.c.border
                Image {
                    id: preview
                    x: 10
                    y: 10
                    width: parent.width - 20
                    height: Math.round(width * 2.05)
                    source: "file://" + Theme.brandDir + "/wallpapers/" + look.modelData.wall
                    sourceSize.width: 400
                    fillMode: Image.PreserveAspectCrop
                    // a small dock, so it reads as a screen
                    Rectangle {
                        anchors.horizontalCenter: parent.horizontalCenter
                        anchors.bottom: parent.bottom
                        anchors.bottomMargin: 10
                        width: 118; height: 26; radius: Theme.radiusSm
                        color: look.modelData.colors.bg
                        border.width: 1
                        border.color: look.modelData.colors.border
                        Row {
                            anchors.centerIn: parent
                            spacing: 13
                            OsmundMark { size: 13; ink: look.modelData.colors.fg; anchors.verticalCenter: parent.verticalCenter }
                            Repeater {
                                model: 3
                                Rectangle { width: 9; height: 9; radius: 3; color: "transparent"; border.width: 1; border.color: look.modelData.colors.muted; anchors.verticalCenter: parent.verticalCenter }
                            }
                        }
                    }
                }
                Column {
                    x: 14
                    anchors.top: preview.bottom
                    anchors.topMargin: 12
                    spacing: 2
                    Text { text: look.modelData.name; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold }
                    Text { text: look.modelData.kind; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
                }
                Rectangle {
                    anchors.right: parent.right
                    anchors.rightMargin: 14
                    anchors.bottom: parent.bottom
                    anchors.bottomMargin: 26
                    width: 22; height: 22; radius: 11
                    color: "transparent"
                    border.width: 2
                    border.color: look.on ? Theme.c.accent : Theme.c.muted
                    Rectangle { visible: look.on; anchors.centerIn: parent; width: 10; height: 10; radius: 5; color: Theme.c.accent }
                }
                MouseArea { anchors.fill: parent; onClicked: Theme.setLook(look.modelData.dark) }
            }
        }
    }

    Rectangle {
        visible: setup.step === 5
        anchors.centerIn: parent
        anchors.verticalCenterOffset: 40
        width: 200
        height: 200
        radius: 100
        color: setup.fingerDone ? Theme.c.accent : Theme.alpha(Theme.c.accent, Theme.selectedAlpha)
        border.width: 2
        border.color: Theme.c.accent
        Glyph {
            anchors.centerIn: parent
            name: setup.fingerDone ? "check" : "finger"
            size: 104
            stroke: 1.2
            ink: setup.fingerDone ? Theme.onAccent : Theme.c.fg
        }
        Text {
            visible: !setup.fingerDone && setup.touches > 0
            anchors.top: parent.bottom
            anchors.topMargin: 18
            anchors.horizontalCenter: parent.horizontalCenter
            text: setup.touches + (setup.touches === 1 ? " touch" : " touches")
            color: Theme.c.muted
            font.family: Theme.font
            font.pixelSize: Theme.text
        }
    }

    Item {
        id: buttons
        x: setup.padL
        anchors.top: setup.splash ? head.bottom : undefined
        anchors.topMargin: setup.splash ? (setup.landscape ? 24 : 36) : 0
        anchors.bottom: setup.splash ? undefined : parent.bottom
        anchors.bottomMargin: setup.splash ? 0 : (setup.typing ? keyboard.implicitHeight + 16 : setup.padB)
        width: setup.innerW
        height: 56
        ObButton {
            visible: setup.step > 0
            semanticId: "setup-back"
            // Beside the main button, or under it on the last page, where that one is in the middle
            x: setup.splash ? Math.round((parent.width - width) / 2) : 0
            y: setup.splash ? parent.height + 16 : 0
            width: 112
            height: parent.height
            text: "Back"
            enabled_: !setup.busy
            onClicked: setup.back()
        }
        ObButton {
            semanticId: "setup-next"
            anchors.right: setup.splash ? undefined : parent.right
            anchors.horizontalCenter: setup.splash ? parent.horizontalCenter : undefined
            width: setup.splash ? Math.min(parent.width, 340) : parent.width - 124
            height: parent.height
            kind: "primary"
            enabled_: !setup.busy && (setup.step !== 5 || setup.fingerDone || setup.fingerError)
            text: setup.step === 0 ? "Get started" : setup.step === 6 ? "Finish"
                : setup.step === 5 && !setup.fingerDone && !setup.fingerError ? "Touch sensor to enrol"
                : setup.step === 5 && setup.fingerError ? "Continue with PIN"
                : setup.step === 1 && setup.ssid === "" ? "Skip for now" : setup.step === 1 && !setup.wifiJoined ? "Connect" : "Continue"
            onClicked: setup.next()
        }
    }

    ObButton {
        id: langButton
        visible: setup.step === 0
        objectName: "setup-language-button"
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.top: buttons.bottom
        anchors.topMargin: 14
        kind: "ghost"
        text: setup.selectedLang + " ▾"
        onClicked: setup.langPickerOpen = !setup.langPickerOpen
    }

    // GrapheneOS-style language picker overlay (British English first, Admiralty theme)
    Rectangle {
        visible: setup.step === 0 && setup.langPickerOpen
        objectName: "setup-language-picker"
        x: setup.padL
        anchors.top: langButton.bottom
        anchors.topMargin: 8
        width: setup.innerW
        height: Math.min(260, setup.height - y - setup.padB - 12)
        radius: Theme.radiusLg
        color: Theme.c.surface
        border.width: 1
        border.color: Theme.c.border
        clip: true
        Flickable {
            anchors.fill: parent
            contentHeight: langCol.height
            clip: true
            Column {
                id: langCol
                width: parent.width
                Repeater {
                    model: setup.languages
                    delegate: Item {
                        required property var modelData
                        required property int index
                        objectName: "lang-" + index
                        Accessible.role: Accessible.Button
                        Accessible.name: modelData.label
                        width: parent.width
                        height: 46
                        Rectangle {
                            anchors.fill: parent
                            anchors.margins: 3
                            radius: Theme.radius
                            color: setup.selectedLocale === modelData.locale
                                ? Theme.alpha(Theme.c.accent, Theme.selectedAlpha)
                                : (langMa.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : "transparent")
                        }
                        Rectangle { visible: index > 0; x: 14; width: parent.width - 14; height: 1; color: Theme.c.border }
                        Text {
                            x: 16
                            anchors.verticalCenter: parent.verticalCenter
                            text: modelData.label
                            color: setup.selectedLocale === modelData.locale ? Theme.c.accent : Theme.c.fg
                            font.family: Theme.font
                            font.pixelSize: Theme.text
                            font.weight: setup.selectedLocale === modelData.locale ? Font.DemiBold : Font.Normal
                        }
                        MouseArea {
                            id: langMa
                            anchors.fill: parent
                            onClicked: {
                                setup.selectedLang = modelData.label;
                                setup.selectedLocale = modelData.locale;
                                setup.langPickerOpen = false;
                            }
                        }
                    }
                }
            }
        }
    }

    TouchKeyboard {
        id: keyboard
        visible: setup.typing
        anchors.bottom: parent.bottom
        width: parent.width
        into: typedLine
        kind: setup.step === 1 ? "password" : "name"
        enter: "next"
        onKeyPressed: text => setup.typed(text)
        onBackspacePressed: setup.erase()
        onEnterPressed: setup.next()
    }
}
