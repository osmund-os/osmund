import QtQuick
import qs.controls
import qs.theme
import "GridModel.js" as Rules

// All screens of home side by side, small: go to one, move it along, add one, or take one away.
// One with something on it only goes after a yes.
Item {
    id: sheet
    required property var home
    property int at: 0
    property bool asking: false
    readonly property int count: Rules.pageCount(sheet.home.items)
    readonly property var there: Rules.onPage(sheet.home.items, sheet.at)
    visible: false
    function show() { sheet.at = Math.min(sheet.home.page, sheet.count - 1); sheet.asking = false; sheet.visible = true; card.forceActiveFocus(); }
    function close() { if (!sheet.visible) return; sheet.visible = false; sheet.asking = false; sheet.home.takeKeys(); }
    function go(page) { sheet.home.page = page; sheet.close(); }
    function move(by) {
        if (!sheet.home.keep(Rules.movePage(sheet.home.items, sheet.at, sheet.at + by))) return;
        sheet.at += by;
        sheet.home.page = sheet.at;
    }
    function remove(sure) {
        if (sheet.count < 2) return;
        if (!sure && sheet.there.length > 0) { sheet.asking = true; return; }
        sheet.asking = false;
        sheet.home.keep(Rules.removePage(sheet.home.items, sheet.at));
        sheet.at = Math.min(sheet.at, sheet.count - 1);
        sheet.home.page = sheet.at;
    }
    onAtChanged: sheet.asking = false
    function describe(): string { return !sheet.visible ? "closed" : "screen " + (sheet.at + 1) + " of " + sheet.count + (sheet.asking ? ", asking" : ""); }

    Rectangle { anchors.fill: parent; color: Theme.scrim }
    MouseArea { anchors.fill: parent; onClicked: sheet.close() }
    Rectangle {
        id: card
        readonly property var spot: Rules.clearSpot(card.width, card.height, (sheet.width - card.width) / 2, sheet.home.overTop + Math.round((sheet.height - sheet.home.overTop - sheet.home.overBottom - card.height) / 2), sheet.home.pageHoles, sheet.home.pageArea)
        x: card.spot.x
        y: card.spot.y
        width: Math.min(parent.width - Theme.space5, Theme.panelWide)
        height: row.height + foot.height + Theme.space3 + 2 * Theme.pad
        radius: Theme.panelRadius(Theme.radiusLg)
        color: Theme.sheetBg
        border.width: 1
        border.color: Theme.c.border
        objectName: "home-screens"
        Accessible.role: Accessible.Dialog
        Accessible.name: "Screens"
        Keys.onPressed: ev => {
            if (ev.key === Qt.Key_Left || ev.key === Qt.Key_Right) {
                const by = ev.key === Qt.Key_Left ? -1 : 1;
                if (ev.modifiers & Qt.ShiftModifier) sheet.move(by);
                else sheet.at = Math.max(0, Math.min(sheet.count - 1, sheet.at + by));
            } else if (ev.key === Qt.Key_Delete) sheet.remove(false);
            else if (ev.key === Qt.Key_Escape) sheet.close();
            else if (Theme.isActivate(ev)) sheet.go(sheet.at);
            else return;
            ev.accepted = true;
        }
        MouseArea { anchors.fill: parent }
        Flickable {
            id: row
            x: Theme.pad
            y: Theme.pad
            width: parent.width - 2 * Theme.pad
            // As many as three side by side, in the shape of the page
            readonly property int pageW: Math.floor((row.width - 2 * Theme.space3) / 3)
            readonly property int pageH: Math.round(row.pageW * Math.min(2, Math.max(0.5, sheet.home.rows * sheet.home.cellHigh / Math.max(1, sheet.home.width))))
            height: row.pageH
            contentWidth: pages.width
            boundsBehavior: Flickable.StopAtBounds
            clip: true
            readonly property int atX: sheet.at * (row.pageW + Theme.space3)
            onAtXChanged: row.contentX = Math.max(0, Math.min(row.atX, Math.max(row.contentX, row.atX + row.pageW - row.width)))
            Row {
                id: pages
                spacing: Theme.space3
                Repeater {
                    model: sheet.visible ? sheet.count : 0
                    delegate: Rectangle {
                        id: small
                        required property int index
                        width: row.pageW
                        height: row.pageH
                        radius: Theme.radiusLg
                        color: small.index === sheet.at ? Theme.alpha(Theme.c.accent, Theme.selectedAlpha) : Theme.alpha(Theme.c.surface, 0.6)
                        border.width: small.index === sheet.at ? Theme.focusWidth : 1
                        border.color: small.index === sheet.at ? Theme.c.accent : Theme.c.border
                        objectName: "home-screen-" + (small.index + 1)
                        Accessible.role: Accessible.Button
                        Accessible.name: "Screen " + (small.index + 1) + ", " + Rules.onPage(sheet.home.items, small.index).length + " things on it"
                        Accessible.onPressAction: sheet.at = small.index
                        Repeater {
                            model: Rules.onPage(sheet.home.items, small.index)
                            delegate: Rectangle {
                                id: dot
                                required property var modelData
                                readonly property real cw: (small.width - Theme.space2) / sheet.home.across
                                readonly property real ch: (small.height - Theme.space2) / sheet.home.rows
                                x: Theme.space1 + dot.modelData.x * dot.cw + 1
                                y: Theme.space1 + dot.modelData.y * dot.ch + 1
                                width: dot.modelData.w * dot.cw - 2
                                height: dot.modelData.h * dot.ch - 2
                                radius: Theme.radiusSm
                                color: Theme.alpha(Theme.c.fg, dot.modelData.kind === "widget" ? 0.14 : 0.3)
                            }
                        }
                        // Once to choose it, again to go there
                        MouseArea { anchors.fill: parent; onClicked: if (small.index === sheet.at) sheet.go(small.index); else sheet.at = small.index }
                    }
                }
            }
        }
        Column {
            id: foot
            x: Theme.pad
            y: row.y + row.height + Theme.space3
            width: parent.width - 2 * Theme.pad
            spacing: Theme.space2
            Text {
                width: parent.width
                wrapMode: Text.WordWrap
                horizontalAlignment: Text.AlignHCenter
                text: sheet.asking ? "Take away screen " + (sheet.at + 1) + " with " + (sheet.there.length === 1 ? "the one thing" : "the " + sheet.there.length + " things") + " on it? The apps stay installed." : "Screen " + (sheet.at + 1) + " of " + sheet.count
                color: Theme.c.fg
                font.family: Theme.font
                font.pixelSize: Theme.text
                Accessible.role: Accessible.StaticText
                Accessible.name: text
            }
            Flow {
                visible: !sheet.asking
                anchors.horizontalCenter: parent.horizontalCenter
                width: Math.min(parent.width, implicitWidth)
                spacing: Theme.space2
                ObButton { text: "Go there"; kind: "primary"; semanticId: "home-screens-go"; onClicked: sheet.go(sheet.at) }
                ObButton { text: "Earlier"; enabled: sheet.at > 0; semanticId: "home-screens-earlier"; onClicked: sheet.move(-1) }
                ObButton { text: "Later"; enabled: sheet.at < sheet.count - 1; semanticId: "home-screens-later"; onClicked: sheet.move(1) }
                ObButton { text: "Add"; semanticId: "home-screens-add"; onClicked: { sheet.close(); sheet.home.addScreen(); } }
                ObButton { text: "Take away"; enabled: sheet.count > 1; kind: "danger"; semanticId: "home-screens-remove"; onClicked: sheet.remove(false) }
            }
            Row {
                visible: sheet.asking
                anchors.horizontalCenter: parent.horizontalCenter
                spacing: Theme.space2
                ObButton { text: "Take it away"; kind: "danger"; semanticId: "home-screens-sure"; onClicked: sheet.remove(true) }
                ObButton { text: "Keep it"; semanticId: "home-screens-keep"; onClicked: sheet.asking = false }
            }
        }
    }
}
