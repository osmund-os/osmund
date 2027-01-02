import QtQuick
import qs.controls
import qs.theme
import "GridModel.js" as Rules

// An open folder: its name to change, its apps to open or to put back on home.
Item {
    id: sheet
    required property var home
    property string key: ""
    readonly property var item: sheet.key !== "" ? sheet.home.tileNamed(sheet.key) : null
    readonly property var apps: sheet.item && sheet.item.kind === "folder" ? sheet.item.apps : []
    visible: false
    onItemChanged: if (sheet.visible && (!sheet.item || sheet.item.kind !== "folder")) sheet.close()
    function show(key) { sheet.key = key; name.text = sheet.item ? sheet.item.name : ""; sheet.visible = true; card.forceActiveFocus(); }
    function close() {
        if (!sheet.visible) return;
        const said = name.text.trim();
        sheet.visible = false;
        if (sheet.item && sheet.item.kind === "folder" && said !== "" && said !== sheet.item.name) {
            const list = Rules.copyAll(sheet.home.items);
            Rules.find(list, sheet.key).name = said.slice(0, 40);
            sheet.home.keep(list);
        }
        sheet.home.takeKeys();
    }
    Rectangle { anchors.fill: parent; color: Theme.scrim }
    MouseArea { anchors.fill: parent; onClicked: sheet.close() }
    Rectangle {
        id: card
        // In the middle of what the bars leave free, and never taller than that: a full folder scrolls
        readonly property int room: sheet.height - sheet.home.overTop - sheet.home.overBottom - Theme.space5
        anchors.horizontalCenter: parent.horizontalCenter
        y: sheet.home.overTop + Math.round((sheet.height - sheet.home.overTop - sheet.home.overBottom - height) / 2)
        width: Math.min(parent.width - Theme.space5, Theme.panelWide)
        height: Math.min(card.room, name.height + Theme.space3 + all.height + 2 * Theme.pad)
        radius: Theme.panelRadius(Theme.radiusLg)
        color: Theme.sheetBg
        border.width: 1
        border.color: Theme.c.border
        objectName: "home-folder"
        Accessible.role: Accessible.Dialog
        Accessible.name: "Folder " + (sheet.item ? sheet.item.name : "")
        Keys.onEscapePressed: sheet.close()
        MouseArea { anchors.fill: parent }
        ObField { id: name; x: Theme.pad; y: Theme.pad; width: parent.width - 2 * Theme.pad; placeholder: "Folder name"; semanticId: "home-folder-name"; input.onAccepted: sheet.close() }
        Flickable {
            id: scroll
            anchors.fill: parent
            anchors.margins: Theme.pad
            anchors.topMargin: Theme.pad + name.height + Theme.space3
            // Behind a dead patch the last row can still be pulled clear of it
            contentHeight: all.height + Rules.roomUnder({ x: card.x + scroll.x, y: card.y + scroll.y, width: scroll.width, height: scroll.height }, sheet.home.pageHoles)
            boundsBehavior: Flickable.StopAtBounds
            clip: true
            Grid {
                id: all
                columns: 4
                width: scroll.width
                Repeater {
                    id: inside
                    model: sheet.apps
                    delegate: Item {
                        id: one
                        required property string modelData
                        required property int index
                        readonly property var app: sheet.home.appNamed(one.modelData)
                        width: Math.floor(scroll.width / 4)
                        height: 124
                        objectName: "home-folder-" + one.modelData
                        Accessible.role: Accessible.Button
                        Accessible.name: one.app ? one.app.name : one.modelData
                        Accessible.onPressAction: one.start()
                        HomeIcon { id: pic; anchors.horizontalCenter: parent.horizontalCenter; y: Theme.space2; app: one.app; size: 48 }
                        Text { anchors.top: pic.bottom; anchors.topMargin: Theme.space1; width: parent.width - Theme.space1; horizontalAlignment: Text.AlignHCenter; elide: Text.ElideRight; text: one.app ? one.app.name : one.modelData; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textSm }
                        function start() { const app = one.app; sheet.close(); if (app) sheet.home.opened(app); }
                        activeFocusOnTab: true
                        Keys.onPressed: ev => {
                            const to = ev.key === Qt.Key_Left ? one.index - 1 : ev.key === Qt.Key_Right ? one.index + 1 : ev.key === Qt.Key_Up ? one.index - all.columns : ev.key === Qt.Key_Down ? one.index + all.columns : -1;
                            if (Theme.isActivate(ev)) one.start();
                            else if (to >= 0 && to < inside.count) inside.itemAt(to).forceActiveFocus(Qt.TabFocusReason);
                            else return;
                            ev.accepted = true;
                        }
                        FocusRing { gap: -Theme.focusWidth }
                        MouseArea { id: open; anchors.fill: parent; onClicked: one.start() }
                        ObButton { anchors.bottom: parent.bottom; anchors.horizontalCenter: parent.horizontalCenter; kind: "ghost"; text: "Take out"; accessibleName: "Take " + (one.app ? one.app.name : one.modelData) + " out of the folder"; onClicked: sheet.home.keep(Rules.takeOut(sheet.home.items, sheet.key, one.modelData, sheet.home.across, sheet.home.rows, sheet.home.blocked)) }
                    }
                }
            }
        }
    }
}
