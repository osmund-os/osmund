import Quickshell
import Quickshell.Wayland
import QtQuick

// What is broken inside the part of a screen that is in use: `pieces` as DisplaySafeArea gives them, { kind, round, rects }.
Scope {
    id: root
    property var screen: Quickshell.screens.length ? Quickshell.screens[0] : null
    property var pieces: []
    property bool block: true          // false: a patch lets taps through as well

    // A patch, a line or a spot inside the part: black just where it was painted, over everything, and out of the way of
    // the finger. Small ones let a tap through, or one dead pixel would swallow it
    Variants {
        model: root.pieces
        PanelWindow {
            id: patch
            screen: root.screen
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
        model: (root.block ? root.pieces : []).filter(p => p.kind === "patch").reduce((all, p) => all.concat(root.covers(p)), [])
        PanelWindow {
            id: cover
            screen: root.screen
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
}
