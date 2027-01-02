import QtQuick
import qs.theme

// The telephone keys, with their letters. Used to dial and to send tones during a call.
Grid {
    id: pad
    objectName: "phone-keys"
    property int keyW: Math.min(124, Math.floor((DisplaySafeArea.partW - 48) / 3))
    property int keyH: 70
    signal pressed(string key)
    signal heldZero()
    columns: 3
    rowSpacing: Theme.space2
    columnSpacing: Theme.space3
    Repeater {
        model: [ ["1", ""], ["2", "ABC"], ["3", "DEF"], ["4", "GHI"], ["5", "JKL"], ["6", "MNO"], ["7", "PQRS"], ["8", "TUV"], ["9", "WXYZ"], ["*", ""], ["0", "+"], ["#", ""] ]
        delegate: Rectangle {
            id: key
            required property var modelData
            readonly property string digit: modelData[0]
            objectName: "key-" + digit
            Accessible.role: Accessible.Button
            Accessible.name: digit === "*" ? "Star" : digit === "#" ? "Hash" : digit
            Accessible.onPressAction: pad.pressed(key.digit)
            width: pad.keyW
            height: pad.keyH
            radius: height / 2
            color: ma.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : Theme.c.surface
            border.width: 1
            border.color: ma.pressed ? Theme.c.accent : Theme.c.border
            Text { anchors.horizontalCenter: parent.horizontalCenter; y: key.modelData[1] === "" || pad.keyH < 64 ? Math.round((parent.height - height) / 2) : 9; text: key.digit; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: 28; font.weight: Font.Medium }
            Text { visible: text !== "" && pad.keyH >= 64; anchors.horizontalCenter: parent.horizontalCenter; y: 45; text: key.modelData[1]; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textXs; font.weight: Font.DemiBold }
            // On the way down, not up: fast typing never loses a digit
            MouseArea { id: ma; anchors.fill: parent; onPressed: pad.pressed(key.digit) }
            Timer { interval: 450; running: ma.pressed && key.digit === "0"; onTriggered: pad.heldZero() }
        }
    }
}
