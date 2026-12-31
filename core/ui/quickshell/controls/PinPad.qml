import QtQuick
import qs.theme

// Number pad shared by the phone's first-time setup and lock screen.
Column {
    id: pad
    objectName: "pin-pad"
    property int entered: 0            // digits so far; they are never shown, only counted
    property bool busy: false
    readonly property int keySize: 84

    signal digit(string value)
    signal backspace()
    signal accepted()

    spacing: 26

    Row {
        anchors.horizontalCenter: parent.horizontalCenter
        spacing: 14
        Accessible.role: Accessible.StaticText
        Accessible.name: pad.entered + " digits entered"
        Repeater {
            model: Math.max(1, pad.entered)
            delegate: Rectangle {
                required property int index
                readonly property bool on: index < pad.entered
                width: 16
                height: 16
                radius: Theme.radiusMd
                color: on ? Theme.c.accent : "transparent"
                border.width: 1.5
                border.color: on ? Theme.c.accent : Theme.c.muted
            }
        }
    }

    Grid {
        anchors.horizontalCenter: parent.horizontalCenter
        columns: 3
        rowSpacing: 12
        columnSpacing: 26
        Repeater {
            model: ["1", "2", "3", "4", "5", "6", "7", "8", "9", "Del", "0", "OK"]
            delegate: Rectangle {
                id: key
                required property string modelData
                readonly property bool ok: modelData === "OK"
                readonly property bool del: modelData === "Del"
                objectName: "pin-key-" + modelData
                Accessible.role: Accessible.Button
                Accessible.name: del ? "Delete" : modelData
                Accessible.onPressAction: key.press()
                function press() {
                    if (pad.busy) return;
                    if (key.ok) pad.accepted();
                    else if (key.del) pad.backspace();
                    else pad.digit(key.modelData);
                }
                width: pad.keySize
                height: pad.keySize
                radius: height / 2
                opacity: pad.busy ? Theme.disabledOpacity : 1
                color: ok ? (ma.pressed ? Qt.darker(Theme.c.accent, 1.18) : Theme.c.accent)
                    : ma.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : del ? "transparent" : Theme.alpha(Theme.c.surface, 0.82)
                border.width: ok || del ? 0 : 1
                border.color: ma.pressed ? Theme.c.accent : Theme.c.border

                Text {
                    anchors.centerIn: parent
                    visible: !key.ok && !key.del
                    text: key.modelData
                    color: Theme.c.fg
                    font.family: Theme.font
                    font.pixelSize: 28
                    font.weight: Font.Medium
                }
                Glyph {
                    anchors.centerIn: parent
                    visible: key.ok || key.del
                    name: key.ok ? "check" : "erase"
                    size: 28
                    ink: key.ok ? Theme.onAccent : Theme.c.fg
                }
                MouseArea { id: ma; anchors.fill: parent; onClicked: key.press() }
            }
        }
    }
}
