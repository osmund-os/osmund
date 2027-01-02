//@ pragma AppId uk.osmund.mobile.session
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import QtQuick
import qs.controls
import qs.overlays
import qs.panels
import qs.theme

// OSmund on a phone after setup: home, status bar, navigation bar, panels and the lock screen.
// Each is its own window on the compositor, so real Linux apps open between the bars.
ShellRoot {
    id: root
    property bool locked: Quickshell.env("OSMUND_PHONE_VIEW") !== "home"
    property bool screenOff: false
    property string panel: ""          // apps | recents | shade | settings | dialer | messages | camera | tailscale | about
    property string timeText: Qt.formatTime(new Date(), "HH:mm")
    property string wifiText: "Offline"
    property int buttonSeq: -1
    property string hudText: ""
    property real hudLevel: -1

    onLockedChanged: if (locked) panel = "";

    function sway(cmd) { Quickshell.execDetached(["swaymsg", cmd]); }
    // wvkbd is told what to do by signal
    function osk(what) { Quickshell.execDetached(["pkill", what === "show" ? "-USR2" : what === "hide" ? "-USR1" : "-RTMIN", "-x", "wvkbd-mobintl"]); }
    function apps(what) { Quickshell.execDetached(["/usr/lib/osmund/phone-apps"].concat(what)); }
    // The keyboard comes when a program asks for typing, and goes when it stops
    property bool keysWanted: false
    property bool keysPutAway: false       // Back was pressed: stay away until asked for again
    readonly property bool keysShown: root.keysWanted && !root.keysPutAway && root.panel === "" && !root.locked && root.appInFront
    onKeysShownChanged: root.osk(root.keysShown ? "show" : "hide")
    FileView {
        path: Quickshell.env("XDG_RUNTIME_DIR") + "/keys.json"
        watchChanges: true
        printErrors: false
        onFileChanged: reload()
        onLoaded: { try { const w = JSON.parse(text()).wanted === true; if (w && !root.keysWanted) root.keysPutAway = false; root.keysWanted = w; } catch (e) {} }
    }
    function goHome() { panel = ""; root.apps(["home"]); }
    // Back undoes one thing at a time, the way Android does
    function goBack() {
        if (root.panel === "settings" && settingsPanel.page !== "root") settingsPanel.goBack();
        else if (root.panel !== "") root.panel = "";
        else if (root.keysShown && !root.openApps.some(a => a.front && a.app === "foot")) root.keysPutAway = true;
        else root.apps(["back"]);
    }

    // The switcher opens once the app on screen has been pictured, or it would picture itself
    Process {
        id: pictureProc
        command: ["/usr/lib/osmund/phone-apps", "picture"]
        onExited: (code, status) => root.panel = "recents"
    }

    // Apps that are open, kept by phone-apps
    property var openApps: []
    readonly property bool appInFront: root.openApps.some(a => a.front)
    FileView {
        path: Quickshell.env("XDG_RUNTIME_DIR") + "/apps.json"
        watchChanges: true
        printErrors: false
        onFileChanged: reload()
        onLoaded: { try { root.openApps = JSON.parse(text()).apps; } catch (e) {} }
    }
    // One that is already open comes back as it was left
    function openOne(app, command) {
        const had = root.openApps.find(a => (a.title === "Claude" ? "claude-code" : String(a.app).toLowerCase()) === app);
        if (had) root.apps(["show", String(had.id)]);
        else root.sway("exec " + command);
    }
    function openApp(id) {
        if (id === "terminal") { panel = ""; root.openOne("foot", "foot -c /etc/osmund/mobile/foot.ini"); }
        else if (id === "files") { panel = ""; root.openOne("thunar", "/usr/lib/osmund/phone-files"); }
        else panel = id;
    }

    // The side buttons: osmund-mobile-keys says what was pressed
    FileView {
        path: "/run/osmund/buttons.json"
        watchChanges: true
        printErrors: false
        onFileChanged: reload()
        onLoaded: {
            try {
                const b = JSON.parse(text());
                const first = root.buttonSeq < 0;
                if (b.seq === root.buttonSeq) return;
                root.buttonSeq = b.seq;
                if (b.screen_off) root.locked = true;
                root.screenOff = b.screen_off === true;
                if (first) return;
                if (b.event === "volume") {
                    root.hudLevel = b.volume / 100;
                    root.hudText = b.speaker ? "Volume " + b.volume + "%" : "Volume " + b.volume + "% · sound is not set up yet";
                    hudTimer.restart();
                } else if (b.event === "screenshot") {
                    root.hudLevel = -1;
                    root.hudText = b.ok ? "Screenshot saved in Pictures" : "Screenshot failed";
                    hudTimer.restart();
                }
            } catch (e) {}
        }
    }
    Timer { id: hudTimer; interval: 3000; onTriggered: root.hudText = "" }
    Timer { interval: 1000; running: !root.screenOff; repeat: true; onTriggered: root.timeText = Qt.formatTime(new Date(), "HH:mm") }
    Timer { interval: 15000; running: !root.screenOff; repeat: true; onTriggered: wifiProc.running = true }
    Process {
        id: wifiProc
        running: true
        command: ["/usr/lib/osmund/mobile-wifi", "status"]
        stdout: StdioCollector { id: wifiOut }
        onExited: (code, status) => {
            try {
                const j = JSON.parse(wifiOut.text);
                root.wifiText = j.connected && j.network ? j.network.ssid : "Offline";
            } catch (e) { root.wifiText = "Offline"; }
        }
    }

    // Home, behind everything
    PanelWindow {
        anchors { top: true; bottom: true; left: true; right: true }
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.namespace: "osmund-phone-home"
        WlrLayershell.layer: WlrLayer.Background
        color: Theme.c.bg
        PhoneHome {
            id: home
            anchors.fill: parent
            anchors.topMargin: 44
            onSearch: root.panel = "apps"
            onAllApps: root.panel = "apps"
            onOpenApp: id => root.openApp(id)
            onAppLaunched: (id, command) => { root.panel = ""; if (command !== "") root.openOne(id, command); }
        }
    }

    // Status bar: time left and Wi-Fi right of the camera hole. Pulling down opens quick settings.
    PanelWindow {
        anchors { top: true; left: true; right: true }
        implicitHeight: 44
        exclusiveZone: 44
        WlrLayershell.namespace: "osmund-phone-bar"
        WlrLayershell.layer: WlrLayer.Top
        color: Theme.c.bg
        Text {
            x: 20
            anchors.verticalCenter: parent.verticalCenter
            text: root.timeText
            color: Theme.c.fg
            font.family: Theme.font
            font.pixelSize: 17
            font.weight: Font.DemiBold
        }
        Text {
            anchors.right: parent.right
            anchors.rightMargin: 20
            anchors.verticalCenter: parent.verticalCenter
            width: 170
            horizontalAlignment: Text.AlignRight
            text: root.wifiText
            color: Theme.c.fg
            font.family: Theme.font
            font.pixelSize: 15
            elide: Text.ElideRight
        }
        MouseArea {
            objectName: "status-bar"
            anchors.fill: parent
            property real from: 0
            onPressed: m => { from = m.y; }
            property bool pulled: false
            onReleased: m => { pulled = m.y - from > 20; if (pulled) root.panel = "shade"; }
            onClicked: if (!pulled) root.panel = root.panel === "shade" ? "" : "shade"
        }
    }

    // Navigation, as on Android: back, home, open apps
    PanelWindow {
        anchors { bottom: true; left: true; right: true }
        implicitHeight: 52
        exclusiveZone: 52
        WlrLayershell.namespace: "osmund-phone-nav"
        WlrLayershell.layer: WlrLayer.Top
        color: Theme.c.bg
        Row {
            anchors.fill: parent
            Repeater {
                model: [ { id: "back", name: "Back" }, { id: "home", name: "Home" }, { id: "apps", name: "Open apps" } ]
                delegate: Item {
                    id: nav
                    required property var modelData
                    objectName: "nav-" + modelData.id
                    Accessible.role: Accessible.Button
                    Accessible.name: modelData.name
                    width: Math.floor(parent.width / 3)
                    height: 52
                    Rectangle { anchors.centerIn: parent; width: 88; height: 44; radius: 22; color: navMa.pressed ? Theme.alpha(Theme.c.fg, 0.14) : "transparent" }
                    Glyph { anchors.centerIn: parent; name: "nav" + nav.modelData.id; size: 26; ink: Theme.c.fg }
                    MouseArea {
                        id: navMa
                        anchors.fill: parent
                        onClicked: {
                            if (nav.modelData.id === "home") root.goHome();
                            else if (nav.modelData.id === "back") root.goBack();
                            else if (root.panel === "recents") root.panel = "";
                            else pictureProc.running = true;
                        }
                    }
                }
            }
        }
    }

    // Panels: over the apps, between the bars, so Home always works
    PanelWindow {
        visible: root.panel !== "" && !root.locked
        anchors { top: true; bottom: true; left: true; right: true }
        WlrLayershell.namespace: "osmund-phone-panel"
        WlrLayershell.layer: WlrLayer.Top
        color: Theme.c.bg
        // The bars take 96 of the screen's height, which is what the bottom margins below leave

        PhoneApps {
            visible: root.panel === "apps"
            anchors.fill: parent
            anchors.bottomMargin: 96
            home: home
            onCloseRequested: root.panel = ""
        }
        PhoneRecents {
            visible: root.panel === "recents"
            anchors.fill: parent
            anchors.bottomMargin: 96
            apps: root.openApps
            onShow: id => { root.panel = ""; root.apps(["show", String(id)]); }
            onClose: id => root.apps(["close", String(id)])
        }
        // Anywhere outside the pull-down puts it away: a tap, or a swipe up
        MouseArea {
            objectName: "shade-outside"
            visible: root.panel === "shade"
            anchors.fill: parent
            onReleased: root.panel = ""
        }
        PhoneShade {
            visible: root.panel === "shade"
            x: 12
            y: 6
            width: parent.width - 24
            // Only what does something here. Bluetooth, sound and battery have no driver yet.
            only: ["network", "look", "settings", "about", "lock", "priv-cam", "priv-mic", "priv-loc"]
            onPanelRequested: name => {
                // Wi-Fi lives in Settings
                root.openApp(["dialer", "messages", "camera", "about"].indexOf(name) >= 0 ? name : "settings");
            }
            onLockRequested: root.locked = true
            onCloseRequested: root.panel = ""
        }
        PhoneSettings {
            id: settingsPanel
            visible: root.panel === "settings"
            anchors.fill: parent
            anchors.margins: 8
            anchors.bottomMargin: 104
            onCloseRequested: root.panel = ""
            onOpenAboutRequested: root.panel = "about"
        }
        PhoneDialer { visible: root.panel === "dialer"; anchors.fill: parent; anchors.margins: 8; anchors.bottomMargin: 104; onCloseRequested: root.panel = "" }
        PhoneMessages { visible: root.panel === "messages"; anchors.fill: parent; anchors.margins: 8; anchors.bottomMargin: 104; onCloseRequested: root.panel = "" }
        PhoneCamera { visible: root.panel === "camera"; anchors.fill: parent; anchors.bottomMargin: 96; onCloseRequested: root.panel = "" }
        PhoneTailscale { visible: root.panel === "tailscale"; anchors.fill: parent; anchors.bottomMargin: 96; onCloseRequested: root.panel = ""; onOpenLink: url => { root.panel = ""; root.sway("exec firefox \"" + url.replace(/["\\$`;]/g, "") + "\""); } }
        PhoneAboutSection { visible: root.panel === "about"; anchors.fill: parent; anchors.margins: 8; anchors.bottomMargin: 104; onCloseRequested: root.panel = "" }
    }

    // Lock screen, and the OLED-black Always-On Display (AOD) when the screen is off.
    PanelWindow {
        visible: root.locked || root.screenOff
        anchors { top: true; bottom: true; left: true; right: true }
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.namespace: "osmund-phone-lock"
        WlrLayershell.layer: WlrLayer.Overlay
        WlrLayershell.keyboardFocus: WlrKeyboardFocus.Exclusive
        // lint-ok: OLED black keeps off pixels unlit on Always-On Display
        color: "#000000"
        PhoneLock {
            id: lockScreen
            anchors.fill: parent
            visible: root.locked && !root.screenOff
            onUnlocked: root.locked = false
        }
        // Always-On Display (AOD): dimmed time + under-display fingerprint target on pure black
        Item {
            id: aodLayer
            objectName: "aod-layer"
            anchors.fill: parent
            visible: root.screenOff && root.locked
            Text {
                anchors.horizontalCenter: parent.horizontalCenter
                y: Math.round(parent.height * 0.20)
                text: root.timeText
                color: Theme.alpha(Theme.c.fg, 0.55)
                font.family: Theme.font
                font.pixelSize: 64
                font.weight: Font.Light
            }
            FingerprintIcon {
                objectName: "aod-finger-target"
                readonly property var s: lockScreen.sensor
                readonly property real across: s ? aodLayer.width / s.w : 1
                readonly property real down: s ? aodLayer.height / s.h : 1
                visible: lockScreen.aodFingerReady
                stateMode: "aod"
                sensorRadius: s ? Math.round(s.r * across) : 34
                x: s ? Math.round(s.x * across) - sensorRadius : (aodLayer.width - width) / 2
                y: s ? Math.round(s.y * down) - sensorRadius : aodLayer.height - 200
            }
            MouseArea { anchors.fill: parent; enabled: aodLayer.visible }
        }
    }

    // Volume and screenshot message
    PanelWindow {
        visible: root.hudText !== "" && !root.screenOff
        anchors { top: true }
        margins { top: 56 }
        implicitWidth: 400
        implicitHeight: 72
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.namespace: "osmund-phone-hud"
        WlrLayershell.layer: WlrLayer.Overlay
        color: "transparent"
        Rectangle {
            anchors.fill: parent
            radius: 18
            color: Theme.c.surface
            border.width: 1
            border.color: Theme.c.border
            Text { x: 18; y: root.hudLevel >= 0 ? 14 : 25; text: root.hudText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: 16 }
            Rectangle {
                visible: root.hudLevel >= 0
                x: 18; y: 46
                width: parent.width - 36; height: 8; radius: 4
                color: Theme.c.border
                Rectangle { width: Math.round(parent.width * Math.max(0, root.hudLevel)); height: 8; radius: 4; color: Theme.c.accent }
            }
        }
    }
}
