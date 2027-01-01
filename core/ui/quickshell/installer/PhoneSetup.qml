import Quickshell
import Quickshell.Io
import QtQuick
import qs.controls
import qs.theme
import "../panels/PhoneMenu.js" as Menu

// First-time setup on a phone, in the order of the computer's own (SetupWizard.qml) where that has a part here: language, a
// damaged screen, SIM, Wi-Fi, name and PIN, fingerprint (when Linux can use the reader), look, privacy, AI, apps, and
// what was chosen. System changes go through /usr/lib/osmund/mobile-setup; this screen has no rights of its own.
// Apps are only noted here: they install after the first unlock, where their progress shows (phone-session.qml).
Item {
    id: setup
    objectName: "phone-setup"
    Accessible.role: Accessible.Pane
    Accessible.name: "OSmund setup"

    // OSMUND_SETUP_STEP opens one step, for screenshots and tests
    property string at: setup.order.indexOf(Quickshell.env("OSMUND_SETUP_STEP") || "") >= 0 ? Quickshell.env("OSMUND_SETUP_STEP") : "welcome"
    readonly property var order: ["welcome", "language", "screen", "sim", "wifi", "name", "pin"].concat(setup.hasReader ? ["finger"] : [], ["look", "privacy", "ai", "apps", "review"])
    readonly property int step: setup.order.indexOf(setup.at)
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
    property var sim: null             // { state, operator }: null until asked
    property var privacy: ({ location: false, camera: true, microphone: true })
    property bool wantsAi: false
    property var wanted: []            // ids in get-apps
    property var offers: []            // { head } and { id, name }, from the same menu file as Get apps
    FileView {
        path: Quickshell.env("OSMUND_MENU_FILE") || "/usr/share/obuntu/menu/obuntu-menu.json"
        printErrors: false
        onLoaded: {
            try {
                const tree = Menu.shape(JSON.parse(text()).menus, {}), out = [];
                for (const id of ["install.browser", "install.apps", "install.ai"]) {
                    const m = tree[id];
                    if (!m) continue;
                    out.push({ head: m.title });
                    for (const row of m.rows) if (row.act && row.act.kind === "get" && ["firefox", "t3-code"].indexOf(row.act.to) < 0) out.push({ id: row.act.to, name: row.label });
                }
                setup.offers = out;
            } catch (e) {}
        }
    }
    function nameOf(id) { const o = setup.offers.find(x => x.id === id); return o ? o.name : id; }
    function want(id) { setup.wanted = setup.wanted.indexOf(id) >= 0 ? setup.wanted.filter(x => x !== id) : setup.wanted.concat([id]); }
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
    readonly property bool splash: at === "welcome"
    readonly property bool joining: at === "wifi" && ssid !== "" && !wifiJoined
    readonly property bool typing: at === "name" || (joining && ssidSecure)
    readonly property int steps: order.length - 1
    readonly property var words: ({
        welcome: ["Welcome to OSmund", "Private, fast, and made in Britain. Setup takes about three minutes."],
        language: ["Choose your language", "For dates, numbers, and apps that have it. The phone's own pages are in English for now."],
        screen: ["Is part of the screen broken?", DisplaySafeArea.on ? "From now on only the good part is used. Settings, Display can mark it exactly." : "The phone can keep to the part that works. If all of it is fine, just continue."],
        sim: ["Your SIM", setup.simText],
        wifi: [joining ? ssid : "Connect to Wi-Fi", wifiJoined ? "Connected to " + ssid + "." : ssid !== "" ? (ssidSecure ? "Enter the Wi-Fi password." : "This network has no password.") : "Needed for updates and apps. You can skip it and connect later."],
        name: ["What's your name?", "It's used on this phone only. No account is needed."],
        pin: [firstPin === "" ? "Choose a PIN" : "Enter it again", firstPin === "" ? "4 to 16 digits. It unlocks the phone, and 6 or more is safer." : "So we know it's the one you meant."],
        finger: [fingerDone ? "Fingerprint added" : "Add your fingerprint", fingerDone ? "You can use it from the second unlock. The first one after a restart needs your PIN." : "Touch the reader with your right index finger, lift, and repeat until it's done."],
        look: ["Desktop & layout", "How the phone looks and is moved around in. You can switch at any time."],
        privacy: ["Privacy", "OSmund sends nothing about you or the phone to anyone. These switches hold for every app, and are in quick settings too."],
        ai: ["AI & voice", "Strictly opt-in. Without it nothing you say or write goes to an AI, and the phone does everything else."],
        apps: ["Apps to install", "Strictly opt-in: nothing is ticked for you. What you tick installs after the first unlock, over Wi-Fi."],
        review: [fullName.trim() !== "" ? "You're ready, " + fullName.trim().split(" ")[0] : "You're ready", "This is what you chose. Next is the lock screen: unlock it with your PIN."]
    })
    readonly property string heading: words[at][0]
    readonly property string blurb: words[at][1]
    readonly property string simText: {
        const s = setup.sim;
        if (!s) return "Looking for it…";
        if (s.state === "ready") return s.operator ? "It works: " + s.operator + "." : "It is there, and is looking for its network.";
        if (s.state === "pin") return "It is there and is locked with a PIN. This phone has no page for that yet: turn the PIN off in another phone, then put it back.";
        if (s.state === "puk") return "It is blocked and needs the PUK from your network.";
        if (s.state === "absent") return "There is no SIM in the phone. You can put one in at any time, or carry on without.";
        return "The phone can't say yet. Carry on: calls and texts start by themselves once it works.";
    }
    readonly property var choices: [
        { k: "Language", v: selectedLang },
        { k: "Screen", v: DisplaySafeArea.on ? "Only the good part" : "All of it" },
        { k: "Wi-Fi", v: wifiJoined ? ssid : "Later" },
        { k: "Look", v: (Theme.phoneIos ? "iOS" : Theme.phoneAndroid ? "Android" : "OSmund") + ", " + (Theme.dark ? "dark" : "light") },
        { k: "Privacy", v: "Location " + (privacy.location ? "on" : "off") + ", camera " + (privacy.camera ? "on" : "off") + ", microphone " + (privacy.microphone ? "on" : "off") },
        { k: "AI", v: wantsAi ? "Set it up after the first unlock" : "Off" },
        { k: "Apps", v: wanted.length > 0 ? wanted.map(id => setup.nameOf(id)).join(", ") : "None" }
    ]

    Component.onCompleted: setup.entered()
    function go(where) { message = ""; at = where; setup.entered(); }
    function entered() { if (at === "wifi" && !wifiJoined) scan(); else if (at === "sim") ask("sim", {}); }
    function forward() { setup.go(setup.order[Math.min(setup.order.length - 1, setup.step + 1)]); }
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
        if (joining) ask("wifi-connect", { ssid: ssid, password: wifiPassword });
        else if (at === "name" && fullName.trim() === "") message = "Enter a name to continue";
        else if (at === "pin") {
            if (pin.length < 4) message = "Use at least 4 digits";
            else if (firstPin === "") { firstPin = pin; pin = ""; message = ""; }
            else if (pin !== firstPin) { firstPin = ""; pin = ""; message = "Those didn't match. Choose a PIN again."; }
            else ask("create", { name: fullName.trim(), pin: firstPin, theme: Theme.dark ? "dark" : "light", timezone: "Europe/London", locale: selectedLocale });
        } else if (at === "finger") {
            if (!fingerDone && !fingerError) { message = "Enrol your fingerprint first (required when a sensor is present)"; return; }
            enroll.running = false;
            forward();
        } else if (at === "review")
            ask("finish", { theme: Theme.dark ? "dark" : "light", style: Theme.phoneId, privacy: privacy, ai: wantsAi, apps: wanted, screen: DisplaySafeArea.saved });
        else forward();
    }
    function back() {
        if (busy) return;
        if (joining) { ssid = ""; wifiPassword = ""; message = ""; }
        else if (at === "pin" && firstPin !== "") { firstPin = ""; pin = ""; message = ""; }
        else if (step > 0) { enroll.running = false; firstPin = ""; pin = ""; go(order[step - 1]); }
    }
    // A rough mark for now; the page in Settings has a finger to draw with
    property string broken: "none"
    function breakAt(where) {
        const w = DisplaySafeArea.screenW, h = DisplaySafeArea.screenH, half = Math.round(h / 2);
        const zone = ({ top: [0, 0, w, half], bottom: [0, half, w, h - half], left: [0, 0, 80, h], right: [w - 80, 0, 80, h] })[where];
        setup.broken = where;
        DisplaySafeArea.keep(Object.assign({}, DisplaySafeArea.saved, { enabled: !!zone, dead_zones: zone ? [{ x: zone[0], y: zone[1], width: zone[2], height: zone[3] }] : [] }));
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
        if (backend.what === "sim") { sim = r.ok ? r : { state: "unknown" }; return; }
        if (!r.ok) {
            message = r.error;
            // A PIN the phone refused has to be chosen again
            if (backend.what === "create") { firstPin = ""; pin = ""; at = "pin"; }
            return;
        }
        if (backend.what === "wifi-list") networks = r.networks;
        else if (backend.what === "wifi-connect" || backend.what === "wifi-qr") {
            if (r.ssid) ssid = r.ssid;
            wifiJoined = true;
            wifiPassword = "";
            go("name");
        }
        else if (backend.what === "create") {
            hasReader = r.fingerprint === true;
            firstPin = "";
            pin = "";
            go(hasReader ? "finger" : "look");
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
            if (setup.at === "finger" && !setup.fingerDone) {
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
            text: setup.busy ? (setup.at === "wifi" && setup.ssid === "" ? "Looking for networks" : "One moment") : setup.message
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
        visible: setup.at === "wifi" && setup.ssid === "" && setup.networks.length > 0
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
        visible: setup.at === "wifi" && setup.ssid === "" && !setup.busy && setup.scanned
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
        Glyph { x: 16; anchors.verticalCenter: parent.verticalCenter; name: setup.at === "wifi" ? "lock" : "user"; size: 20; ink: Theme.c.muted }
        EditLine {
            id: typedLine
            x: 48
            width: parent.width - 48 - (setup.at === "wifi" ? 58 : 12)
            height: parent.height
            size: 19
            limit: setup.at === "wifi" ? 64 : 60
            hidden: setup.at === "wifi" && !setup.showPassword
            onEdited: { if (setup.at === "wifi") setup.wifiPassword = text; else setup.fullName = text; }
        }
        // Each box opens with what was typed in it before
        readonly property string which: setup.typing ? setup.at + setup.ssid : ""
        onWhichChanged: { typedLine.text = setup.at === "wifi" ? setup.wifiPassword : setup.fullName; typedLine.cursor = typedLine.text.length; }
        Item {
            visible: setup.at === "wifi"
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
        visible: setup.at === "pin"
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: buttons.top
        anchors.bottomMargin: 36
        entered: setup.pin.length
        busy: setup.busy
        onDigit: value => { if (setup.pin.length < 16) setup.pin += value; setup.message = ""; }
        onBackspace: setup.pin = setup.pin.slice(0, -1)
        onAccepted: setup.next()
    }

    PhoneChoice {
        visible: setup.at === "look"
        x: setup.padL
        anchors.top: head.bottom
        anchors.topMargin: 20
        width: setup.innerW
        name: "Style"
        options: [ { id: "osmund", name: "OSmund" }, { id: "ios", name: "iOS" }, { id: "android", name: "Android" } ]
        chosen: Theme.phoneId
        onPicked: id => Theme.phoneId = id
    }
    // The two looks, shown with their own wallpaper
    Row {
        visible: setup.at === "look"
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.top: head.bottom
        anchors.topMargin: 84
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
                    height: Math.max(40, Math.min(Math.round(width * 2.05), setup.height - head.y - head.height - 84 - 84 - 56 - setup.padB - 30))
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
        visible: setup.at === "finger"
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
            enabled_: !setup.busy && (setup.at !== "finger" || setup.fingerDone || setup.fingerError)
            text: setup.splash ? "Get started" : setup.at === "review" ? "Finish"
                : setup.at === "finger" && !setup.fingerDone ? (setup.fingerError ? "Continue with PIN" : "Touch sensor to enrol")
                : setup.joining ? "Connect" : (setup.at === "wifi" && !setup.wifiJoined) ? "Skip for now" : "Continue"
            onClicked: setup.next()
        }
    }

    // ---- Steps that are a list of choices, between the words and the buttons
    Flickable {
        id: body
        visible: ["language", "screen", "privacy", "ai", "apps", "review"].indexOf(setup.at) >= 0
        x: setup.padL
        anchors.top: head.bottom
        anchors.topMargin: 20
        anchors.bottom: buttons.top
        anchors.bottomMargin: 16
        width: setup.innerW
        contentHeight: list.height
        clip: true
        Connections { target: setup; function onAtChanged() { body.contentY = 0; } }
        Column {
            id: list
            width: parent.width
            spacing: setup.at === "language" ? 0 : Theme.space2
            Repeater {
                model: setup.at === "language" ? setup.languages : []
                delegate: PhonePick { required property var modelData; semanticId: "lang-" + modelData.locale; width: list.width; text: modelData.label; on: setup.selectedLocale === modelData.locale; onPicked: { setup.selectedLang = modelData.label; setup.selectedLocale = modelData.locale; } }
            }
            Repeater {
                model: setup.at === "screen" ? [ { id: "none", name: "All of it is fine" }, { id: "top", name: "The top half is broken" }, { id: "bottom", name: "The bottom half is broken" }, { id: "left", name: "The left edge is broken" }, { id: "right", name: "The right edge is broken" } ] : []
                delegate: PhonePick { required property var modelData; semanticId: "screen-" + modelData.id; width: list.width; text: modelData.name; on: setup.broken === modelData.id; onPicked: setup.breakAt(modelData.id) }
            }
            Repeater {
                model: setup.at === "privacy" ? [ { id: "location", name: "Location" }, { id: "camera", name: "Camera" }, { id: "microphone", name: "Microphone" } ] : []
                delegate: PhoneSwitch { required property var modelData; objectName: "privacy-" + modelData.id; width: list.width; label: modelData.name; checked: setup.privacy[modelData.id]; onToggled: { const n = Object.assign({}, setup.privacy); n[modelData.id] = !n[modelData.id]; setup.privacy = n; } }
            }
            Repeater {
                model: setup.at === "ai" ? [ { id: "off", name: "No AI" }, { id: "on", name: "Set it up after the first unlock" } ] : []
                delegate: PhonePick { required property var modelData; semanticId: "ai-" + modelData.id; width: list.width; text: modelData.name; on: setup.wantsAi === (modelData.id === "on"); onPicked: setup.wantsAi = modelData.id === "on" }
            }
            Repeater {
                model: setup.at === "apps" ? setup.offers : []
                delegate: Item {
                    id: offer
                    required property var modelData
                    width: list.width
                    height: modelData.head ? 40 : 52
                    Text { visible: !!offer.modelData.head; anchors.bottom: parent.bottom; anchors.bottomMargin: 6; text: offer.modelData.head || ""; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
                    PhonePick { visible: !offer.modelData.head; semanticId: "app-" + (offer.modelData.id || ""); width: parent.width; many: true; text: offer.modelData.name || ""; on: setup.wanted.indexOf(offer.modelData.id) >= 0; onPicked: setup.want(offer.modelData.id) }
                }
            }
            Repeater {
                model: setup.at === "review" ? setup.choices : []
                delegate: Item {
                    id: choice
                    required property var modelData
                    objectName: "review-" + modelData.k.toLowerCase()
                    Accessible.role: Accessible.StaticText
                    Accessible.name: modelData.k + ", " + modelData.v
                    width: list.width
                    height: value.height + 16
                    Text { y: 8; text: choice.modelData.k; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.text }
                    Text { id: value; x: 110; y: 8; width: parent.width - 110; wrapMode: Text.Wrap; textFormat: Text.PlainText; text: choice.modelData.v; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold }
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
        kind: setup.at === "wifi" ? "password" : "name"
        enter: "next"
        onKeyPressed: text => setup.typed(text)
        onBackspacePressed: setup.erase()
        onEnterPressed: setup.next()
    }
}
