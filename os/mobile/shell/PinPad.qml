// SPDX-License-Identifier: MIT
// Number pad shared by first-time setup and the lock screen.
import QtQuick

Grid {
    id: pad
    objectName: "pin-pad"
    property var theme: ({})
    property bool dark: true
    property bool busy: false
    property string okLabel: "OK"

    signal digit(string value)
    signal backspace()
    signal accepted()

    columns: 3
    rowSpacing: 14
    columnSpacing: 22

    Repeater {
        model: ["1", "2", "3", "4", "5", "6", "7", "8", "9", "Del", "0", "OK"]
        delegate: Rectangle {
            required property string modelData
            objectName: "pin-key-" + modelData
            Accessible.role: Accessible.Button
            Accessible.name: modelData
            width: 76
            height: 76
            radius: 38
            opacity: pad.busy ? 0.4 : 1.0
            color: modelData === "OK" ? pad.theme.accent : Qt.rgba(pad.dark ? 1 : 0, pad.dark ? 1 : 0, pad.dark ? 1 : 0, 0.09)

            Text {
                anchors.centerIn: parent
                text: modelData === "OK" ? pad.okLabel : modelData
                color: modelData === "OK" ? "#ffffff" : pad.theme.fg
                font.family: "Inter"
                font.pixelSize: modelData.length > 1 ? 16 : 27
                font.weight: Font.Medium
            }
            MouseArea {
                anchors.fill: parent
                onClicked: {
                    if (pad.busy) return;
                    if (modelData === "OK") pad.accepted();
                    else if (modelData === "Del") pad.backspace();
                    else pad.digit(modelData);
                }
            }
        }
    }
}
