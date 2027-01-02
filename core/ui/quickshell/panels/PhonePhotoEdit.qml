import QtQuick
import qs.controls
import qs.theme

// Turning a picture and cutting it to a part of it. Nothing happens to the picture itself: Save makes a copy.
Rectangle {
    id: edit
    objectName: "photo-edit"
    Accessible.role: Accessible.Pane
    Accessible.name: "Turn and crop"
    property string source: ""
    property real wide: 1              // the picture as it fits the screen
    property real high: 1
    property bool busy: false
    signal saved(int quarters, var part)
    signal closed()
    color: "#000000"       // lint-ok: pictures are looked at on black
    MouseArea { anchors.fill: parent }

    property int quarters: 0
    // The part that stays, as shares of the picture as it is turned
    property real cutX: 0
    property real cutY: 0
    property real cutW: 1
    property real cutH: 1
    function begin() { edit.quarters = 0; edit.all(); edit.busy = false; }
    function all() { edit.cutX = 0; edit.cutY = 0; edit.cutW = 1; edit.cutH = 1; }
    readonly property bool changed: edit.quarters !== 0 || edit.cutW < 0.999 || edit.cutH < 0.999
    function turn() {
        // What was cut stays cut: its left is at the top now
        const x = edit.cutX, y = edit.cutY, w = edit.cutW, h = edit.cutH;
        edit.quarters = (edit.quarters + 1) % 4;
        edit.cutX = 1 - y - h;
        edit.cutY = x;
        edit.cutW = h;
        edit.cutH = w;
    }

    Item {
        id: room
        x: 24
        y: 76
        width: parent.width - 48
        height: parent.height - 76 - 100
        readonly property bool side: edit.quarters % 2 === 1
        readonly property real k: Math.min(room.width / Math.max(1, room.side ? edit.high : edit.wide), room.height / Math.max(1, room.side ? edit.wide : edit.high))
        Item {
            id: box
            anchors.centerIn: parent
            width: Math.round((room.side ? edit.high : edit.wide) * room.k)
            height: Math.round((room.side ? edit.wide : edit.high) * room.k)
            Image { anchors.centerIn: parent; width: Math.round(edit.wide * room.k); height: Math.round(edit.high * room.k); rotation: edit.quarters * 90; source: edit.source; cache: false }
            Text { visible: edit.source === ""; anchors.centerIn: parent; text: "Opening"; color: "white"; font.family: Theme.font; font.pixelSize: Theme.text }
            // What goes is dark
            Rectangle { width: parent.width; height: frame.y; color: "#a0000000" }       // lint-ok: over a picture
            Rectangle { y: frame.y + frame.height; width: parent.width; height: parent.height - y; color: "#a0000000" }       // lint-ok: over a picture
            Rectangle { y: frame.y; width: frame.x; height: frame.height; color: "#a0000000" }       // lint-ok: over a picture
            Rectangle { y: frame.y; x: frame.x + frame.width; width: parent.width - x; height: frame.height; color: "#a0000000" }       // lint-ok: over a picture
            Rectangle {
                id: frame
                x: Math.round(edit.cutX * box.width)
                y: Math.round(edit.cutY * box.height)
                width: Math.round(edit.cutW * box.width)
                height: Math.round(edit.cutH * box.height)
                color: "transparent"
                border.width: 2
                border.color: "white"
                Repeater { model: 2; delegate: Rectangle { required property int index; x: Math.round(frame.width * (index + 1) / 3); width: 1; height: frame.height; color: "#60ffffff" } }       // lint-ok: over a picture
                Repeater { model: 2; delegate: Rectangle { required property int index; y: Math.round(frame.height * (index + 1) / 3); width: frame.width; height: 1; color: "#60ffffff" } }       // lint-ok: over a picture
                Repeater {
                    model: 4
                    delegate: Rectangle { required property int index; x: index % 2 ? frame.width - 13 : -5; y: index > 1 ? frame.height - 13 : -5; width: 18; height: 18; radius: 9; color: "white" }
                }
            }
        }
        // One finger for all of it: near a corner it takes the corner, inside it moves the part
        MouseArea {
            id: finger
            objectName: "crop-finger"
            anchors.fill: parent
            anchors.margins: -24
            property string holds: ""
            property real fromX: 0
            property real fromY: 0
            property var was: null
            onPressed: m => {
                const x = m.x - 24 - box.x, y = m.y - 24 - box.y, near = (a, b) => Math.abs(a - b) < 44;
                finger.fromX = m.x;
                finger.fromY = m.y;
                finger.was = { x: edit.cutX, y: edit.cutY, w: edit.cutW, h: edit.cutH };
                const l = near(x, frame.x), r = near(x, frame.x + frame.width), t = near(y, frame.y), b = near(y, frame.y + frame.height);
                const inX = x > frame.x - 30 && x < frame.x + frame.width + 30, inY = y > frame.y - 30 && y < frame.y + frame.height + 30;
                finger.holds = !inX || !inY ? "" : (t ? "t" : b ? "b" : "") + (l ? "l" : r ? "r" : "") || "all";
            }
            onPositionChanged: m => {
                if (!finger.pressed || finger.holds === "") return;
                const dx = (m.x - finger.fromX) / box.width, dy = (m.y - finger.fromY) / box.height, w = finger.was, least = Math.min(0.9, 64 / Math.min(box.width, box.height));
                if (finger.holds === "all") { edit.cutX = Math.max(0, Math.min(1 - w.w, w.x + dx)); edit.cutY = Math.max(0, Math.min(1 - w.h, w.y + dy)); return; }
                if (finger.holds.indexOf("l") >= 0) { const x = Math.max(0, Math.min(w.x + w.w - least, w.x + dx)); edit.cutW = w.x + w.w - x; edit.cutX = x; }
                if (finger.holds.indexOf("r") >= 0) edit.cutW = Math.max(least, Math.min(1 - w.x, w.w + dx));
                if (finger.holds.indexOf("t") >= 0) { const y = Math.max(0, Math.min(w.y + w.h - least, w.y + dy)); edit.cutH = w.y + w.h - y; edit.cutY = y; }
                if (finger.holds.indexOf("b") >= 0) edit.cutH = Math.max(least, Math.min(1 - w.y, w.h + dy));
            }
        }
    }
    PhoneTool { key: "edit-close"; name: "Cancel"; icon: "close"; ink: "white"; onPressed: edit.closed() }
    Text { anchors.horizontalCenter: parent.horizontalCenter; y: 20; text: "Turn and crop"; color: "white"; font.family: Theme.font; font.pixelSize: Theme.textLg; font.weight: Font.Bold }
    Row {
        anchors.horizontalCenter: parent.horizontalCenter
        y: parent.height - 76
        spacing: Theme.space3
        ObButton { semanticId: "edit-turn"; height: 52; width: 110; text: "Turn"; onClicked: edit.turn() }
        ObButton { semanticId: "edit-reset"; height: 52; width: 110; text: "Start again"; enabled_: edit.changed; onClicked: edit.begin() }
        ObButton { semanticId: "edit-save"; height: 52; width: 140; kind: "primary"; text: edit.busy ? "Saving" : "Save a copy"; enabled_: edit.changed && !edit.busy && edit.source !== ""; onClicked: { edit.busy = true; edit.saved(edit.quarters, [edit.cutX, edit.cutY, edit.cutW, edit.cutH]); } }
    }
}
