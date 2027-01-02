import QtQuick
import qs.controls
import qs.theme

// The pull-down in the iOS style: groups of round switches and two tall sliders, over the wallpaper.
Item {
    id: view
    Accessible.role: Accessible.Pane
    Accessible.name: "Controls"
    property var shade: null           // PhoneShade: what is on, and what a tap does
    readonly property int side: Math.floor((width - 56 - 16) / 2)
    readonly property color card: Theme.dark ? Qt.rgba(0.2, 0.2, 0.24, 0.72) : Qt.rgba(1, 1, 1, 0.62)
    readonly property bool low: DisplaySafeArea.low
    readonly property int gridY: view.low ? 8 : Math.max(76, DisplaySafeArea.skipTop - Theme.phoneBarH + 8)
    readonly property int small: Math.min(72, Math.floor((side - 42) / 2))          // the four in the first card
    readonly property int big: Math.min(view.low ? 76 : 84, Math.floor((width - 80) / 4))
    readonly property int gap: view.low ? 14 : 20

    PhoneBackdrop { x: 0; y: -Theme.phoneBarH; width: parent.width; height: parent.height + Theme.phoneBarH + Theme.phoneNavH }
    Rectangle { anchors.fill: parent; color: Theme.phoneVeil }
    MouseArea {
        anchors.fill: parent
        property real from: 0
        onPressed: m => { from = m.y; }
        onReleased: view.shade.closeRequested()
    }

    // Connection and the privacy switches
    Rectangle {
        x: 28
        y: view.gridY
        width: view.side
        height: view.side
        radius: 40
        color: view.card
        MouseArea { anchors.fill: parent }
        Grid {
            anchors.centerIn: parent
            columns: 2
            spacing: 18
            PhoneRound { key: "network"; name: "Wi-Fi"; icon: "wifi"; width: view.small; on: view.shade.isOn("network"); onPressed: view.shade.go("network") }
            PhoneRound { key: "priv-mic"; name: "Microphone"; icon: "mic"; width: view.small; lit: Theme.c.green; on: view.shade.isOn("priv-mic"); onPressed: view.shade.go("priv-mic") }
            PhoneRound { key: "priv-cam"; name: "Camera"; icon: "camera"; width: view.small; lit: Theme.c.green; on: view.shade.isOn("priv-cam"); onPressed: view.shade.go("priv-cam") }
            PhoneRound { key: "priv-loc"; name: "Location"; icon: "pin"; width: view.small; on: view.shade.isOn("priv-loc"); onPressed: view.shade.go("priv-loc") }
        }
    }
    // Brightness and volume
    Row {
        x: 28 + view.side + 16
        y: view.gridY
        spacing: 16
        PhoneShadeLevel { width: Math.floor((view.side - 16) / 2); height: view.side; name: "Brightness"; icon: "light" }
        PhoneShadeLevel { width: Math.floor((view.side - 16) / 2); height: view.side; name: "Media volume"; icon: "sound"; read: ["/usr/lib/osmund/volume", "get"]; field: "media"; write: ["/usr/lib/osmund/volume", "set", "media"]; least: 0 }
    }
    Row {
        x: 28
        y: view.gridY + view.side + view.gap
        spacing: Math.floor((view.width - 56 - 4 * view.big) / 3)
        Repeater {
            model: [ { key: "torch", icon: "torch", name: "Torch" }, { key: "look", icon: "dark", name: "Dark look" }, { key: "sun", icon: "light", name: "Extra bright" }, { key: "lock", icon: "lock", name: "Lock" } ]
            delegate: PhoneRound {
                required property var modelData
                key: modelData.key; name: modelData.name; icon: modelData.icon
                width: view.big
                unlit: view.card
                lit: "white"
                on: view.shade.isOn(modelData.key)
                onPressed: view.shade.go(modelData.key)
            }
        }
    }
    Row {
        x: 28
        y: view.gridY + view.side + view.big + 2 * view.gap
        spacing: Math.floor((view.width - 56 - 4 * view.big) / 3)
        PhoneRound { key: "bluetooth"; name: "Bluetooth"; icon: "bluetooth"; width: view.big; unlit: view.card; on: view.shade.isOn("bluetooth"); onTouched: view.shade.press("bluetooth"); onLetGo: view.shade.letGo(); onPressed: if (!view.shade.wasHeld) view.shade.go("bluetooth") }
        PhoneRound { key: "settings"; name: "Settings"; icon: "settings"; width: view.big; unlit: view.card; onPressed: view.shade.go("settings") }
        PhoneRound { key: "half"; name: "Damaged screen"; icon: "half"; width: view.big; unlit: view.card; lit: "white"; on: view.shade.isOn("half"); onPressed: view.shade.go("half") }
        PhoneRound {
            key: "notifications"; name: "Notifications" + (view.shade && view.shade.hasNotes ? ", " + view.shade.notes.many + " new" : ""); icon: "bell"; width: view.big; unlit: view.card; onPressed: view.shade.go("notifications")
            Rectangle { visible: !!view.shade && view.shade.hasNotes; anchors.right: parent.right; width: 26; height: 26; radius: 13; color: Theme.c.red; Text { anchors.centerIn: parent; text: view.shade && view.shade.hasNotes ? view.shade.notes.many : ""; color: Theme.onColor(Theme.c.red); font.family: Theme.font; font.pixelSize: Theme.textXs; font.weight: Font.Bold } }
        }
    }
    // In words: what it is connected to, and the battery
    Column {
        x: 28
        y: view.gridY + view.side + 2 * view.big + 3 * view.gap
        visible: !view.low
        width: view.width - 56
        spacing: 12
        Rectangle {
            width: parent.width
            height: 88
            radius: 24
            color: view.card
            Repeater {
                model: [ { key: "network", icon: "wifi", name: "Wi-Fi" }, { key: "bluetooth", icon: "bluetooth", name: "Bluetooth" } ]
                delegate: Item {
                    id: said
                    required property var modelData
                    required property int index
                    y: 4 + index * 40
                    width: parent.width
                    height: 40
                    Glyph { x: 18; anchors.verticalCenter: parent.verticalCenter; name: said.modelData.icon; size: 20; ink: Theme.c.fg }
                    Text { x: 52; anchors.verticalCenter: parent.verticalCenter; text: said.modelData.name; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textMd; font.weight: Font.DemiBold }
                    Text { x: 140; width: parent.width - 158; anchors.verticalCenter: parent.verticalCenter; horizontalAlignment: Text.AlignRight; elide: Text.ElideRight; text: said.modelData.key === "network" ? (view.shade.network !== "" ? view.shade.network : "Not connected") : view.shade.btName; textFormat: Text.PlainText; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
                }
            }
        }
        PhoneBattery { width: parent.width; color: view.card; info: view.shade ? view.shade.bat : ({ present: false }) }
    }
}
