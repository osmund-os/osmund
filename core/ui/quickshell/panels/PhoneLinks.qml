import QtQuick
import qs.controls
import qs.theme

// Settings: which map and which mail service open an address. OSmund has no apps of its own for these yet, so
// they are web pages. osmund-text keeps the choice and knows the pages.
Column {
    id: page
    property var kinds: ({ maps: { all: [], chosen: "" }, mail: { all: [], chosen: "" } })
    property string note: ""
    spacing: Theme.space2
    function heard(r) { if (r.ok) page.kinds = r.choices; page.note = r.ok ? "" : r.error; }
    onVisibleChanged: if (page.visible && Theme.words) Theme.words.ask({ cmd: "choices" }, page.heard)
    Text { visible: page.note !== ""; width: parent.width; wrapMode: Text.WordWrap; text: page.note; color: Theme.redText; font.family: Theme.font; font.pixelSize: Theme.textMd }
    Repeater {
        model: [ { id: "maps", name: "Maps", icon: "pin" }, { id: "mail", name: "Email", icon: "send" } ]
        delegate: Column {
            id: kind
            required property var modelData
            readonly property var has: page.kinds[modelData.id]
            width: page.width
            spacing: Theme.space2
            Text { topPadding: Theme.space2; text: kind.modelData.name; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textLg; font.weight: Font.DemiBold }
            Rectangle {
                width: parent.width
                height: rows.height
                radius: Theme.radiusLg
                color: Theme.c.surface
                border.width: 1
                border.color: Theme.c.border
                Column {
                    id: rows
                    width: parent.width
                    Repeater {
                        model: kind.has.all.concat([{ id: "", name: "Ask the next time" }])
                        delegate: Item {
                            id: row
                            required property var modelData
                            readonly property bool on: kind.has.chosen === modelData.id
                            function pick() { Theme.words.ask({ cmd: "choose", kind: kind.modelData.id, id: row.modelData.id }, page.heard); }
                            objectName: kind.modelData.id + "-" + (modelData.id || "ask")
                            Accessible.role: Accessible.RadioButton
                            Accessible.name: modelData.name
                            Accessible.checked: row.on
                            Accessible.onPressAction: row.pick()
                            width: rows.width
                            height: Theme.rowH
                            Text { x: Theme.space4; anchors.verticalCenter: parent.verticalCenter; text: row.modelData.name; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: row.on ? Font.DemiBold : Font.Normal }
                            Glyph { visible: row.on; anchors.right: parent.right; anchors.rightMargin: Theme.space4; anchors.verticalCenter: parent.verticalCenter; name: "check"; size: Theme.icon; ink: Theme.c.accent }
                            MouseArea { anchors.fill: parent; onClicked: row.pick() }
                        }
                    }
                }
            }
        }
    }
    Text { width: parent.width; wrapMode: Text.WordWrap; text: "These are web pages, so the address goes to that service when you open it, and not before."; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd }
}
