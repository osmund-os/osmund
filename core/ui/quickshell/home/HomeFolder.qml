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
        anchors.centerIn: parent
        width: Math.min(parent.width - Theme.space5, Theme.panelWide)
        height: inside.height + 2 * Theme.pad
        radius: Theme.panelRadius(Theme.radiusLg)
        color: Theme.sheetBg
        border.width: 1
        border.color: Theme.c.border
        objectName: "home-folder"
        Accessible.role: Accessible.Dialog
        Accessible.name: "Folder " + (sheet.item ? sheet.item.name : "")
        Keys.onEscapePressed: sheet.close()
        MouseArea { anchors.fill: parent }
        Column {
            id: inside
            x: Theme.pad
            y: Theme.pad
            width: parent.width - 2 * Theme.pad
            spacing: Theme.space3
            ObField { id: name; width: parent.width; placeholder: "Folder name"; semanticId: "home-folder-name"; input.onAccepted: sheet.close() }
            Grid {
                columns: 4
                width: parent.width
                Repeater {
                    model: sheet.apps
                    delegate: Item {
                        id: one
                        required property string modelData
                        readonly property var app: sheet.home.appNamed(one.modelData)
                        width: Math.floor(inside.width / 4)
                        height: 124
                        objectName: "home-folder-" + one.modelData
                        Accessible.role: Accessible.Button
                        Accessible.name: one.app ? one.app.name : one.modelData
                        Accessible.onPressAction: open.clicked(null)
                        HomeIcon { id: pic; anchors.horizontalCenter: parent.horizontalCenter; y: Theme.space2; app: one.app; size: 48 }
                        Text { anchors.top: pic.bottom; anchors.topMargin: Theme.space1; width: parent.width - Theme.space1; horizontalAlignment: Text.AlignHCenter; elide: Text.ElideRight; text: one.app ? one.app.name : one.modelData; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textSm }
                        MouseArea { id: open; anchors.fill: parent; onClicked: { sheet.close(); if (one.app) sheet.home.opened(one.app); } }
                        ObButton { anchors.bottom: parent.bottom; anchors.horizontalCenter: parent.horizontalCenter; kind: "ghost"; text: "Take out"; accessibleName: "Take " + (one.app ? one.app.name : one.modelData) + " out of the folder"; onClicked: sheet.home.keep(Rules.takeOut(sheet.home.items, sheet.key, one.modelData, sheet.home.columns, sheet.home.rows)) }
                    }
                }
            }
        }
    }
}
