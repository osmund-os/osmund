import QtQuick
import qs.theme

// Number pad shared by the phone's first-time setup and lock screen.
Column {
    id: pad
    objectName: "pin-pad"
    property int entered: 0            // digits so far; they are never shown, only counted
    property bool busy: false
    // Four rows have to fit in the good part of a broken screen
    readonly property int keySize: Math.min(Theme.phoneOsmund ? 84 : 92, Math.floor((DisplaySafeArea.partH - 160) / 4))
    readonly property var words: ({ "2": "ABC", "3": "DEF", "4": "GHI", "5": "JKL", "6": "MNO", "7": "PQRS", "8": "TUV", "9": "WXYZ" })

    readonly property color dot: Theme.phoneIos ? Theme.c.fg : Theme.c.accent
    signal digit(string value)
    signal backspace()
    signal accepted()

    spacing: DisplaySafeArea.low ? 14 : 26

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
                color: on ? pad.dot : "transparent"
                border.width: 1.5
                border.color: on ? pad.dot : Theme.c.muted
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
                    : ma.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : Theme.phoneAndroid ? (del ? Theme.c.accent2 : Theme.c.surface) : del ? "transparent" : Theme.phoneIos ? Theme.alpha(Theme.c.fg, 0.16) : Theme.alpha(Theme.c.surface, 0.82)
                border.width: ok || del || !Theme.phoneOsmund ? 0 : 1
                border.color: ma.pressed ? Theme.c.accent : Theme.c.border

                Text {
                    anchors.horizontalCenter: parent.horizontalCenter
                    y: Theme.phoneIos && pad.keySize > 88 ? 13 : Math.round((parent.height - height) / 2)
                    visible: !key.ok && !key.del
                    text: key.modelData
                    color: Theme.c.fg
                    font.family: Theme.font
                    font.pixelSize: Theme.phoneIos ? 38 : 28
                    font.weight: Theme.phoneIos ? Font.Normal : Font.Medium
                }
                Text {
                    anchors.horizontalCenter: parent.horizontalCenter
                    y: 60
                    visible: Theme.phoneIos && pad.keySize > 88 && text !== ""
                    text: pad.words[key.modelData] || ""
                    color: Theme.c.fg
                    font.family: Theme.font
                    font.pixelSize: Theme.textXs
                    font.weight: Font.Bold
                    font.letterSpacing: 2
                }
                Glyph {
                    anchors.centerIn: parent
                    visible: key.ok || key.del
                    name: key.ok ? "check" : "erase"
                    size: 28
                    ink: key.ok ? Theme.onAccent : Theme.c.fg
                }
                MouseArea { id: ma; anchors.fill: parent; onPressed: key.press() }
            }
        }
    }
}
