import QtQuick
import qs.theme
import "../panels/Days.js" as Days

// The next few events, as many as there is room for.
Column {
    id: next
    property var list: []
    property int today: 0
    spacing: 2
    Repeater {
        model: next.list.slice(0, Math.max(0, Math.floor(next.height / 34)))
        delegate: Item {
            id: one
            required property var modelData
            width: next.width
            height: 32
            Text { width: parent.width; elide: Text.ElideRight; text: one.modelData.title; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
            Text { y: 16; width: parent.width; elide: Text.ElideRight; text: (one.modelData.day > next.today ? (Days.near(one.modelData.day, next.today) || Days.brief(one.modelData.day, next.today)) + " " : "") + (one.modelData.all ? (one.modelData.day > next.today ? "" : "All day") : one.modelData.day < next.today ? "until " + one.modelData.end : one.modelData.start); color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textXs }
        }
    }
}
