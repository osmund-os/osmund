//@ pragma AppId uk.osmund.mobile.shell
// SPDX-License-Identifier: MIT
// OSmund Mobile: home screen, status bar, navigation, keyboard and lock screen.
// Apps are windows of osmund-wm on workspace 1; workspace 2 is empty, so the home
// screen behind it shows. First-time setup is SetupWizard.qml, run instead of this.
import Quickshell
import Quickshell.Io
import QtQuick
import "GesturePhysics.js" as GesturePhysics

ShellRoot {
    id: root

    property bool dark: true
    // Canonical Admiralty tokens (core/themes/manifest.json)
    readonly property var theme: dark
        ? ({ bg: "#040b1c", surface: "#0d1f42", fg: "#f8fafc", muted: "#94a3b8", accent: "#c8102e", border: "#1e3e82" })
        : ({ bg: "#f7f5f0", surface: "#e6e1d5", fg: "#0d1b2a", muted: "#4b5b6b", accent: "#c8102e", border: "#d8d2c5" })

    // Starts locked. OSMUND_PHONE_VIEW=home is for pictures and tests in a window
    property bool showLockScreen: Quickshell.env("OSMUND_PHONE_VIEW") !== "home"
    property bool showQuickSettings: false
    property bool showKeyboard: false
    property bool atHome: true
    property string clock: Qt.formatTime(new Date(), "HH:mm")
    property string today: Qt.formatDate(new Date(), "dddd d MMMM")

    readonly property var dock: ["com.thisisgm.flea", "org.mozilla.firefox", "waydroid.org.fdroid.fdroid", "foot"]
        .map(id => DesktopEntries.byId(id)).filter(a => a)
    readonly property bool hasStore: !!DesktopEntries.byId("waydroid.org.fdroid.fdroid")

    function goHome() {
        showQuickSettings = false;
        showKeyboard = false;
        atHome = true;
        Hyprland.dispatch("workspace 2");
    }
    function openApp(id) {
        showQuickSettings = false;
        atHome = false;
        Hyprland.dispatch("workspace 1");
        // Already open: bring it to the front rather than start another
        if (Hyprland.toplevels.values.some(w => w.class === id)) Hyprland.dispatch("focuswindow class:^" + id + "$");
        else Quickshell.execDetached(["gtk-launch", id]);
    }
    function lockNow() {
        showQuickSettings = false;
        showKeyboard = false;
        showLockScreen = true;
    }

    // The keyboard types into the app in front, through osmund-wm
    readonly property var keyNames: ({
        " ": "space", "-": "minus", "=": "equal", ",": "comma", ".": "period", "/": "slash", ";": "semicolon", "'": "apostrophe",
        "!": "SHIFT,1", "@": "SHIFT,2", "$": "SHIFT,4", "&": "SHIFT,7", "*": "SHIFT,8", "(": "SHIFT,9", ")": "SHIFT,0",
        "_": "SHIFT,minus", "+": "SHIFT,equal", ":": "SHIFT,semicolon", "\"": "SHIFT,apostrophe", "?": "SHIFT,slash"
    })
    function typeKey(ch) {
        const name = keyNames[ch] || (ch !== ch.toLowerCase() ? "SHIFT," + ch.toLowerCase() : ch);
        Hyprland.dispatch("sendshortcut " + (name.indexOf("SHIFT,") === 0 ? name : "," + name));
    }

    // Shared cross-OS Display Safe Area / Broken-Screen Dead-Zone Masking (`~/.config/osmund/display-safe-areas.json`)
    property var displaySafeArea: ({
        output: "DSI-1",
        enabled: true,
        mask_oled_black: true,
        auto_collapse_dead_zones: true,
        insets: { top: 0, bottom: 0, left: 0, right: 0 },
        dead_zones: []
    })

    function applySafeAreaPayload(rawText) {
        try {
            const parsed = JSON.parse(rawText);
            if (!parsed) return;
            const entry = (Array.isArray(parsed.displays) && parsed.displays.length > 0)
                ? parsed.displays[0]
                : parsed;
            if (entry && (entry.insets || entry.dead_zones || typeof entry.enabled === "boolean")) {
                root.displaySafeArea = {
                    output: entry.output || "DSI-1",
                    enabled: entry.enabled !== false,
                    mask_oled_black: entry.mask_oled_black !== false,
                    auto_collapse_dead_zones: entry.auto_collapse_dead_zones !== false,
                    insets: entry.insets || {
                        top: Number(entry.top || 0),
                        bottom: Number(entry.bottom || 0),
                        left: Number(entry.left || 0),
                        right: Number(entry.right || 0)
                    },
                    dead_zones: Array.isArray(entry.dead_zones) ? entry.dead_zones : []
                };
            }
        } catch (e) {}
    }

    readonly property var healthyViewport: GesturePhysics.computeHealthyViewport(
        home.width,
        home.height,
        root.displaySafeArea
    )


    FileView {
        path: "/etc/osmund/mobile/theme"
        printErrors: false
        watchChanges: true
        onFileChanged: reload()
        onLoaded: root.dark = text().trim() !== "light"
    }
    FileView {
        path: Quickshell.env("HOME") + "/.config/osmund/display-safe-areas.json"
        printErrors: false
        watchChanges: true
        onFileChanged: reload()
        onLoaded: root.applySafeAreaPayload(text())
    }
    // Requests from the local `osmund-mobile mcp`. Ignored while locked: it can never unlock.
    FileView {
        path: "/run/osmund/mobile-ipc-cmd.json"
        printErrors: false
        watchChanges: true
        onFileChanged: reload()
        onLoaded: {
            if (root.showLockScreen) return;
            try {
                const cmd = JSON.parse(text());
                if (!cmd || typeof cmd.seq !== "number") return;
                if (typeof cmd.show_quick_settings === "boolean") root.showQuickSettings = cmd.show_quick_settings;
                if (typeof cmd.show_keyboard === "boolean") root.showKeyboard = cmd.show_keyboard;
                if (cmd.show_app_launcher === true) root.goHome();
                if (typeof cmd.dark === "boolean") root.dark = cmd.dark;
            } catch (e) {}
        }
    }
    Timer {
        interval: 1000
        running: true
        repeat: true
        onTriggered: {
            root.clock = Qt.formatTime(new Date(), "HH:mm");
            root.today = Qt.formatDate(new Date(), "dddd d MMMM");
        }
    }

    // Home screen, behind every app
    PanelWindow {
        anchors { top: true; bottom: true; left: true; right: true }
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.layer: WlrLayer.Bottom
        color: "#000000"

        Item {
            id: home
            objectName: "home-screen"
            Accessible.role: Accessible.Pane
            Accessible.name: "Home"
            anchors.fill: parent

            Rectangle {
                id: safeViewport
                x: root.healthyViewport.x
                y: root.healthyViewport.y
                width: root.healthyViewport.width
                height: root.healthyViewport.height
                color: root.theme.bg

                Text {
                    anchors.horizontalCenter: parent.horizontalCenter
                    y: 74
                    text: root.clock
                    color: root.theme.fg
                    font.family: "Inter"
                    font.pixelSize: 68
                    font.weight: Font.Light
                }
                Text {
                    anchors.horizontalCenter: parent.horizontalCenter
                    y: 158
                    text: root.today
                    color: root.theme.muted
                    font.family: "Inter"
                    font.pixelSize: 17
                }
                AppLauncherGrid {
                    x: 12
                    y: 222
                    width: parent.width - 24
                    height: parent.height - 222 - (root.hasStore ? 160 : 226)
                    theme: root.theme
                    onLaunched: id => root.openApp(id)
                }
                // Until the Android side is installed, one plain way to get it
                Rectangle {
                    visible: !root.hasStore
                    objectName: "get-android-apps"
                    Accessible.role: Accessible.Button
                    Accessible.name: "Get Android apps"
                    x: 24
                    y: parent.height - 214
                    width: parent.width - 48
                    height: 54
                    radius: 18
                    color: root.theme.surface
                    Text {
                        anchors.centerIn: parent
                        text: androidSetup.running ? androidSetup.line : androidSetup.failed ? androidSetup.line + "  Tap to retry" : "Get Android apps with F-Droid"
                        color: root.theme.fg
                        font.family: "Inter"
                        font.pixelSize: 15
                    }
                    MouseArea { anchors.fill: parent; onClicked: if (!androidSetup.running) { androidSetup.failed = false; androidSetup.line = "Starting"; androidSetup.running = true; } }
                }
                Rectangle {
                    x: 16
                    y: parent.height - 142
                    width: parent.width - 32
                    height: 88
                    radius: 30
                    color: root.theme.surface
                    Row {
                        anchors.centerIn: parent
                        spacing: 24
                        Repeater {
                            model: root.dock
                            delegate: AppIcon {
                                required property var modelData
                                app: modelData
                                theme: ({ surface: root.theme.bg, fg: root.theme.fg })
                                named: false
                                width: 72
                                onTapped: root.openApp(modelData.id)
                            }
                        }
                    }
                }
            }
        }
    }

    // Installs the Android sandbox and F-Droid. One line of output per stage.
    Process {
        id: androidSetup
        property string line: ""
        property bool failed: false
        command: ["sudo", "-n", "/usr/lib/osmund/android-apps", "install"]
        stdout: SplitParser { onRead: line => androidSetup.line = line }
        onExited: (code, status) => { androidSetup.failed = code !== 0; }
    }

    PanelWindow {
        anchors { top: true; left: true; right: true }
        height: 34
        exclusiveZone: 34
        WlrLayershell.layer: WlrLayer.Top
        color: root.theme.bg

        Item {
            objectName: "status-bar"
            Accessible.role: Accessible.StatusBar
            Accessible.name: "Status"
            anchors.fill: parent
            Text {
                x: 22
                anchors.verticalCenter: parent.verticalCenter
                text: root.atHome ? "" : root.clock
                color: root.theme.fg
                font.family: "Inter"
                font.pixelSize: 15
            }
            Text {
                anchors.right: parent.right
                anchors.rightMargin: 22
                anchors.verticalCenter: parent.verticalCenter
                text: (Networking.connected ? (Networking.ssid || "Online") : "No network")
                    + (UPower.displayDevice.isLaptopBattery ? "   " + Math.round(UPower.displayDevice.percentage * (UPower.displayDevice.percentage <= 1 ? 100 : 1)) + "%" : "")
                color: root.theme.fg
                font.family: "Inter"
                font.pixelSize: 15
            }
            MouseArea { anchors.fill: parent; onClicked: root.showQuickSettings = !root.showQuickSettings }
        }
    }

    PanelWindow {
        visible: root.showQuickSettings && !root.showLockScreen
        anchors { top: true; left: true; right: true }
        height: 258
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.layer: WlrLayer.Top
        color: "transparent"
        QuickSettingsDrawer {
            x: 12
            y: 12
            width: parent.width - 24
            visible: root.showQuickSettings
            theme: root.theme
            dark: root.dark
            keyboardShown: root.showKeyboard
            onCloseRequested: root.showQuickSettings = false
            onToggleThemeRequested: root.dark = !root.dark
            onToggleKeyboardRequested: root.showKeyboard = !root.showKeyboard
            onLockRequested: root.lockNow()
        }
    }

    PanelWindow {
        anchors { bottom: true; left: true; right: true }
        height: 40
        exclusiveZone: 40
        WlrLayershell.layer: WlrLayer.Top
        color: root.theme.bg

        Row {
            anchors.fill: parent
            Repeater {
                model: [
                    { key: "close", label: root.atHome ? "" : "Close" },
                    { key: "home", label: "" },
                    { key: "keys", label: root.atHome ? "" : "Keyboard" }
                ]
                delegate: Item {
                    required property var modelData
                    objectName: "nav-" + modelData.key
                    Accessible.role: Accessible.Button
                    Accessible.name: modelData.key === "home" ? "Home" : modelData.label
                    width: parent.width / 3
                    height: 40
                    Rectangle {
                        visible: modelData.key === "home"
                        anchors.centerIn: parent
                        width: 112
                        height: 6
                        radius: 3
                        color: root.theme.fg
                    }
                    Text {
                        anchors.centerIn: parent
                        text: modelData.label
                        color: root.theme.muted
                        font.family: "Inter"
                        font.pixelSize: 14
                    }
                    MouseArea {
                        anchors.fill: parent
                        onClicked: {
                            if (modelData.key === "home") root.goHome();
                            else if (root.atHome) return;
                            else if (modelData.key === "keys") root.showKeyboard = !root.showKeyboard;
                            else { Hyprland.dispatch("killactive"); root.goHome(); }
                        }
                    }
                }
            }
        }
    }

    PanelWindow {
        visible: root.showKeyboard && !root.showLockScreen
        anchors { bottom: true; left: true; right: true }
        height: 256
        exclusiveZone: 256
        WlrLayershell.layer: WlrLayer.Top
        color: root.theme.bg
        VirtualKeyboard {
            x: 4
            width: parent.width - 8
            theme: root.theme
            dark: root.dark
            onKeyPressed: text => root.typeKey(text)
            onBackspacePressed: Hyprland.dispatch("sendshortcut ,BackSpace")
            onEnterPressed: Hyprland.dispatch("sendshortcut ,Return")
            onHideRequested: root.showKeyboard = false
        }
    }

    PanelWindow {
        visible: root.showLockScreen
        anchors { top: true; bottom: true; left: true; right: true }
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.layer: WlrLayer.Overlay
        WlrLayershell.keyboardFocus: WlrKeyboardFocus.Exclusive
        color: "#000000"

        LockScreen {
            x: root.healthyViewport.x
            y: root.healthyViewport.y
            width: root.healthyViewport.width
            height: root.healthyViewport.height
            visible: root.showLockScreen
            theme: root.theme
            dark: root.dark
            brandLogoPath: root.dark ? "/usr/share/osmund/brand/svg/osmund-logo-dark.svg" : "/usr/share/osmund/brand/svg/osmund-logo-light.svg"
            onUnlocked: { root.showLockScreen = false; root.goHome(); }
        }
        // Explicit OLED Black Dead-Zone Overlays (swallow phantom ghost touches on broken digitizers)
        Repeater {
            model: root.displaySafeArea.enabled ? (root.displaySafeArea.dead_zones || []) : []
            delegate: Rectangle {
                required property var modelData
                objectName: "dead-zone-mask"
                Accessible.role: Accessible.Pane
                Accessible.name: "Masked Broken Screen Zone"
                x: Number(modelData.x || 0)
                y: Number(modelData.y || 0)
                width: Number(modelData.width !== undefined ? modelData.width : (modelData.w || 0))
                height: Number(modelData.height !== undefined ? modelData.height : (modelData.h || 0))
                color: modelData.mask_black === false ? "transparent" : "#000000"
                z: 999

                MouseArea {
                    anchors.fill: parent
                    hoverEnabled: true
                    preventStealing: true
                    onPressed: mouse => { mouse.accepted = true; }
                }
            }
        }
    }
}
