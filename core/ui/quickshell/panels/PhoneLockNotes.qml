import QtQuick
import qs.controls
import qs.theme

// Notifications on the lock screen: only what the service says may be seen here. A tap asks for the PIN first.
Column {
    id: view
    property var lock: ({ rows: [], more: 0 })
    property int most: 4
    readonly property int shown: Math.min(view.most, view.lock.rows.length)
    readonly property int more: view.lock.rows.length - view.shown + view.lock.more
    signal tapped(int id)
    spacing: Theme.space1 + 2
    Repeater {
        model: view.lock.rows.slice(0, view.shown)
        delegate: Rectangle {
            id: row
            required property var modelData
            objectName: "lock-note-" + modelData.id
            Accessible.role: Accessible.Button
            Accessible.name: modelData.title + ": " + modelData.line
            Accessible.onPressAction: view.tapped(row.modelData.id)
            width: view.width
            height: 56
            radius: Theme.phoneOsmund ? Theme.radiusLg : 20
            color: Theme.alpha(Theme.c.surface, rowMa.pressed ? 0.95 : 0.8)
            border.width: Theme.phoneOsmund ? 1 : 0
            border.color: Theme.c.border
            PhoneNoteIcon { x: Theme.space3; anchors.verticalCenter: parent.verticalCenter; from: row.modelData; size: 32 }
            Column {
                x: 56
                width: parent.width - 56 - Theme.space3
                anchors.verticalCenter: parent.verticalCenter
                Text { width: parent.width; elide: Text.ElideRight; text: row.modelData.title; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textMd; font.weight: Font.DemiBold }
                Text { visible: text !== ""; width: parent.width; elide: Text.ElideRight; maximumLineCount: 1; text: row.modelData.line.split("\n").join(" "); textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textSm }
            }
            MouseArea { id: rowMa; anchors.fill: parent; onClicked: view.tapped(row.modelData.id) }
        }
    }
    Text { visible: view.more > 0; width: parent.width; horizontalAlignment: Text.AlignHCenter; text: "and " + view.more + " more"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textSm }
}
