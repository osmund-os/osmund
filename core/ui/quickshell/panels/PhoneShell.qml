import Quickshell
import Quickshell.Wayland
import Quickshell.Hyprland
import Quickshell.Io
import QtQuick
import qs.controls
import qs.overlays
import qs.theme
import "GesturePhysics.js" as GesturePhysics

// What a phone needs around the shared desktop shell: home, app navigation, the pull-down,
// the keyboard and the lock screen. The bar, dock, menu, app grid and every settings panel are the
// desktop's own (OSMUND_FORM=phone, see Theme.phone). Loaded by shell.qml on phones only.
//
// Apps open on workspace 1. Workspace 2 stays empty, so going there shows home.
Scope {
    id: ph

    property var late: null            // Late.qml: quick panel, notifications, menu, app grid
    property bool locked: Quickshell.env("OSMUND_PHONE_VIEW") !== "home"     // starts locked; "home" is for tests and pictures
    property bool lockdownActive: false
    property bool shade: false
    property bool aboutOpen: false
    property bool settingsOpen: false
    property bool dialerOpen: false
    property bool messagesOpen: false
    property bool cameraOpen: false
    property bool keyboard: false
    property var screen: null
    readonly property bool appInFront: {
        const ws = Hyprland.focusedWorkspace;
        return !!ws && Hyprland.toplevels.values.some(t => t.workspace && t.workspace.id === ws.id);
    }

    onLockedChanged: ph.lockState()
    Component.onCompleted: { ph.comms = link; ph.lockState(); }
    function lockState() {
        if (ph.locked) { ph.shade = false; ph.keyboard = false; }
        FocusGuard.setLocked(ph.locked);
    }
    function lockNow() { ph.locked = true; }
    function lockdownNow() { ph.lockdownActive = true; ph.locked = true; }
    function goHome() {
        ph.shade = false;
        ph.keyboard = false;
        ph.closePanels();
        Hyprland.dispatch("workspace 2");
    }
    function closePanels() {
        if (!ph.late) return;
        ph.late.quick.close();
        ph.late.notify.open = false;
        ph.late.menu.open = false;
        ph.late.grid.open = false;
    }
    function openMenu(menuId) { if (ph.late) ph.late.menu.show(menuId || "root"); }
    function openApps() { if (ph.late) ph.late.grid.toggle(); }
    function openAi() { ph.shade = false; if (ph.late && ph.late.ai) ph.late.ai.open = true; }
    function openAiHub() { ph.shade = false; if (ph.late && ph.late.aiHub) ph.late.aiHub.open = true; }
    function openPilot() { ph.shade = false; if (ph.late && ph.late.pilot) ph.late.pilot.open = !ph.late.pilot.open; }
    function goBack() {
        if (ph.locked) return;
        if (ph.keyboard) { ph.keyboard = false; return; }
        if (ph.shade) { ph.shade = false; return; }
        if (ph.aboutOpen) { ph.aboutOpen = false; return; }
        if (ph.settingsOpen) { ph.settingsOpen = false; return; }
        if (ph.dialerOpen) { ph.dialerOpen = false; return; }
        if (ph.messagesOpen) { ph.messagesOpen = false; return; }
        if (ph.cameraOpen) { ph.cameraOpen = false; return; }
        if (ph.late) {
            if (ph.late.notify.open) { ph.late.notify.open = false; return; }
            if (ph.late.menu.open) { ph.late.menu.open = false; return; }
            if (ph.late.grid.open) { ph.late.grid.open = false; return; }
            if (ph.late.quick.section !== "") { ph.late.quick.close(); return; }
            if (ph.late.ai && ph.late.ai.open) { ph.late.ai.open = false; return; }
            if (ph.late.aiHub && ph.late.aiHub.open) { ph.late.aiHub.open = false; return; }
            if (ph.late.pilot && ph.late.pilot.open) { ph.late.pilot.open = false; return; }
        }
        if (ph.appInFront) Hyprland.dispatch("killactive");
    }
    function applyGesture(startX, startY, endX, endY, startedMs) {
        if (ph.locked) return;
        const g = GesturePhysics.classifyGesture({
            startX: startX,
            startY: startY,
            endX: endX,
            endY: endY,
            screenWidthDp: ph.screen ? ph.screen.width : 720,
            screenHeightDp: ph.screen ? ph.screen.height : 1560,
            durationMs: Math.max(1, Date.now() - startedMs),
            safeArea: ph.safeArea
        });
        if (!g.committed) return;
        if (g.action === "home") ph.goHome();
        else if (g.action === "overview") ph.openApps();
        else if (g.action === "notifications") ph.openPanel("notifications");
        else if (g.action === "quick-privacy") { ph.closePanels(); ph.shade = true; }
        else if (g.action === "back") ph.goBack();
    }
    function openPanel(name) {
        ph.shade = false;
        if (name === "about") { ph.aboutOpen = true; return; }
        if (name === "settings") { ph.settingsOpen = true; return; }
        if (name === "dialer") { ph.dialerOpen = true; return; }
        if (name === "messages") { ph.messagesOpen = true; return; }
        if (name === "camera") { ph.cameraOpen = true; return; }
        if (name === "ai") { ph.openAi(); return; }
        if (name === "aihub") { ph.openAiHub(); return; }
        if (name === "pilot") { ph.openPilot(); return; }
        if (!ph.late) return;
        if (name === "notifications") ph.late.notify.toggle(ph.screen);
        else ph.late.quick.toggle(name, ph.screen);
    }
    Connections {
        target: Hyprland
        // Whatever started it, an app opened from home moves to the apps' workspace
        function onRawEvent(event) {
            if (event.name === "openwindow" && String(event.data).split(",")[1] === "2") Hyprland.dispatch("movetoworkspace 1");
        }
    }
    IpcHandler {
        target: "mobile"
        function home(): void { if (!ph.locked) ph.goHome(); }
        function lock(): void { ph.lockNow(); }
        function lockdown(): void { ph.lockdownNow(); }
        function shade(): void { if (!ph.locked) ph.shade = !ph.shade; }
        function keyboard(): void { if (!ph.locked) ph.keyboard = !ph.keyboard; }
        function ai(): void { if (!ph.locked) ph.openAi(); }
        function aihub(): void { if (!ph.locked) ph.openAiHub(); }
        function pilot(): void { if (!ph.locked) ph.openPilot(); }
        function dialer(): void { if (!ph.locked) ph.dialerOpen = !ph.dialerOpen; }
        function settings(): void { if (!ph.locked) ph.settingsOpen = !ph.settingsOpen; }
        function messages(): void { if (!ph.locked) ph.messagesOpen = !ph.messagesOpen; }
        function camera(): void { if (!ph.locked) ph.cameraOpen = !ph.cameraOpen; }
    }

    // ---- Keyboard ------------------------------------------------------
    // Types into the shell's own text box when one is open, otherwise into the app in front through
    // osmund-wm. The compositor's keymap is UK, so these are UK key positions.
    readonly property var keyNames: ({
        " ": "space", "-": "minus", "=": "equal", ",": "comma", ".": "period", "/": "slash", ";": "semicolon", "'": "apostrophe",
        "[": "bracketleft", "]": "bracketright", "`": "grave", "#": "numbersign", "\\": "backslash",
        "!": "SHIFT,1", "\"": "SHIFT,2", "£": "SHIFT,3", "$": "SHIFT,4", "%": "SHIFT,5", "^": "SHIFT,6", "&": "SHIFT,7", "*": "SHIFT,8",
        "(": "SHIFT,9", ")": "SHIFT,0", "_": "SHIFT,minus", "+": "SHIFT,equal", "<": "SHIFT,comma", ">": "SHIFT,period", "?": "SHIFT,slash",
        ":": "SHIFT,semicolon", "@": "SHIFT,apostrophe", "{": "SHIFT,bracketleft", "}": "SHIFT,bracketright", "~": "SHIFT,numbersign", "|": "SHIFT,backslash"
    })
    function shellField() {
        if (!ph.late) return null;
        const l = ph.late;
        const from = l.menu.open ? l.menu.contentItem : l.grid.open ? l.grid.contentItem
            : l.quick.section !== "" ? l.quick.uiWindow.contentItem : null;
        const it = from ? from.Window.activeFocusItem : null;
        return it && it.echoMode !== undefined ? it : null;
    }
    function typeText(t) {
        const f = ph.shellField();
        if (f) { f.insert(f.cursorPosition, t); return; }
        const name = ph.keyNames[t] || (t !== t.toLowerCase() ? "SHIFT," + t.toLowerCase() : t);
        Hyprland.dispatch("sendshortcut " + (name.indexOf("SHIFT,") === 0 ? name : "," + name));
    }
    function eraseText() {
        const f = ph.shellField();
        if (f) { if (f.cursorPosition > 0) f.remove(f.cursorPosition - 1, f.cursorPosition); }
        else Hyprland.dispatch("sendshortcut ,BackSpace");
    }
    function enterText() {
        const f = ph.shellField();
        if (!f) { Hyprland.dispatch("sendshortcut ,Return"); return; }
        if (ph.late.menu.open) ph.late.menu.activate(ph.late.menu.results[ph.late.menu.selectedIndex]);
        else if (ph.late.grid.open) { if (ph.late.grid.tiles.length) ph.late.grid.launch(ph.late.grid.tiles[0]); }
        else f.accepted();
        ph.keyboard = false;
    }
    Connections {
        target: Theme
        function onFieldTapped() { ph.keyboard = true; }
    }
    Connections {
        target: FocusGuard
        function onLockRequested() { ph.lockNow(); }
    }

    // ---- Broken-screen areas (~/.config/osmund/display-safe-areas.json, shared with the desktop) ----
    property var safeArea: ({ enabled: true, insets: { top: 0, bottom: 0, left: 0, right: 0 }, dead_zones: [] })
    function applySafeArea(raw) {
        try {
            const p = JSON.parse(raw);
            const e = p && Array.isArray(p.displays) && p.displays.length ? p.displays[0] : p;
            if (!e || !(e.insets || e.dead_zones || typeof e.enabled === "boolean")) return;
            ph.safeArea = {
                enabled: e.enabled !== false,
                auto_collapse_dead_zones: e.auto_collapse_dead_zones !== false,
                insets: e.insets || { top: Number(e.top || 0), bottom: Number(e.bottom || 0), left: Number(e.left || 0), right: Number(e.right || 0) },
                dead_zones: Array.isArray(e.dead_zones) ? e.dead_zones : []
            };
        } catch (err) {}
    }
    readonly property var safeViewport: GesturePhysics.computeHealthyViewport(ph.screen ? ph.screen.width : 480, ph.screen ? ph.screen.height : 1040, ph.safeArea)
    FileView {
        path: Quickshell.env("HOME") + "/.config/osmund/display-safe-areas.json"
        printErrors: false
        watchChanges: true
        onFileChanged: reload()
        onLoaded: ph.applySafeArea(text())
    }
    // Requests from the local `osmund-mobile mcp`. Ignored while locked: it can never unlock.
    FileView {
        path: "/run/osmund/mobile-ipc-cmd.json"
        printErrors: false
        watchChanges: true
        onFileChanged: reload()
        onLoaded: {
            if (ph.locked) return;
            try {
                const cmd = JSON.parse(text());
                if (!cmd || typeof cmd.seq !== "number") return;
                if (typeof cmd.show_quick_settings === "boolean") ph.shade = cmd.show_quick_settings;
                if (typeof cmd.show_keyboard === "boolean") ph.keyboard = cmd.show_keyboard;
                if (cmd.show_app_launcher === true) ph.goHome();
                if (typeof cmd.dark === "boolean") Theme.saveLook(cmd.dark);
            } catch (e) {}
        }
    }

    // ---- Windows -------------------------------------------------------
    PanelWindow {
        id: homeWin
        screen: ph.screen
        anchors { top: true; bottom: true; left: true; right: true }
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.layer: WlrLayer.Bottom
        WlrLayershell.namespace: "osmund-home"
        color: Theme.c.bg
        PhoneHome {
            x: ph.safeViewport.x
            y: ph.safeViewport.y
            width: ph.safeViewport.width
            height: ph.safeViewport.height
            actions: ph.late ? ph.late.actions : null
            onSearch: ph.openMenu()
            onAllApps: ph.openApps()
            onPullDown: ph.shade = true
        }
    }

    // While an app is in front the dock gives way to a slim bar: close, home, keyboard
    PanelWindow {
        visible: ph.appInFront && !ph.locked
        screen: ph.screen
        anchors { bottom: true; left: true; right: true }
        implicitHeight: 44
        exclusiveZone: 44
        WlrLayershell.layer: WlrLayer.Top
        WlrLayershell.namespace: "osmund-nav"
        color: Theme.c.bg
        Rectangle { width: parent.width; height: 1; color: Theme.c.border }
        Row {
            anchors.fill: parent
            Repeater {
                model: [{ key: "close", say: "Close app" }, { key: "home", say: "Home" }, { key: "keyboard", say: "Keyboard" }]
                delegate: Item {
                    id: nav
                    required property var modelData
                    objectName: "nav-" + modelData.key
                    Accessible.role: Accessible.Button
                    Accessible.name: modelData.say
                    Accessible.onPressAction: nav.go()
                    function go() {
                        if (modelData.key === "home") ph.goHome();
                        else if (modelData.key === "keyboard") ph.keyboard = !ph.keyboard;
                        else Hyprland.dispatch("killactive");
                    }
                    width: parent.width / 3
                    height: 44
                    Rectangle {
                        anchors.centerIn: parent
                        width: 72; height: 34; radius: Theme.radiusMd
                        color: navMa.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : "transparent"
                    }
                    OsmundMark { visible: nav.modelData.key === "home"; anchors.centerIn: parent; size: 26 }
                    Glyph {
                        visible: nav.modelData.key !== "home"
                        anchors.centerIn: parent
                        name: nav.modelData.key
                        size: 22
                        ink: nav.modelData.key === "keyboard" && ph.keyboard ? Theme.c.accent : Theme.c.muted
                    }
                    MouseArea { id: navMa; anchors.fill: parent; onClicked: nav.go() }
                }
            }
        }
    }

    PanelWindow {
        visible: ph.shade && !ph.locked
        screen: ph.screen
        anchors { top: true; bottom: true; left: true; right: true }
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.layer: WlrLayer.Overlay
        WlrLayershell.namespace: "osmund-shade"
        color: Theme.scrim
        MouseArea { anchors.fill: parent; onClicked: ph.shade = false }
        PhoneShade {
            x: ph.safeViewport.x + 8
            y: ph.safeViewport.y + 8
            width: ph.safeViewport.width - 16
            keyboardOn: ph.keyboard
            onPanelRequested: name => ph.openPanel(name)
            onKeyboardRequested: { ph.shade = false; ph.keyboard = !ph.keyboard; }
            onLockRequested: ph.lockNow()
            onCloseRequested: ph.shade = false
        }
    }

    PanelWindow {
        visible: ph.aboutOpen && !ph.locked
        screen: ph.screen
        anchors { top: true; bottom: true; left: true; right: true }
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.layer: WlrLayer.Overlay
        WlrLayershell.namespace: "osmund-about"
        color: Theme.scrim
        MouseArea { anchors.fill: parent; onClicked: ph.aboutOpen = false }
        PhoneAboutSection {
            x: ph.safeViewport.x + 8
            y: ph.safeViewport.y + 16
            width: ph.safeViewport.width - 16
            onCloseRequested: ph.aboutOpen = false
        }
    }

    PanelWindow {
        visible: ph.dialerOpen && !ph.locked
        screen: ph.screen
        anchors { top: true; bottom: true; left: true; right: true }
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.layer: WlrLayer.Overlay
        WlrLayershell.namespace: "osmund-dialer"
        color: Theme.c.bg
        MouseArea { anchors.fill: parent; onClicked: ph.dialerOpen = false }
        PhoneDialer {
            x: ph.safeViewport.x + 8
            y: ph.safeViewport.y + 16
            width: ph.safeViewport.width - 16
            height: ph.safeViewport.height - 32
            comms: ph.comms
            onCloseRequested: ph.dialerOpen = false
            onMessageRequested: number => { ph.dialerOpen = false; ph.messagesOpen = true; shellMessages.open(number); }
        }
    }

    PanelWindow {
        visible: ph.messagesOpen && !ph.locked
        screen: ph.screen
        anchors { top: true; bottom: true; left: true; right: true }
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.layer: WlrLayer.Overlay
        WlrLayershell.namespace: "osmund-messages"
        color: Theme.c.bg
        MouseArea { anchors.fill: parent; onClicked: ph.messagesOpen = false }
        PhoneMessages {
            id: shellMessages
            x: ph.safeViewport.x + 8
            y: ph.safeViewport.y + 16
            width: ph.safeViewport.width - 16
            height: ph.safeViewport.height - 32
            comms: ph.comms
            onCloseRequested: ph.messagesOpen = false
        }
    }

    // Calls, texts and contacts, and the call itself over everything, locked or not
    PhoneComms { id: link; onPhaseChanged: ph.callPhase = link.phase; onHiddenChanged: ph.callHidden = link.hidden }
    property var comms: null
    property string callPhase: ""
    property bool callHidden: false
    PanelWindow {
        visible: ph.callPhase !== "" && !ph.callHidden
        screen: ph.screen
        anchors { top: true; bottom: true; left: true; right: true }
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.layer: WlrLayer.Overlay
        WlrLayershell.namespace: "osmund-call"
        color: Theme.c.bg
        PhoneCall { x: ph.safeViewport.x; y: ph.safeViewport.y; width: ph.safeViewport.width; height: ph.safeViewport.height; comms: ph.comms }
    }

    PanelWindow {
        visible: ph.settingsOpen && !ph.locked
        screen: ph.screen
        anchors { top: true; bottom: true; left: true; right: true }
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.layer: WlrLayer.Overlay
        WlrLayershell.namespace: "osmund-settings"
        color: Theme.scrim
        MouseArea { anchors.fill: parent; onClicked: ph.settingsOpen = false }
        PhoneSettings {
            x: ph.safeViewport.x + 8
            y: ph.safeViewport.y + 12
            width: ph.safeViewport.width - 16
            onCloseRequested: ph.settingsOpen = false
            onOpenAboutRequested: ph.aboutOpen = true
        }
    }

    PanelWindow {
        visible: ph.cameraOpen && !ph.locked
        screen: ph.screen
        anchors { top: true; bottom: true; left: true; right: true }
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.layer: WlrLayer.Overlay
        WlrLayershell.namespace: "osmund-camera"
        color: Theme.scrim
        MouseArea { anchors.fill: parent; onClicked: ph.cameraOpen = false }
        PhoneCamera {
            x: ph.safeViewport.x + 8
            y: ph.safeViewport.y + 12
            width: ph.safeViewport.width - 16
            onCloseRequested: ph.cameraOpen = false
        }
    }

    PanelWindow {
        id: keysWin
        visible: ph.keyboard && !ph.locked
        screen: ph.screen
        anchors { bottom: true; left: true; right: true }
        implicitHeight: keys.implicitHeight
        exclusiveZone: ph.appInFront ? implicitHeight : 0
        exclusionMode: ph.appInFront ? ExclusionMode.Normal : ExclusionMode.Ignore
        WlrLayershell.layer: WlrLayer.Overlay
        WlrLayershell.namespace: "osmund-keyboard"
        WlrLayershell.keyboardFocus: WlrKeyboardFocus.None
        color: Theme.c.bg
        TouchKeyboard {
            id: keys
            anchors.fill: parent
            onKeyPressed: text => ph.typeText(text)
            onBackspacePressed: ph.eraseText()
            onEnterPressed: ph.enterText()
            onHideRequested: ph.keyboard = false
        }
        // Tapping keys must not count as a click outside the panel being typed into
        Component.onCompleted: FocusGuard.addPassWindow(keysWin)
        Component.onDestruction: FocusGuard.removePassWindow(keysWin)
    }

    PanelWindow {
        visible: ph.locked
        screen: ph.screen
        anchors { top: true; bottom: true; left: true; right: true }
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.layer: WlrLayer.Overlay
        WlrLayershell.namespace: "osmund-lock"
        WlrLayershell.keyboardFocus: ph.locked ? WlrKeyboardFocus.Exclusive : WlrKeyboardFocus.None
        color: Theme.c.bg
        PhoneLock {
            x: ph.safeViewport.x
            y: ph.safeViewport.y
            width: ph.safeViewport.width
            height: ph.safeViewport.height
            visible: ph.locked
            lockdownActive: ph.lockdownActive
            onUnlocked: { ph.locked = false; ph.lockdownActive = false; ph.goHome(); }
        }
    }

    // System gestures sit on the overlay layer, above apps and panels, and stay off the lock screen.
    // Top and bottom strips own the corners so a pull-down or Home swipe wins over Back.
    readonly property int gestureEdge: GesturePhysics.EDGE_THRESHOLD_DP
    PanelWindow {
        visible: !ph.locked
        screen: ph.screen
        anchors { top: true; left: true; right: true }
        margins { top: ph.safeViewport.y; left: ph.safeViewport.x; right: (ph.screen ? ph.screen.width : 720) - ph.safeViewport.x - ph.safeViewport.width }
        implicitHeight: ph.gestureEdge
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.layer: WlrLayer.Overlay
        WlrLayershell.namespace: "osmund-gesture-top"
        color: "transparent"
        MouseArea {
            objectName: "gesture-top"
            anchors.fill: parent
            property real sx: 0
            property real sy: 0
            property real started: 0
            onPressed: m => { sx = m.x; sy = m.y; started = Date.now(); }
            onReleased: m => ph.applyGesture(ph.safeViewport.x + sx, ph.safeViewport.y + sy, ph.safeViewport.x + m.x, ph.safeViewport.y + m.y, started)
        }
    }
    PanelWindow {
        visible: !ph.locked
        screen: ph.screen
        anchors { bottom: true; left: true; right: true }
        margins { bottom: (ph.screen ? ph.screen.height : 1560) - ph.safeViewport.y - ph.safeViewport.height; left: ph.safeViewport.x; right: (ph.screen ? ph.screen.width : 720) - ph.safeViewport.x - ph.safeViewport.width }
        implicitHeight: ph.gestureEdge
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.layer: WlrLayer.Overlay
        WlrLayershell.namespace: "osmund-gesture-bottom"
        color: "transparent"
        MouseArea {
            objectName: "gesture-bottom"
            anchors.fill: parent
            property real sx: 0
            property real sy: 0
            property real started: 0
            onPressed: m => { sx = m.x; sy = m.y; started = Date.now(); }
            onReleased: m => ph.applyGesture(ph.safeViewport.x + sx, ph.safeViewport.y + ph.safeViewport.height - ph.gestureEdge + sy, ph.safeViewport.x + m.x, ph.safeViewport.y + ph.safeViewport.height - ph.gestureEdge + m.y, started)
        }
    }
    PanelWindow {
        visible: !ph.locked
        screen: ph.screen
        anchors { top: true; bottom: true; left: true }
        margins { top: ph.safeViewport.y + ph.gestureEdge; bottom: (ph.screen ? ph.screen.height : 1560) - ph.safeViewport.y - ph.safeViewport.height + ph.gestureEdge; left: ph.safeViewport.x }
        implicitWidth: ph.gestureEdge
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.layer: WlrLayer.Overlay
        WlrLayershell.namespace: "osmund-gesture-left"
        color: "transparent"
        MouseArea {
            objectName: "gesture-left"
            anchors.fill: parent
            property real sx: 0
            property real sy: 0
            property real started: 0
            onPressed: m => { sx = m.x; sy = m.y; started = Date.now(); }
            onReleased: m => ph.applyGesture(ph.safeViewport.x + sx, ph.safeViewport.y + ph.gestureEdge + sy, ph.safeViewport.x + m.x, ph.safeViewport.y + ph.gestureEdge + m.y, started)
        }
    }
    PanelWindow {
        visible: !ph.locked
        screen: ph.screen
        anchors { top: true; bottom: true; right: true }
        margins { top: ph.safeViewport.y + ph.gestureEdge; bottom: (ph.screen ? ph.screen.height : 1560) - ph.safeViewport.y - ph.safeViewport.height + ph.gestureEdge; right: (ph.screen ? ph.screen.width : 720) - ph.safeViewport.x - ph.safeViewport.width }
        implicitWidth: ph.gestureEdge
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.layer: WlrLayer.Overlay
        WlrLayershell.namespace: "osmund-gesture-right"
        color: "transparent"
        MouseArea {
            objectName: "gesture-right"
            anchors.fill: parent
            property real sx: 0
            property real sy: 0
            property real started: 0
            onPressed: m => { sx = m.x; sy = m.y; started = Date.now(); }
            onReleased: m => ph.applyGesture(ph.safeViewport.x + ph.safeViewport.width - ph.gestureEdge + sx, ph.safeViewport.y + ph.gestureEdge + sy, ph.safeViewport.x + ph.safeViewport.width - ph.gestureEdge + m.x, ph.safeViewport.y + ph.gestureEdge + m.y, started)
        }
    }

    // Broken parts of the screen: black, and touches there go nowhere
    Variants {
        model: ph.safeArea.enabled ? ph.safeArea.dead_zones : []
        PanelWindow {
            required property var modelData
            screen: ph.screen
            anchors { top: true; left: true }
            margins { left: Number(modelData.x || 0); top: Number(modelData.y || 0) }
            implicitWidth: Number(modelData.width !== undefined ? modelData.width : (modelData.w || 1))
            implicitHeight: Number(modelData.height !== undefined ? modelData.height : (modelData.h || 1))
            exclusionMode: ExclusionMode.Ignore
            WlrLayershell.layer: WlrLayer.Overlay
            WlrLayershell.namespace: "osmund-dead-zone"
            color: modelData.mask_black === false ? "transparent" : "black"
            MouseArea {
                objectName: "dead-zone-mask"
                Accessible.role: Accessible.Pane
                Accessible.name: "Masked broken screen area"
                anchors.fill: parent
                hoverEnabled: true
                preventStealing: true
                onPressed: mouse => { mouse.accepted = true; }
            }
        }
    }
}
