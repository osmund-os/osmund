import QtQuick
import qs.theme

// A long list of people, calls or messages for a finger. Only the rows on screen exist, so ten
// thousand scroll like ten.
//   { head: "A" }                                     a heading
//   { key, title, sub, side, badge, warn, letter, glyph, picture, more, action }   a row; `action` is the icon of its button;
//     `more` is an arrow: it opens a page of its own
Item {
    id: list
    property var rows: []
    property string empty: ""
    property bool letters: false       // the A to Z strip
    property int rowH: 72
    readonly property int headH: 36
    signal opened(var row)
    signal held(var row)
    signal acted(var row)
    clip: true

    // Each row and where it goes, worked out once for a list
    readonly property var placed: {
        const out = [];
        let y = 0;
        for (let i = 0; i < list.rows.length; i++) {
            const h = list.rows[i].head ? list.headH : list.rowH;
            out.push({ row: list.rows[i], top: y, high: h });
            y += h;
        }
        return out;
    }
    readonly property int total: list.placed.length ? list.placed[list.placed.length - 1].top + list.placed[list.placed.length - 1].high : 0
    readonly property int fit: Math.ceil(list.height / list.headH) + 6
    // The first row drawn, moving four at a time so a scroll seldom changes anything
    readonly property int from: {
        const y = flick.contentY;
        let a = 0, b = list.placed.length;
        while (a < b) { const m = Math.floor((a + b) / 2); if (list.placed[m].top + list.placed[m].high <= y) a = m + 1; else b = m; }
        return Math.max(0, Math.floor(a / 4) * 4);
    }
    readonly property var drawn: list.placed.slice(list.from, list.from + list.fit)
    onTotalChanged: flick.contentY = Math.max(0, Math.min(flick.contentY, list.total - list.height))

    function toTop() { flick.contentY = 0; }
    function toLetter(l) {
        const p = list.placed.find(p => p.row.head && (p.row.head >= l || p.row.head === "#")) || null;
        if (p) flick.contentY = Math.max(0, Math.min(p.top, list.total - list.height));
    }

    Flickable {
        id: flick
        width: parent.width - (list.letters && list.total > list.height ? 44 : 0)
        height: parent.height
        contentHeight: list.total
        clip: true
        Item {
            width: flick.width
            height: list.total
            Repeater {
                model: list.drawn
                delegate: Item {
                    id: slot
                    required property var modelData
                    readonly property var row: modelData.row
                    readonly property bool head: !!row.head
                    readonly property bool picture: !!row.picture && pic.status === Image.Ready
                    y: modelData.top
                    width: flick.width
                    height: modelData.high
                    objectName: "row-" + (slot.row.key || slot.row.head || "")
                    Accessible.role: slot.head ? Accessible.StaticText : Accessible.Button
                    Accessible.name: slot.head ? slot.row.head : slot.row.title + (slot.row.sub ? ", " + slot.row.sub : "") + (slot.row.side ? ", " + slot.row.side : "")
                    Accessible.onPressAction: if (!slot.head) list.opened(slot.row)
                    Text {
                        visible: slot.head
                        x: Theme.space4
                        y: 14
                        text: slot.row.head || ""
                        color: Theme.c.muted
                        font.family: Theme.font
                        font.pixelSize: Theme.textSm
                        font.weight: Font.DemiBold
                    }
                    Rectangle {
                        visible: !slot.head
                        anchors.fill: parent
                        color: rowMa.pressed ? Theme.alpha(Theme.c.accent, Theme.selectedAlpha) : "transparent"
                    }
                    Rectangle {
                        visible: !slot.head
                        x: Theme.space4
                        anchors.verticalCenter: parent.verticalCenter
                        width: 46
                        height: 46
                        radius: 23
                        color: Theme.c.surface
                        border.width: 1
                        border.color: slot.row.warn ? Theme.redText : Theme.c.border
                        Text {
                            anchors.centerIn: parent
                            visible: !slot.row.glyph && !slot.picture
                            text: slot.row.letter || ""
                            color: Theme.c.fg
                            font.family: Theme.font
                            font.pixelSize: Theme.textLg
                            font.weight: Font.DemiBold
                        }
                        Glyph { anchors.centerIn: parent; visible: !!slot.row.glyph && !slot.picture; name: slot.row.glyph || ""; size: Theme.iconLg; ink: slot.row.warn ? Theme.redText : Theme.c.fg }
                        Image { id: pic; anchors.centerIn: parent; width: 30; height: 30; visible: slot.picture; source: slot.row.picture || ""; sourceSize.width: 90; sourceSize.height: 90; fillMode: Image.PreserveAspectFit }
                    }
                    Text {
                        visible: !slot.head
                        x: 76
                        y: slot.row.sub ? 14 : Math.round((parent.height - height) / 2)
                        width: parent.width - 76 - (slot.row.action ? 68 : Theme.space4) - (side.visible ? side.implicitWidth + Theme.space2 : 0)
                        text: slot.row.title || ""
                        textFormat: Text.PlainText
                        color: slot.row.warn ? Theme.redText : Theme.c.fg
                        font.family: Theme.font
                        font.pixelSize: Theme.text
                        font.weight: slot.row.badge ? Font.Bold : Font.DemiBold
                        elide: Text.ElideRight
                    }
                    Text {
                        visible: !slot.head && !!slot.row.sub
                        x: 76
                        y: 38
                        width: parent.width - 76 - (slot.row.action ? 68 : Theme.space4) - (slot.row.badge ? 36 : 0)
                        text: String(slot.row.sub || "").replace(/\n/g, " ")
                        textFormat: Text.PlainText
                        color: slot.row.badge ? Theme.c.fg : Theme.c.muted
                        font.family: Theme.font
                        font.pixelSize: Theme.textMd
                        elide: Text.ElideRight
                    }
                    Text {
                        id: side
                        visible: !slot.head && !!slot.row.side
                        anchors.right: parent.right
                        anchors.rightMargin: slot.row.action ? 68 : Theme.space4
                        y: 17
                        text: slot.row.side || ""
                        color: Theme.c.muted
                        font.family: Theme.font
                        font.pixelSize: Theme.textSm
                    }
                    Rectangle {
                        visible: !slot.head && slot.row.badge > 0
                        anchors.right: parent.right
                        anchors.rightMargin: Theme.space4
                        y: 38
                        width: Math.max(22, count.implicitWidth + 12)
                        height: 22
                        radius: 11
                        color: Theme.c.accent
                        Text { id: count; anchors.centerIn: parent; text: slot.row.badge > 99 ? "99+" : String(slot.row.badge || ""); color: Theme.onAccent; font.family: Theme.font; font.pixelSize: Theme.textXs; font.weight: Font.Bold }
                    }
                    Glyph { visible: !slot.head && slot.row.more === true; anchors.right: parent.right; anchors.rightMargin: Theme.space4; anchors.verticalCenter: parent.verticalCenter; name: "next"; size: 18; ink: Theme.c.muted }
                    MouseArea {
                        id: rowMa
                        property bool wasHeld: false
                        anchors.fill: parent
                        enabled: !slot.head
                        onPressed: wasHeld = false
                        onClicked: if (!wasHeld) list.opened(slot.row)
                    }
                    // A finger that scrolls lets go of the row, which stops this
                    Timer { interval: 450; running: rowMa.pressed; onTriggered: { rowMa.wasHeld = true; list.held(slot.row); } }
                    Item {
                        visible: !slot.head && !!slot.row.action
                        anchors.right: parent.right
                        anchors.rightMargin: Theme.space2
                        anchors.verticalCenter: parent.verticalCenter
                        width: 56
                        height: 56
                        objectName: "act-" + (slot.row.key || "")
                        Accessible.role: Accessible.Button
                        Accessible.name: (slot.row.actionName || "Call") + " " + (slot.row.title || "")
                        Accessible.onPressAction: list.acted(slot.row)
                        Rectangle { anchors.centerIn: parent; width: 48; height: 48; radius: 24; color: actMa.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : "transparent" }
                        Glyph { anchors.centerIn: parent; name: slot.row.action || ""; size: Theme.iconLg; ink: Theme.c.fg }
                        MouseArea { id: actMa; anchors.fill: parent; enabled: parent.visible; onClicked: list.acted(slot.row) }
                    }
                }
            }
        }
    }

    Text {
        visible: list.rows.length === 0
        anchors.horizontalCenter: parent.horizontalCenter
        y: Math.round(parent.height * 0.36)
        width: parent.width - 80
        horizontalAlignment: Text.AlignHCenter
        wrapMode: Text.WordWrap
        text: list.empty
        color: Theme.c.muted
        font.family: Theme.font
        font.pixelSize: Theme.text
    }

    // A to Z: touch or slide
    Item {
        id: strip
        visible: list.letters && list.total > list.height
        anchors.right: parent.right
        width: 48
        height: parent.height
        readonly property string all: "ABCDEFGHIJKLMNOPQRSTUVWXYZ#"
        property string at: ""
        Accessible.role: Accessible.Slider
        Accessible.name: "Jump to a letter"
        function go(y) {
            const l = strip.all.charAt(Math.max(0, Math.min(26, Math.floor(y / strip.height * 27))));
            if (l !== strip.at) { strip.at = l; list.toLetter(l); }
        }
        Repeater {
            model: 27
            delegate: Text {
                required property int index
                x: 20
                width: 20
                horizontalAlignment: Text.AlignHCenter
                y: Math.round((index + 0.5) * strip.height / 27 - height / 2)
                text: strip.all.charAt(index)
                color: strip.at === text ? Theme.c.fg : Theme.c.muted
                font.family: Theme.font
                font.pixelSize: Theme.textXs
                font.weight: Font.DemiBold
            }
        }
        MouseArea {
            id: stripMa
            objectName: "letters"
            anchors.fill: parent
            onPressed: m => strip.go(m.y)
            onPositionChanged: m => { if (stripMa.pressed) strip.go(m.y); }
            onReleased: strip.at = ""
        }
    }
    Rectangle {
        visible: strip.at !== ""
        anchors.centerIn: parent
        width: 96
        height: 96
        radius: Theme.radiusLg
        color: Theme.c.surface
        border.width: 1
        border.color: Theme.c.border
        Text { anchors.centerIn: parent; text: strip.at; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textDisplay; font.weight: Font.Bold }
    }
}
