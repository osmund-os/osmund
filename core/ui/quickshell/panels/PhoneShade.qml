import QtQuick
import qs.controls
import qs.theme

// Pulled down from the top bar: the way into the desktop's own panels. Each tile opens the panel
// that its icon in the desktop bar opens.
Rectangle {
    id: shade
    objectName: "quick-settings"
    Accessible.role: Accessible.Pane
    Accessible.name: "Quick settings"
    property bool keyboardOn: false
    signal panelRequested(string name)
    signal keyboardRequested()
    signal lockRequested()
    signal closeRequested()

    height: col.height + 32
    radius: Theme.panelRadius(Theme.radiusLg)
    color: Theme.panelBg
    border.width: 1
    border.color: Theme.panelBorder
    GlassRim {}
    MouseArea {
        anchors.fill: parent
        property real from: 0
        onPressed: m => { from = m.y; }
        onReleased: m => { if (from - m.y > 40) shade.closeRequested(); }
    }

    Column {
        id: col
        x: 16
        y: 16
        width: parent.width - 32
        spacing: 16
        Item {
            width: parent.width
            height: 28
            OsmundWordmark { size: 26; anchors.verticalCenter: parent.verticalCenter }
            Text {
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                text: Qt.formatDate(new Date(), "ddd d MMM")
                color: Theme.c.muted
                font.family: Theme.mono
                font.pixelSize: Theme.textSm
            }
        }
        Grid {
            columns: 3
            spacing: 10
            Repeater {
                model: [
                    { key: "network", icon: "wifi", label: "Network" },
                    { key: "bluetooth", icon: "bluetooth", label: "Bluetooth" },
                    { key: "audio", icon: "sound", label: "Sound" },
                    { key: "power", icon: "battery", label: "Battery" },
                    { key: "notifications", icon: "bell", label: "Notifications" },
                    { key: "look", icon: Theme.dark ? "light" : "dark", label: Theme.dark ? "Light look" : "Dark look" },
                    { key: "dialer", icon: "phone", label: "Phone" },
                    { key: "messages", icon: "chat", label: "SMS" },
                    { key: "ai", icon: "sparkle", label: "OSmund AI" },
                    { key: "aihub", icon: "cpu", label: "AI Hub" },
                    { key: "keyboard", icon: "keyboard", label: "Keyboard" },
                    { key: "about", icon: "info", label: "About" },
                    { key: "lock", icon: "lock", label: "Lock" },
                    { key: "session", icon: "power", label: "Power off" }
                ]
                delegate: Rectangle {
                    id: tile
                    required property var modelData
                    readonly property bool on: modelData.key === "keyboard" && shade.keyboardOn
                    objectName: "tile-" + modelData.key
                    Accessible.role: Accessible.Button
                    Accessible.name: modelData.label
                    Accessible.onPressAction: tile.go()
                    function go() {
                        const k = modelData.key;
                        if (k === "look") Theme.saveLook(!Theme.dark);
                        else if (k === "keyboard") shade.keyboardRequested();
                        else if (k === "lock") shade.lockRequested();
                        else shade.panelRequested(k);
                    }
                    width: Math.floor((col.width - 20) / 3)
                    height: 84
                    radius: 12
                    color: tileMa.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : on ? Theme.alpha(Theme.c.accent, Theme.activeAlpha) : Theme.c.surface
                    border.width: 1
                    border.color: on || tileMa.pressed ? Theme.c.accent : Theme.c.border
                    Column {
                        anchors.centerIn: parent
                        spacing: 8
                        Glyph { anchors.horizontalCenter: parent.horizontalCenter; name: tile.modelData.icon; size: 26 }
                        Text {
                            anchors.horizontalCenter: parent.horizontalCenter
                            text: tile.modelData.label
                            color: Theme.c.fg
                            font.family: Theme.font
                            font.pixelSize: Theme.textSm
                        }
                    }
                    MouseArea { id: tileMa; anchors.fill: parent; onClicked: tile.go() }
                }
            }
        }
        Rectangle { anchors.horizontalCenter: parent.horizontalCenter; width: 44; height: 4; radius: 2; color: Theme.c.border }
    }
}
