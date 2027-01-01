import QtQuick
import qs.theme

// A handle on each side of a tile: pull one and the tile grows or shrinks that way, cell by cell.
// They lie over the menu, so a held tile can be sized right away; a tap anywhere else puts them away.
Item {
    id: hold
    required property var home
    property string key: ""
    readonly property var item: hold.key !== "" ? hold.home.tileNamed(hold.key) : null
    readonly property bool shown: !!hold.item && hold.item.page === hold.home.page && hold.home.dragKey === ""
    // The size while a handle is being pulled, in cells
    property var to: null
    readonly property var box: hold.to || hold.item || ({ x: 0, y: 0, w: 1, h: 1 })
    visible: hold.shown
    onItemChanged: if (!hold.item) hold.key = ""
    function put(side, across, down) {
        const it = hold.item;
        if (!it) return;
        const b = { x: it.x, y: it.y, w: it.w, h: it.h };
        if (side === "right") b.w = Math.max(1, Math.min(hold.home.across - b.x, it.w + across));
        else if (side === "bottom") b.h = Math.max(1, Math.min(hold.home.rows - b.y, it.h + down));
        else if (side === "left") { b.x = Math.max(0, Math.min(it.x + it.w - 1, it.x + across)); b.w = it.x + it.w - b.x; }
        else { b.y = Math.max(0, Math.min(it.y + it.h - 1, it.y + down)); b.h = it.y + it.h - b.y; }
        hold.to = b;
    }
    Rectangle {
        id: frame
        x: hold.box.x * hold.home.cellWidth + Theme.space1 / 2
        y: hold.home.topY + hold.box.y * hold.home.cellHigh + Theme.space1 / 2
        width: hold.box.w * hold.home.cellWidth - Theme.space1
        height: hold.box.h * hold.home.cellHigh - Theme.space1
        radius: Theme.radiusLg
        color: hold.to ? Theme.alpha(Theme.c.accent, Theme.selectedAlpha) : "transparent"
        border.width: Theme.focusWidth
        border.color: Theme.c.accent
    }
    Repeater {
        model: ["left", "right", "top", "bottom"]
        delegate: MouseArea {
            id: knob
            required property string modelData
            readonly property bool flat: knob.modelData === "left" || knob.modelData === "right"
            property real fromX: 0
            property real fromY: 0
            width: Theme.phone ? 44 : 20
            height: width
            x: (knob.modelData === "left" ? frame.x : knob.modelData === "right" ? frame.x + frame.width : frame.x + frame.width / 2) - width / 2
            y: (knob.modelData === "top" ? frame.y : knob.modelData === "bottom" ? frame.y + frame.height : frame.y + frame.height / 2) - height / 2
            objectName: "home-size-" + knob.modelData
            Accessible.role: Accessible.Grip
            Accessible.name: "Size, " + knob.modelData
            cursorShape: knob.flat ? Qt.SizeHorCursor : Qt.SizeVerCursor
            preventStealing: true
            // The handle moves with the tile, so places are told from what stays where it is
            function spot(m) { return knob.mapToItem(hold, m.x, m.y); }
            onPressed: m => { const p = knob.spot(m); knob.fromX = p.x; knob.fromY = p.y; hold.home.menu.hide(); }
            onPositionChanged: m => { if (!knob.pressed) return; const p = knob.spot(m); hold.put(knob.modelData, Math.round((p.x - knob.fromX) / hold.home.cellWidth), Math.round((p.y - knob.fromY) / hold.home.cellHigh)); }
            onReleased: { const b = hold.to; hold.to = null; if (b && hold.item) hold.home.place(hold.key, b); }
            onCanceled: hold.to = null
            Rectangle {
                anchors.centerIn: parent
                width: Theme.phone ? 18 : 12
                height: width
                radius: width / 2
                color: Theme.c.accent
                border.width: Theme.focusWidth
                border.color: Theme.c.fg
            }
        }
    }
}
