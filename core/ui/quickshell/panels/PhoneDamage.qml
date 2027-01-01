import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import QtQuick
import qs.controls
import qs.theme
import "GesturePhysics.js" as GesturePhysics

// A screen that is broken in part. This holds the black windows over what is broken; the page where it is marked (DamagePage.qml); and the question that takes a
// change back unless someone says they can see it. What is marked is kept by DisplaySafeArea.
Scope {
    id: damage
    property bool locked: false
    property bool open: false
    property bool asking: false
    signal said(string words)
    signal home()
    signal back()
    onLockedChanged: if (damage.locked) damage.open = false
    onOpenChanged: damage.tellButtons()
    onAskingChanged: damage.tellButtons()

    readonly property alias zones: marking.zones
    readonly property alias usable: marking.usable
    function start() { marking.start(DisplaySafeArea.saved.dead_zones, DisplaySafeArea.saved.choice); damage.open = true; }

    // ---- Trying it out
    property real until: 0
    property int seconds: 15
    function tryOut(area) {
        DisplaySafeArea.trying = Object.assign({ touch_works: DisplaySafeArea.saved.touch_works }, area);
        damage.until = Date.now() + 15000;
        damage.seconds = 15;
        damage.asking = true;
        damage.open = false;
    }
    function yes() {
        if (!damage.asking) return;
        const kept = DisplaySafeArea.trying;
        damage.asking = false;
        DisplaySafeArea.trying = null;
        if (kept) DisplaySafeArea.keep(kept);
        damage.said("Kept. The pull-down turns it on and off");
    }
    function no() {
        if (!damage.asking) return;
        damage.asking = false;
        DisplaySafeArea.trying = null;
        damage.said("The screen is as it was");
    }
    Timer {
        interval: 200
        running: damage.asking
        repeat: true
        onTriggered: { damage.seconds = Math.max(0, Math.ceil((damage.until - Date.now()) / 1000)); if (damage.seconds === 0) damage.no(); }
    }
    // One press, from the pull-down or a side button
    function flip() {
        damage.asking = false;
        damage.open = false;
        DisplaySafeArea.flip();
        damage.said(!DisplaySafeArea.saved.enabled ? "The whole screen is in use" : DisplaySafeArea.part.clamped ? "Too little of the screen is left. Mark less" : "Only the good part is in use");
    }

    // ---- The side buttons answer too, for when the broken part is where the controls are. osmund-mobile-keys looks
    // at this file; it only counts for a few seconds, so a shell that ends never leaves the power button without its job
    function tellButtons() { askFile.setText(JSON.stringify({ until: damage.open || damage.asking ? Date.now() + 5000 : 0 }) + "\n"); nudgeFile.reload(); }
    FileView { id: askFile; path: Quickshell.env("XDG_RUNTIME_DIR") + "/ask.json"; printErrors: false }
    // A path whose changes our engine doesn't follow: on /dev/null it would wake for every program that throws words away
    FileView { id: nudgeFile; path: "/proc/self/comm"; printErrors: false }
    Timer { interval: 2000; running: damage.open || damage.asking; repeat: true; onTriggered: damage.tellButtons() }
    function button(name) {
        if (damage.asking) { if (name === "power") damage.no(); else damage.yes(); }
        else if (!damage.open) return;
        else if (name === "power") damage.open = false;
        else if (name === "up") marking.tryOut();
        else marking.atBottom = !marking.atBottom;
    }

    // ---- The bad part, in black
    Variants {
        model: ["top", "bottom", "left", "right"]
        PanelWindow {
            id: mask
            required property string modelData
            readonly property int deep: modelData === "top" ? DisplaySafeArea.top : modelData === "bottom" ? DisplaySafeArea.bottom : modelData === "left" ? DisplaySafeArea.left : DisplaySafeArea.right
            visible: deep > 0
            anchors { top: modelData !== "bottom"; bottom: modelData !== "top"; left: modelData !== "right"; right: modelData !== "left" }
            implicitWidth: Math.max(1, deep)
            implicitHeight: Math.max(1, deep)
            exclusionMode: ExclusionMode.Ignore
            WlrLayershell.namespace: "osmund-dead-zone"
            WlrLayershell.layer: WlrLayer.Overlay
            color: "black"
            // Nothing here opens or presses anything. Where touch still works it can be let do the gestures
            MouseArea {
                objectName: "dead-zone-" + mask.modelData
                Accessible.role: Accessible.Pane
                Accessible.name: "Broken part of the screen"
                anchors.fill: parent
                preventStealing: true
                property real fromX: 0
                property real fromY: 0
                onPressed: m => { fromX = m.x; fromY = m.y; }
                onReleased: m => {
                    if (!DisplaySafeArea.now.touch_works || damage.locked) return;
                    const up = fromY - m.y, side = Math.abs(m.x - fromX);
                    if (up > 60 && up > side) damage.home();
                    else if (side > 60 && side > Math.abs(up)) damage.back();
                }
            }
        }
    }

    // A patch, a line or a spot inside the part: black just where it was painted, over everything, and out of the way of
    // the finger. Small ones let a tap through, or one dead pixel would swallow it
    Variants {
        model: DisplaySafeArea.pieces
        PanelWindow {
            id: patch
            required property var modelData
            anchors { top: true; left: true }
            margins { left: modelData.round.x; top: modelData.round.y }
            implicitWidth: modelData.round.width
            implicitHeight: modelData.round.height
            exclusionMode: ExclusionMode.Ignore
            WlrLayershell.namespace: "osmund-dead-patch"
            WlrLayershell.layer: WlrLayer.Overlay
            color: "transparent"
            mask: Region {}
            Item {
                objectName: "dead-patch-" + patch.modelData.kind
                Accessible.role: Accessible.Pane
                Accessible.name: "Broken part of the screen"
                anchors.fill: parent
                Repeater {
                    model: patch.modelData.rects
                    delegate: Rectangle { required property var modelData; x: modelData.x - patch.modelData.round.x; y: modelData.y - patch.modelData.round.y; width: modelData.width; height: modelData.height; color: "black" }
                }
            }
        }
    }
    // What takes the taps on a patch: nothing to see, and no more than a few for each
    Variants {
        model: DisplaySafeArea.pieces.filter(p => p.kind === "patch").reduce((all, p) => all.concat(damage.covers(p)), [])
        PanelWindow {
            id: cover
            required property var modelData
            anchors { top: true; left: true }
            margins { left: modelData.x; top: modelData.y }
            implicitWidth: modelData.width
            implicitHeight: modelData.height
            exclusionMode: ExclusionMode.Ignore
            WlrLayershell.namespace: "osmund-dead-patch"
            WlrLayershell.layer: WlrLayer.Overlay
            color: "transparent"
            MouseArea { objectName: "dead-zone-patch"; Accessible.role: Accessible.Pane; Accessible.name: "Broken part of the screen"; anchors.fill: parent; preventStealing: true }
        }
    }
    // A painted shape as at most eight rectangles: its own when it has no more, or else one for each slice of it
    function covers(piece) {
        if (piece.rects.length <= 8) return piece.rects;
        const out = [], tall = piece.round.height / 8;
        for (let i = 0; i < 8; i++) {
            const from = Math.floor(piece.round.y + i * tall), to = Math.floor(piece.round.y + (i + 1) * tall), here = piece.rects.filter(r => r.y < to && r.y + r.height > from);
            if (here.length === 0 || to <= from) continue;
            // Not Math.min.apply: osmund-shell gives undefined for it, and then far too much beside the patch takes no tap
            let x = here[0].x, x1 = x;
            for (let k = 0; k < here.length; k++) { x = Math.min(x, here[k].x); x1 = Math.max(x1, here[k].x + here[k].width); }
            out.push({ x: x, y: from, width: x1 - x, height: to - from });
        }
        return out;
    }

    // The bars keep apps out of the top and the bottom. This does it for the sides, behind everything, where it is no
    // concern of the bars
    Variants {
        model: ["left", "right"]
        PanelWindow {
            required property string modelData
            readonly property int deep: modelData === "left" ? DisplaySafeArea.left : DisplaySafeArea.right
            visible: deep > 0
            anchors { top: true; bottom: true; left: modelData === "left"; right: modelData === "right" }
            implicitWidth: Math.max(1, deep)
            exclusiveZone: deep
            WlrLayershell.namespace: "osmund-dead-zone"
            WlrLayershell.layer: WlrLayer.Background
            color: "black"
        }
    }

    PanelWindow {
        visible: damage.open
        anchors { top: true; bottom: true; left: true; right: true }
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.namespace: "osmund-phone-damage"
        WlrLayershell.layer: WlrLayer.Overlay
        color: "black"
        DamagePage {
            id: marking
            anchors.fill: parent
            open: damage.open
            screenW: DisplaySafeArea.screenW
            screenH: DisplaySafeArea.screenH
            topFree: Theme.phoneBarH
            measure: (area, reach) => DisplaySafeArea.measure(area, reach, 0)
            onTryRequested: area => damage.tryOut(area)
            onSaid: words => damage.said(words)
            onCloseRequested: damage.open = false
        }
    }

    // ---- Can you see this?
    PanelWindow {
        id: ask
        readonly property int wide: Math.min(DisplaySafeArea.partW - 16, 456)
        visible: damage.asking && !damage.locked
        anchors { top: true; left: true }
        margins { left: DisplaySafeArea.left + Math.round((DisplaySafeArea.partW - ask.wide) / 2); top: DisplaySafeArea.top + DisplaySafeArea.beside(Math.round((DisplaySafeArea.partH - 188) / 2), 188, 44, DisplaySafeArea.partH) }
        implicitWidth: ask.wide
        implicitHeight: 188
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.namespace: "osmund-phone-damage-ask"
        WlrLayershell.layer: WlrLayer.Overlay
        color: "transparent"
        Rectangle {
            anchors.fill: parent
            radius: Theme.radiusLg
            color: Theme.c.surface
            border.width: 2
            border.color: Theme.c.accent
            MouseArea { anchors.fill: parent }
            Column {
                x: 16
                y: 14
                width: parent.width - 32
                spacing: 6
                Text { width: parent.width; text: "Is the damage covered?"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textLg; font.weight: Font.Bold; elide: Text.ElideRight }
                Text { width: parent.width; height: 60; wrapMode: Text.WordWrap; maximumLineCount: 3; text: "And can you reach everything? It goes back in " + damage.seconds + (damage.seconds === 1 ? " second" : " seconds") + ". The volume buttons keep it too, and the power button takes it back."; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd }
            }
            ObButton { semanticId: "damage-no"; x: 16; anchors.bottom: parent.bottom; anchors.bottomMargin: 14; width: Math.floor((parent.width - 44) / 2); height: Theme.controlH; text: "Take it back"; onClicked: damage.no() }
            ObButton { semanticId: "damage-yes"; anchors.right: parent.right; anchors.rightMargin: 16; anchors.bottom: parent.bottom; anchors.bottomMargin: 14; width: Math.floor((parent.width - 44) / 2); height: Theme.controlH; kind: "primary"; text: "Keep it"; onClicked: damage.yes() }
        }
    }
}
