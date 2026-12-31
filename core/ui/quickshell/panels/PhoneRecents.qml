import QtQuick
import qs.controls
import qs.theme

// Open apps, newest first. Tap one to go back to it, or its cross to close it.
Item {
    id: recents
    objectName: "open-apps"
    Accessible.role: Accessible.Pane
    Accessible.name: "Open apps"
    property var apps: []
    signal show(int id)
    signal close(int id)

    readonly property var names: ({ foot: "Terminal", footclient: "Terminal", thunar: "Files", firefox: "Firefox", zen: "Zen" })
    function nameOf(a) { return a.title === "Claude" ? "Claude" : String(a.app).startsWith("android.") ? a.title : recents.names[String(a.app).toLowerCase()] || a.app || a.title || "App"; }

    Text { x: 20; y: 14; text: "Open apps"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: 26; font.weight: Font.Bold }
    Text {
        visible: recents.apps.length === 0
        anchors.centerIn: parent
        text: "Nothing is open"
        color: Theme.c.muted
        font.family: Theme.font
        font.pixelSize: 18
    }
    Flickable {
        x: 12
        y: 64
        width: parent.width - 24
        height: parent.height - 72
        contentHeight: cards.height
        clip: true
        Grid {
            id: cards
            width: parent.width
            columns: 2
            columnSpacing: 12
            rowSpacing: 12
            Repeater {
                model: recents.apps
                delegate: Rectangle {
                    id: card
                    required property var modelData
                    objectName: "open-app-" + modelData.id
                    Accessible.role: Accessible.Button
                    Accessible.name: recents.nameOf(modelData)
                    width: Math.floor((cards.width - 12) / 2)
                    height: 400
                    radius: 18
                    color: Theme.c.surface
                    border.width: 1
                    border.color: cardMa.pressed ? Theme.c.accent : Theme.c.border
                    Image {
                        x: 8
                        y: 50
                        width: parent.width - 16
                        height: 306
                        visible: card.modelData.shot !== ""
                        source: card.modelData.shot === "" ? "" : "file://" + card.modelData.shot
                        fillMode: Image.PreserveAspectFit
                    }
                    MouseArea { id: cardMa; anchors.fill: parent; onClicked: recents.show(card.modelData.id) }
                    Text {
                        x: 14
                        y: 15
                        width: parent.width - 60
                        text: recents.nameOf(card.modelData)
                        color: Theme.c.fg
                        font.family: Theme.font
                        font.pixelSize: 16
                        font.weight: Font.DemiBold
                        elide: Text.ElideRight
                    }
                    Text {
                        x: 14
                        y: 368
                        width: parent.width - 28
                        text: card.modelData.frozen ? "Paused" : card.modelData.busy !== "" ? "Running: " + card.modelData.busy : "Active"
                        color: Theme.c.muted
                        font.family: Theme.font
                        font.pixelSize: Theme.text
                        elide: Text.ElideRight
                    }
                    Item {
                        anchors.right: parent.right
                        width: 48
                        height: 48
                        Glyph { anchors.centerIn: parent; name: "close"; size: 20; ink: Theme.c.muted }
                        MouseArea { anchors.fill: parent; onClicked: recents.close(card.modelData.id) }
                    }
                }
            }
        }
    }
}
