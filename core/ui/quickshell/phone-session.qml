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
    property string panel: ""          // apps | shade | settings | dialer | messages | camera | about
    property string timeText: Qt.formatTime(new Date(), "HH:mm")
    property string wifiText: "Offline"
    property int buttonSeq: -1
    property string hudText: ""
    property real hudLevel: -1

    onLockedChanged: if (locked) { panel = ""; root.osk("hide"); }

    function sway(cmd) { Quickshell.execDetached(["swaymsg", cmd]); }
    // wvkbd is told what to do by signal
    function osk(what) { Quickshell.execDetached(["pkill", what === "show" ? "-USR2" : what === "hide" ? "-USR1" : "-RTMIN", "-x", "wvkbd-mobintl"]); }
    function goHome() { panel = ""; root.osk("hide"); root.sway("workspace home"); }
    function openApp(id) {
        if (id === "terminal") { panel = ""; root.sway("workspace apps; exec foot -c /etc/osmund/mobile/foot.ini"); root.osk("show"); }
        else if (id === "files") { panel = ""; root.osk("hide"); root.sway("workspace apps; exec /usr/lib/osmund/phone-files"); }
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
                    root.hudText = b.speaker ? "Volume " + b.volume + "%" : "Volume " + b.volume + "% · no sound yet (driver missing)";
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
            onAppLaunched: { root.panel = ""; root.sway("workspace apps"); }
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
            onReleased: m => { if (m.y - from > 20) root.panel = "shade"; }
            onClicked: root.panel = root.panel === "shade" ? "" : "shade"
        }
    }

    // Navigation: close the app, go home, show or hide the keyboard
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
                model: [ { id: "close", glyph: "close", name: "Close app" }, { id: "home", glyph: "", name: "Home" }, { id: "keyboard", glyph: "keyboard", name: "Keyboard" } ]
                delegate: Item {
                    id: nav
                    required property var modelData
                    objectName: "nav-" + modelData.id
                    Accessible.role: Accessible.Button
                    Accessible.name: modelData.name
                    width: Math.floor(parent.width / 3)
                    height: 52
                    Rectangle { anchors.fill: parent; anchors.margins: 4; radius: 14; color: navMa.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : "transparent" }
                    Glyph { visible: nav.modelData.glyph !== ""; anchors.centerIn: parent; name: nav.modelData.glyph; size: 24; ink: Theme.c.muted }
                    Rectangle { visible: nav.modelData.glyph === ""; anchors.centerIn: parent; width: 96; height: 6; radius: 3; color: Theme.c.fg }
                    MouseArea {
                        id: navMa
                        anchors.fill: parent
                        onClicked: {
                            if (nav.modelData.id === "home") root.goHome();
                            else if (nav.modelData.id === "keyboard") root.osk("toggle");
                            else { root.osk("hide"); root.sway("[workspace=__focused__] kill"); }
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
        PhoneShade {
            visible: root.panel === "shade"
            x: 12
            y: 6
            width: parent.width - 24
            // Only what does something here. Bluetooth, sound and battery have no driver yet.
            only: ["network", "look", "keyboard", "settings", "about", "lock", "priv-cam", "priv-mic", "priv-loc"]
            onPanelRequested: name => {
                // Wi-Fi lives in Settings
                root.openApp(["dialer", "messages", "camera", "about"].indexOf(name) >= 0 ? name : "settings");
            }
            onKeyboardRequested: { root.panel = ""; root.osk("toggle"); }
            onLockRequested: root.locked = true
            onCloseRequested: root.panel = ""
        }
        PhoneSettings {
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
        PhoneAboutSection { visible: root.panel === "about"; anchors.fill: parent; anchors.margins: 8; anchors.bottomMargin: 104; onCloseRequested: root.panel = "" }
    }

    // Lock screen, and the dark screen the power button leaves. Black pixels on OLED are off.
    PanelWindow {
        visible: root.locked || root.screenOff
        anchors { top: true; bottom: true; left: true; right: true }
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.namespace: "osmund-phone-lock"
        WlrLayershell.layer: WlrLayer.Overlay
        WlrLayershell.keyboardFocus: WlrKeyboardFocus.Exclusive
        color: "#000000"
        PhoneLock {
            anchors.fill: parent
            visible: root.locked && !root.screenOff
            onUnlocked: root.locked = false
        }
        MouseArea { anchors.fill: parent; visible: root.screenOff; enabled: root.screenOff }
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
