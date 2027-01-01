import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import QtQuick
import qs.controls
import qs.panels
import qs.theme

// A monitor that is broken in part: the black over what is broken, on every screen; the page to mark it on (DamagePage);
// and the question that takes it back unless somebody says it is right. `osmund-screen-damage` keeps the marks, makes room
// and goes back by itself after 15 seconds, even if this shell is gone by then. The phone has PhoneDamage instead.
Scope {
    id: sd
    property bool on: true             // false where another page does this
    property var screen: null
    property bool open: false
    property bool asking: false
    property string problem: ""
    readonly property string name: sd.screen ? String(sd.screen.name) : ""
    // Of the screen: the window has no size before it shows
    readonly property int wide: sd.screen ? sd.screen.width : 1920
    readonly property int high: sd.screen ? sd.screen.height : 1080

    function start(screen) {
        if (!screen || sd.asking || soon.running) return;
        sd.screen = screen;
        sd.problem = "";
        const was = DisplaySafeArea.marksOn(sd.name, sd.wide, sd.high);
        marking.start(was.zones, was.choice);
        sd.open = true;
    }
    function close() { sd.open = false; }

    // ---- Black, on every screen
    Variants {
        model: sd.on ? Quickshell.screens : []
        Scope {
            id: one
            required property var modelData
            // Not while it is being marked: what is under it has to show
            readonly property bool off: sd.open && one.modelData.name === sd.name
            readonly property var black: DisplaySafeArea.blackOn(one.off ? "" : one.modelData.name, one.modelData.width, one.modelData.height)
            DeadPatches { screen: one.modelData; pieces: one.black.pieces }
            Variants {
                model: ["top", "bottom", "left", "right"]
                PanelWindow {
                    required property string modelData
                    readonly property int deep: one.black.insets[modelData]
                    screen: one.modelData
                    visible: deep > 0
                    anchors { top: modelData !== "bottom"; bottom: modelData !== "top"; left: modelData !== "right"; right: modelData !== "left" }
                    implicitWidth: Math.max(1, deep)
                    implicitHeight: Math.max(1, deep)
                    exclusionMode: ExclusionMode.Ignore
                    WlrLayershell.namespace: "osmund-dead-zone"
                    WlrLayershell.layer: WlrLayer.Overlay
                    color: "black"
                }
            }
        }
    }

    // ---- The page
    PanelWindow {
        id: page
        screen: sd.screen || (Quickshell.screens.length ? Quickshell.screens[0] : null)
        visible: sd.open
        anchors { top: true; bottom: true; left: true; right: true }
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.namespace: "osmund-screen-damage"
        WlrLayershell.layer: WlrLayer.Overlay
        WlrLayershell.keyboardFocus: sd.open ? WlrKeyboardFocus.Exclusive : WlrKeyboardFocus.None
        color: "black"
        onVisibleChanged: if (page.visible) keys.forceActiveFocus()
        FocusScope {
            id: keys
            anchors.fill: parent
            focus: true
            Keys.onEscapePressed: sd.close()
            Keys.onReturnPressed: marking.tryOut()
            Keys.onEnterPressed: marking.tryOut()
            Keys.onPressed: ev => {
                const dx = ev.key === Qt.Key_Left ? -1 : ev.key === Qt.Key_Right ? 1 : 0, dy = ev.key === Qt.Key_Up ? -1 : ev.key === Qt.Key_Down ? 1 : 0;
                if (ev.key === Qt.Key_Z && (ev.modifiers & Qt.ControlModifier)) marking.undo();
                else if ((dx || dy) && (marking.tool === "line" || marking.tool === "point")) marking.nudge(dx, dy);
                else return;
                ev.accepted = true;
            }
            DamagePage {
                id: marking
                anchors.fill: parent
                open: sd.open
                screenW: sd.wide
                screenH: sd.high
                measure: (area, reach) => DisplaySafeArea.weigh(area, sd.wide, sd.high, reach)
                onTryRequested: area => sd.tryOut(area)
                onCloseRequested: sd.close()
            }
        }
    }
    // osmund-wm shows only the good part otherwise. It ends by itself when nobody asks for it any more
    Timer { interval: 2000; repeat: true; triggeredOnStart: true; running: sd.open && DisplaySafeArea.session.indexOf("osmund_wm_") === 0; onTriggered: Quickshell.execDetached(["hyprctl", "dispatch", "safearea", "whole", sd.name]) }

    // ---- Trying it
    property real until: 0
    property int seconds: 15
    function tryOut(area) {
        sd.problem = "";
        attempt.command = ["osmund-screen-damage", "try", sd.name, String(sd.wide), String(sd.high), JSON.stringify(area)];
        attempt.running = true;
    }
    Process {
        id: attempt
        stderr: StdioCollector { id: why }
        onExited: (code, status) => {
            sd.open = false;
            if (code !== 0) { sd.problem = (code === 3 ? "Too little of the screen would be left. Mark less." : why.text.trim()) || "It didn't work, and nothing was changed."; sd.asking = false; return; }
            sd.until = Date.now() + 15000;
            sd.seconds = 15;
            soon.restart();
        }
    }
    // When the page has gone: closing, it would take the keyboard with it, and Enter and Escape would do nothing
    Timer { id: soon; interval: 250; onTriggered: sd.asking = true }
    Process {
        id: answer
        stderr: StdioCollector { id: whyNot }
        onExited: (code, status) => { if (code !== 0) sd.problem = whyNot.text.trim() || "That could not be kept."; }
    }
    function say(word) {
        if (!sd.asking) return;
        sd.asking = false;
        answer.command = ["osmund-screen-damage", word, sd.name];
        answer.running = true;
    }
    Timer { interval: 200; running: sd.asking; repeat: true; onTriggered: { sd.seconds = Math.max(0, Math.ceil((sd.until - Date.now()) / 1000)); if (sd.seconds === 0) sd.asking = false; } }

    // ---- Can you see this? In the part that is left, clear of every mark. Enter and Escape answer it unseen
    PanelWindow {
        id: ask
        readonly property var room: {
            const w = ask.screen ? ask.screen.width : 1920, h = ask.screen ? ask.screen.height : 1080;
            if (sd.problem !== "") return { x: 0, y: 0, width: w, height: h };
            return DisplaySafeArea.enforced(sd.name) ? { x: 0, y: 0, width: w, height: h } : marking.calm;
        }
        screen: page.screen
        visible: sd.asking || sd.problem !== ""
        anchors { top: true; left: true }
        margins { left: ask.room.x + Math.round((ask.room.width - ask.implicitWidth) / 2); top: ask.room.y + Math.round((ask.room.height - ask.implicitHeight) / 2) }
        implicitWidth: Math.min(ask.room.width - 16, 440)
        implicitHeight: words.height + 84
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.namespace: "osmund-screen-damage"
        WlrLayershell.layer: WlrLayer.Overlay
        WlrLayershell.keyboardFocus: ask.visible ? WlrKeyboardFocus.Exclusive : WlrKeyboardFocus.None
        color: "transparent"
        onVisibleChanged: if (ask.visible) card.forceActiveFocus()
        Rectangle {
            id: card
            anchors.fill: parent
            radius: Theme.radiusLg
            color: Theme.c.surface
            border.width: 2
            border.color: Theme.c.accent
            focus: true
            function yes() { if (sd.asking) sd.say("keep"); else sd.problem = ""; }
            function no() { if (sd.asking) sd.say("back"); else sd.problem = ""; }
            Keys.onReturnPressed: card.yes()
            Keys.onEnterPressed: card.yes()
            Keys.onEscapePressed: card.no()
            objectName: "screen-damage-ask"
            Accessible.role: Accessible.Dialog
            Accessible.name: head.text
            Column {
                id: words
                x: Theme.space4
                y: Theme.space4
                width: parent.width - 2 * Theme.space4
                spacing: Theme.space1
                Text { id: head; width: parent.width; wrapMode: Text.WordWrap; text: sd.asking ? "Is the damage covered?" : "The screen is as it was"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textLg; font.weight: Font.Bold }
                Text { width: parent.width; wrapMode: Text.WordWrap; text: sd.asking ? "And can you reach everything? It goes back in " + sd.seconds + (sd.seconds === 1 ? " second" : " seconds") + ". Enter keeps it, Escape takes it back." : sd.problem; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd }
            }
            ObButton { visible: sd.asking; semanticId: "damage-no"; x: Theme.space4; anchors.bottom: parent.bottom; anchors.bottomMargin: Theme.space4; width: Math.floor((parent.width - 2 * Theme.space4 - Theme.space3) / 2); text: "Take it back"; onClicked: card.no() }
            ObButton { semanticId: "damage-yes"; anchors.right: parent.right; anchors.rightMargin: Theme.space4; anchors.bottom: parent.bottom; anchors.bottomMargin: Theme.space4; width: Math.floor((parent.width - 2 * Theme.space4 - Theme.space3) / 2); kind: "primary"; text: sd.asking ? "Keep it" : "Close"; onClicked: card.yes() }
        }
    }
}
