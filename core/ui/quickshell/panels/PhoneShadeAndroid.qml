import QtQuick
import qs.controls
import qs.theme

// The pull-down in the Android style: brightness across the top, then wide tiles that say their state.
Rectangle {
    id: view
    property var shade: null           // PhoneShade: what is on, and what a tap does
    readonly property bool low: DisplaySafeArea.low
    readonly property bool tight: view.shade ? view.shade.tight : view.low
    readonly property int pageEnd: page.y + page.height
    color: Theme.c.bg
    MouseArea {
        anchors.fill: parent
        property real from: 0
        onPressed: m => { from = m.y; }
        onReleased: m => { if (from - m.y > 40 || m.y > page.y + page.height + 20) view.shade.closeRequested(); }
    }
    Column {
        id: page
        visible: !(view.shade && view.shade.paged && view.shade.listed)
        x: 20
        y: Math.max(14, DisplaySafeArea.skipTop - Theme.phoneBarH + 8)
        width: parent.width - 40
        spacing: view.low ? 6 : view.tight ? 10 : 14
        Text { visible: !view.low; text: Qt.formatDate(new Date(), "ddd, d MMM") + (view.visible ? "" : " "); color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.Medium }
        PhoneSlider { width: parent.width; height: view.low ? 48 : 56; radius: height / 2 }
        PhoneSlider { width: parent.width; height: view.low ? 48 : 56; radius: height / 2; name: "Media volume"; icon: "sound"; read: ["/usr/lib/osmund/volume", "get"]; field: "media"; write: ["/usr/lib/osmund/volume", "set", "media"]; least: 0 }
        PhoneBattery { visible: !view.tight; width: parent.width; info: view.shade ? view.shade.bat : ({ present: false }) }
        Grid {
            columns: 2
            spacing: view.tight ? 6 : 10
            Repeater {
                model: [
                    { key: "network", icon: "wifi", name: "Internet" }, { key: "bluetooth", icon: "bluetooth", name: "Bluetooth" },
                    { key: "torch", icon: "torch", name: "Torch" },
                    { key: "look", icon: "dark", name: "Dark theme" }, { key: "sun", icon: "light", name: "Extra bright" },
                    { key: "priv-cam", icon: "camera", name: "Camera access" }, { key: "priv-mic", icon: "mic", name: "Mic access" },
                    { key: "priv-loc", icon: "pin", name: "Location" }, { key: "half", icon: "half", name: "Damaged screen" }, { key: "quiet", icon: "mute-bell", name: "Do not disturb" }
                ]
                delegate: Rectangle {
                    id: tile
                    required property var modelData
                    readonly property bool on: view.shade.isOn(modelData.key)
                    readonly property color ink: on ? Theme.onColor(Theme.c.accent) : Theme.c.fg
                    readonly property string state_: modelData.key === "network" && view.shade.network !== "" ? view.shade.network : modelData.key === "bluetooth" ? view.shade.btName : on ? "On" : "Off"
                    objectName: "tile-" + modelData.key
                    Accessible.role: Accessible.Button
                    Accessible.name: modelData.name + ", " + tile.state_
                    Accessible.onPressAction: view.shade.go(tile.modelData.key)
                    width: Math.floor((page.width - 10) / 2)
                    height: view.low ? 48 : view.tight ? 54 : 76
                    // On: squarer. Off: round
                    radius: on ? Math.min(24, height / 2 - 4) : height / 2
                    color: on ? Theme.c.accent : Theme.c.surface
                    opacity: tileMa.pressed ? 0.7 : 1
                    Glyph { x: 20; anchors.verticalCenter: parent.verticalCenter; name: tile.modelData.icon; size: 24; ink: tile.ink }
                    Column {
                        x: 58
                        width: parent.width - 70
                        anchors.verticalCenter: parent.verticalCenter
                        Text { width: parent.width; elide: Text.ElideRight; text: tile.modelData.name; color: tile.ink; font.family: Theme.font; font.pixelSize: Theme.textMd; font.weight: Font.DemiBold }
                        Text { width: parent.width; elide: Text.ElideRight; text: tile.state_; textFormat: Text.PlainText; color: tile.on ? tile.ink : Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
                    }
                    MouseArea { id: tileMa; anchors.fill: parent; onPressed: view.shade.press(tile.modelData.key); onReleased: view.shade.letGo(); onClicked: if (!view.shade.wasHeld) view.shade.go(tile.modelData.key) }
                }
            }
        }
        Item {
            width: parent.width
            height: 52
            // The list has a page of its own here
            Rectangle {
                visible: view.low && !!view.shade && !!view.shade.notes
                objectName: "tile-notifications"
                Accessible.role: Accessible.Button
                Accessible.name: "Notifications"
                Accessible.onPressAction: view.shade.go("notifications")
                width: 220
                height: 52
                radius: 26
                color: Theme.c.surface
                Glyph { x: 18; anchors.verticalCenter: parent.verticalCenter; name: "bell"; size: 22 }
                Text { x: 52; anchors.verticalCenter: parent.verticalCenter; text: view.shade && view.shade.hasNotes ? view.shade.notes.many + " new" : "Notifications"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textMd; font.weight: Font.DemiBold }
                MouseArea { anchors.fill: parent; onClicked: view.shade.go("notifications") }
            }
            Row {
                anchors.right: parent.right
                spacing: 10
                PhoneRound { key: "lock"; name: "Lock"; icon: "lock"; width: 52; unlit: Theme.c.surface; onPressed: view.shade.go("lock") }
                PhoneRound { key: "settings"; name: "Settings"; icon: "settings"; width: 52; unlit: Theme.c.surface; onPressed: view.shade.go("settings") }
            }
        }
    }
}
