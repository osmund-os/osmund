import QtQuick
import qs.controls
import qs.theme

// Threads as a tree: groups, and sub-threads folded under the thread they came from. Only the rows in sight exist.
Item {
    id: list
    property var rows: []
    property string empty: ""
    readonly property int rowH: 74
    readonly property int headH: 40
    signal opened(var row)
    signal held(var row)
    signal folded(var row)
    clip: true

    readonly property var placed: {
        const out = [];
        let y = 0;
        for (const r of list.rows) { const h = r.k === "group" ? list.headH : list.rowH; out.push({ row: r, at: y, high: h }); y += h; }
        return out;
    }
    readonly property int total: list.placed.length ? list.placed[list.placed.length - 1].at + list.placed[list.placed.length - 1].high : 0
    readonly property int from: {
        const y = flick.contentY;
        let a = 0, b = list.placed.length;
        while (a < b) { const m = (a + b) >> 1; if (list.placed[m].at + list.placed[m].high <= y) a = m + 1; else b = m; }
        return Math.max(0, Math.floor(a / 4) * 4);
    }
    onTotalChanged: flick.contentY = Math.max(0, Math.min(flick.contentY, list.total - list.height))
    function when(t) {
        const d = new Date(t * 1000), now = new Date(), days = Math.floor((new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime() - new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime()) / 86400000 + 0.5);
        return days <= 0 ? Qt.formatTime(d, "HH:mm") : days === 1 ? "Yesterday" : days < 7 ? Qt.formatDate(d, "dddd") : Qt.formatDate(d, "d MMM");
    }
    function dotColor(r) { return r.needs ? Theme.c.yellow : r.state === "running" ? Theme.c.accent : r.state === "failed" ? Theme.c.red : r.state === "done" ? Theme.c.green : Theme.c.muted; }

    Flickable {
        id: flick
        anchors.fill: parent
        contentHeight: list.total + 88
        clip: true
        Item {
            width: flick.width
            height: list.total
            Repeater {
                model: list.placed.slice(list.from, list.from + Math.ceil(list.height / list.headH) + 6)
                delegate: Item {
                    id: slot
                    required property var modelData
                    readonly property var row: modelData.row
                    readonly property bool group: row.k === "group"
                    readonly property int inset: slot.group ? 0 : slot.row.depth * 20
                    y: modelData.at
                    width: flick.width
                    height: modelData.high
                    objectName: "ai-row-" + slot.row.id
                    Accessible.role: slot.group ? Accessible.StaticText : Accessible.Button
                    Accessible.name: slot.group ? slot.row.title : slot.row.title + ", " + slot.row.said + ", " + slot.row.last
                    Accessible.onPressAction: if (!slot.group) list.opened(slot.row)
                    Text { visible: slot.group; x: Theme.space4; y: 16; width: parent.width - 2 * x; elide: Text.ElideRight; text: slot.group ? slot.row.title + (slot.row.running > 0 ? " · " + slot.row.running + " working" : "") : ""; textFormat: Text.PlainText; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
                    Rectangle { visible: !slot.group; anchors.fill: parent; color: ma.pressed ? Theme.alpha(Theme.c.accent, Theme.selectedAlpha) : "transparent" }
                    // The line from its parent
                    Rectangle { visible: !slot.group && slot.row.depth > 0; x: Theme.space4 + slot.inset - 14; y: 0; width: 1; height: 24; color: Theme.c.border }
                    Rectangle { visible: !slot.group && slot.row.depth > 0; x: Theme.space4 + slot.inset - 14; y: 24; width: 10; height: 1; color: Theme.c.border }
                    Rectangle { visible: !slot.group; x: Theme.space4 + slot.inset; y: 19; width: 11; height: 11; radius: Theme.radiusSm; color: slot.group ? "transparent" : list.dotColor(slot.row) }
                    Text { visible: !slot.group; x: Theme.space4 + 22 + slot.inset; y: 13; width: parent.width - x - at.implicitWidth - 24 - (fold.visible ? 48 : 0); elide: Text.ElideRight; text: slot.row.title || ""; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold }
                    Text { id: at; visible: !slot.group; anchors.right: parent.right; anchors.rightMargin: fold.visible ? 56 : Theme.space4; y: 16; text: slot.group ? "" : slot.row.state === "done" ? list.when(slot.row.at) : slot.row.said; color: slot.row.state === "failed" ? Theme.redText : Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textXs }
                    Text { visible: !slot.group; x: Theme.space4 + 22 + slot.inset; y: 38; width: parent.width - x - Theme.space4 - (fold.visible ? 44 : 0); elide: Text.ElideRight; text: slot.group ? "" : [slot.row.way, slot.row.last].filter(t => t !== "").join(" · "); textFormat: Text.PlainText; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd }
                    MouseArea {
                        id: ma
                        property bool wasHeld: false
                        anchors.fill: parent
                        enabled: !slot.group
                        onPressed: ma.wasHeld = false
                        onClicked: if (!ma.wasHeld) list.opened(slot.row)
                    }
                    Timer { interval: 450; running: ma.pressed; onTriggered: { ma.wasHeld = true; list.held(slot.row); } }
                    Item {
                        id: fold
                        visible: !slot.group && slot.row.kids > 0
                        objectName: "ai-fold-" + slot.row.id
                        Accessible.role: Accessible.Button
                        Accessible.name: (slot.row.open ? "Hide " : "Show ") + slot.row.kids + (slot.row.kids === 1 ? " sub-thread" : " sub-threads")
                        Accessible.onPressAction: list.folded(slot.row)
                        anchors.right: parent.right
                        anchors.rightMargin: 4
                        y: 13
                        width: 48
                        height: 48
                        Glyph { x: 6; anchors.verticalCenter: parent.verticalCenter; name: slot.row.open ? "upward" : "down"; size: 18; ink: Theme.c.muted }
                        Text { x: 28; anchors.verticalCenter: parent.verticalCenter; text: fold.visible ? slot.row.kids : ""; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textMd; font.weight: Font.DemiBold }
                        MouseArea { anchors.fill: parent; onClicked: list.folded(slot.row) }
                    }
                }
            }
        }
    }
    Text {
        visible: list.rows.length === 0
        anchors.horizontalCenter: parent.horizontalCenter
        y: Math.round(parent.height * 0.3)
        width: parent.width - 80
        horizontalAlignment: Text.AlignHCenter
        wrapMode: Text.WordWrap
        text: list.empty
        color: Theme.c.muted
        font.family: Theme.font
        font.pixelSize: Theme.text
    }
}
