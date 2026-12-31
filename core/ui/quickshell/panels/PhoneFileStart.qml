import QtQuick
import qs.controls
import qs.theme

// Where Files starts: the usual folders, what is plugged in, how much room is left, and the Trash.
Flickable {
    id: start
    property var info: null            // the service's "start"
    property bool choosing: false
    signal recent()
    signal folder(string path)
    signal bin()
    signal drive(var drive)
    signal unplug(var drive)
    contentHeight: all.height + 32
    clip: true

    readonly property var icons: ({ recent: "clock", downloads: "download", pictures: "image", recordings: "mic", documents: "words", screenshots: "screen" })
    readonly property var tints: ({ recent: Theme.c.accent, downloads: Theme.c.cyan, pictures: Theme.c.green, recordings: Theme.c.red, documents: Theme.c.accent, screenshots: Theme.c.muted })
    readonly property var places: [{ id: "recent", name: "Recent" }].concat(start.info ? start.info.places : [])
    readonly property var drives: start.info ? start.info.drives : []
    function go(p) { if (p.id === "recent") start.recent(); else start.folder(p.path); }

    Column {
        id: all
        x: Theme.space4
        width: parent.width - 2 * Theme.space4
        spacing: Theme.space3

        // iOS: one list. OSmund and Android: two wide
        Rectangle {
            visible: Theme.phoneIos
            width: parent.width
            height: visible ? one.height : 0
            radius: Theme.radius
            color: Theme.c.surface
            Column {
                id: one
                width: parent.width
                Repeater {
                    model: Theme.phoneIos ? start.places : []
                    delegate: Item {
                        id: line
                        required property var modelData
                        required property int index
                        width: one.width
                        height: 56
                        objectName: "place-" + modelData.id
                        Accessible.role: Accessible.Button
                        Accessible.name: modelData.name
                        Accessible.onPressAction: start.go(modelData)
                        Rectangle { anchors.fill: parent; radius: Theme.radius; color: lineMa.pressed ? Theme.c.accent2 : "transparent" }
                        Rectangle { visible: line.index > 0; x: 56; width: parent.width - 56; height: 1; color: Theme.c.border }
                        Glyph { x: 16; anchors.verticalCenter: parent.verticalCenter; name: start.icons[line.modelData.id] || "folder"; size: 26; ink: start.tints[line.modelData.id] || Theme.c.accent }
                        Text { x: 56; anchors.verticalCenter: parent.verticalCenter; text: line.modelData.name; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text }
                        Glyph { anchors.right: parent.right; anchors.rightMargin: 14; anchors.verticalCenter: parent.verticalCenter; name: "next"; size: Theme.iconSm; ink: Theme.c.muted }
                        MouseArea { id: lineMa; anchors.fill: parent; onClicked: start.go(line.modelData) }
                    }
                }
            }
        }
        Grid {
            visible: !Theme.phoneIos
            columns: 2
            spacing: Theme.space3
            Repeater {
                model: Theme.phoneIos ? [] : start.places
                delegate: Rectangle {
                    id: tile
                    required property var modelData
                    width: Math.floor((all.width - Theme.space3) / 2)
                    height: 76
                    radius: Theme.radiusLg
                    color: tileMa.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : Theme.c.surface
                    border.width: Theme.phoneOsmund ? 1 : 0
                    border.color: Theme.c.border
                    objectName: "place-" + modelData.id
                    Accessible.role: Accessible.Button
                    Accessible.name: modelData.name
                    Accessible.onPressAction: start.go(modelData)
                    Rectangle { visible: Theme.phoneAndroid; x: 14; anchors.verticalCenter: parent.verticalCenter; width: 44; height: 44; radius: 22; color: Theme.c.accent2 }
                    Glyph { x: Theme.phoneAndroid ? 24 : 18; anchors.verticalCenter: parent.verticalCenter; name: start.icons[tile.modelData.id] || "folder"; size: Theme.iconLg; ink: Theme.phoneAndroid ? Theme.onColor(Theme.c.accent2) : Theme.c.fg }
                    Text { x: Theme.phoneAndroid ? 70 : 56; anchors.verticalCenter: parent.verticalCenter; width: parent.width - x - 8; elide: Text.ElideRight; text: tile.modelData.name; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.Medium }
                    MouseArea { id: tileMa; anchors.fill: parent; onClicked: start.go(tile.modelData) }
                }
            }
        }

        // The phone itself, what is plugged in, and the Trash
        Text { topPadding: 8; text: "On this phone"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
        Rectangle {
            width: parent.width
            height: rest.height
            radius: Theme.radiusLg
            color: Theme.c.surface
            border.width: Theme.phoneOsmund ? 1 : 0
            border.color: Theme.c.border
            Column {
                id: rest
                width: parent.width
                Item {
                    width: rest.width
                    height: 84
                    objectName: "place-home"
                    Accessible.role: Accessible.Button
                    Accessible.name: "Phone, " + (start.info ? start.info.free : "")
                    Accessible.onPressAction: if (start.info) start.folder(start.info.home)
                    Rectangle { anchors.fill: parent; radius: Theme.radiusLg; color: homeMa.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : "transparent" }
                    Glyph { x: 16; y: 18; name: "folder"; size: 26; ink: Theme.phoneIos ? Theme.c.cyan : Theme.c.fg }
                    Text { x: 56; y: 14; text: "Phone"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.Medium }
                    Text { x: 56; y: 36; text: start.info ? start.info.free : ""; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
                    Rectangle {
                        id: room
                        x: 56
                        y: 62
                        width: parent.width - 56 - 16
                        height: 6
                        radius: 3
                        color: Theme.c.border
                        Rectangle { width: start.info ? Math.max(6, Math.round(room.width * start.info.used)) : 0; height: 6; radius: 3; color: start.info && start.info.used > 0.9 ? Theme.c.red : Theme.c.accent }
                    }
                    MouseArea { id: homeMa; anchors.fill: parent; onClicked: if (start.info) start.folder(start.info.home) }
                }
                Repeater {
                    model: start.drives
                    delegate: Item {
                        id: stick
                        required property var modelData
                        width: rest.width
                        height: 64
                        objectName: "drive-" + modelData.id
                        Accessible.role: Accessible.Button
                        Accessible.name: modelData.name
                        Accessible.onPressAction: start.drive(modelData)
                        Rectangle { x: 56; width: parent.width - 56; height: 1; color: Theme.c.border }
                        Glyph { x: 16; anchors.verticalCenter: parent.verticalCenter; name: stick.modelData.card ? "card" : "drive"; size: 26; ink: Theme.c.fg }
                        Text { x: 56; y: 12; width: parent.width - 170; elide: Text.ElideRight; text: stick.modelData.name; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.Medium }
                        Text { x: 56; y: 34; text: stick.modelData.path === "" ? "Tap to open" : stick.modelData.card ? "Memory card" : "USB drive"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
                        MouseArea { anchors.fill: parent; onClicked: start.drive(stick.modelData) }
                        ObButton { visible: stick.modelData.path !== ""; height: Theme.controlH; semanticId: "unplug-" + stick.modelData.id; anchors.right: parent.right; anchors.rightMargin: 10; anchors.verticalCenter: parent.verticalCenter; text: "Unplug"; onClicked: start.unplug(stick.modelData) }
                    }
                }
                Item {
                    visible: !start.choosing
                    width: rest.width
                    height: visible ? 60 : 0
                    objectName: "place-trash"
                    Accessible.role: Accessible.Button
                    Accessible.name: "Trash, " + trashText.text
                    Accessible.onPressAction: start.bin()
                    Rectangle { anchors.fill: parent; radius: Theme.radiusLg; color: binMa.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : "transparent" }
                    Rectangle { x: 56; width: parent.width - 56; height: 1; color: Theme.c.border }
                    Glyph { x: 16; anchors.verticalCenter: parent.verticalCenter; name: "trash"; size: 26; ink: Theme.c.fg }
                    Text { x: 56; anchors.verticalCenter: parent.verticalCenter; text: "Trash"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.Medium }
                    Text { id: trashText; anchors.right: parent.right; anchors.rightMargin: 16; anchors.verticalCenter: parent.verticalCenter; text: !start.info || start.info.trash === 0 ? "Empty" : start.info.trash === 1 ? "1 item" : start.info.trash + " items"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd }
                    MouseArea { id: binMa; anchors.fill: parent; onClicked: start.bin() }
                }
            }
        }
    }
}
