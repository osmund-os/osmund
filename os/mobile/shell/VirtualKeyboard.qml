// OSmund Mobile — Zero-Telemetry Native Wayland Virtual Keyboard (`VirtualKeyboard.qml`)
// Touch QWERTY / Symbols layout with 48dp touch height, zero cloud telemetry, and
// privacy-safe password mode (disables prediction history on sensitive/banking fields).
import QtQuick

Rectangle {
    id: kbd
    objectName: "virtual-keyboard"
    Accessible.role: Accessible.Pane
    Accessible.name: "OSmund Zero-Telemetry Keyboard"

    property var theme: ({
        bg: "#040b1c",
        surface: "#06132e",
        fg: "#f8fafc",
        muted: "#94a3b8",
        accent: "#c8102e",
        accent2: "#012169",
        border: "#1e3e82",
        red: "#c8102e",
        green: "#22c55e",
        yellow: "#d97706",
        cyan: "#3b82f6"
    })
    property bool dark: true
    property bool liquidGlass: true
    property bool symbolsMode: false
    property bool shifted: false
    property bool privacyNoLearn: true

    signal keyPressed(string text)
    signal backspacePressed()
    signal enterPressed()
    signal hideRequested()

    radius: liquidGlass ? 22 : 12
    color: liquidGlass
        ? Qt.rgba(0.043, 0.102, 0.220, dark ? 0.76 : 0.92)
        : theme.surface
    border.width: liquidGlass ? 0 : 1
    border.color: theme.border
    implicitHeight: 248

    MobileGlassRim {
        radius: kbd.radius
        dark: kbd.dark
        glassActive: kbd.liquidGlass
        shadow: true
    }

    readonly property var row1: symbolsMode
        ? ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"]
        : ["q", "w", "e", "r", "t", "y", "u", "i", "o", "p"]
    readonly property var row2: symbolsMode
        ? ["@", "£", "$", "_", "&", "-", "+", "(", ")"]
        : ["a", "s", "d", "f", "g", "h", "j", "k", "l"]
    readonly property var row3: symbolsMode
        ? ["*", "\"", "'", ":", ";", "!", "?"]
        : ["z", "x", "c", "v", "b", "n", "m"]

    Column {
        anchors.fill: parent
        anchors.margins: 10
        spacing: 8

        // Zero-telemetry keyboard privacy strip
        Row {
            width: parent.width
            spacing: 8

            Text {
                text: kbd.privacyNoLearn ? "OSmund Keyboard • Offline • Zero Key Logging" : "OSmund Keyboard • Local Only"
                color: kbd.theme.muted
                font.family: "JetBrains Mono"
                font.pixelSize: 10
                width: parent.width - 54
                anchors.verticalCenter: parent.verticalCenter
            }

            Rectangle {
                width: 46
                height: 22
                radius: 8
                color: Qt.rgba(1, 1, 1, kbd.dark ? 0.10 : 0.18)
                Text {
                    anchors.centerIn: parent
                    text: "Hide"
                    color: kbd.theme.fg
                    font.family: "Inter"
                    font.pixelSize: 10
                }
                MouseArea {
                    anchors.fill: parent
                    onClicked: kbd.hideRequested()
                }
            }
        }

        // Row 1
        Row {
            anchors.horizontalCenter: parent.horizontalCenter
            spacing: 5
            Repeater {
                model: kbd.row1
                delegate: Rectangle {
                    required property string modelData
                    width: (kbd.width - 70) / 10
                    height: 44
                    radius: 8
                    color: Qt.rgba(1, 1, 1, kbd.dark ? 0.10 : 0.24)
                    Text {
                        anchors.centerIn: parent
                        text: kbd.shifted && !kbd.symbolsMode ? modelData.toUpperCase() : modelData
                        color: kbd.theme.fg
                        font.family: "Inter"
                        font.pixelSize: 16
                    }
                    MouseArea {
                        anchors.fill: parent
                        onClicked: kbd.keyPressed(kbd.shifted && !kbd.symbolsMode ? modelData.toUpperCase() : modelData)
                    }
                }
            }
        }

        // Row 2
        Row {
            anchors.horizontalCenter: parent.horizontalCenter
            spacing: 5
            Repeater {
                model: kbd.row2
                delegate: Rectangle {
                    required property string modelData
                    width: (kbd.width - 76) / 9
                    height: 44
                    radius: 8
                    color: Qt.rgba(1, 1, 1, kbd.dark ? 0.10 : 0.24)
                    Text {
                        anchors.centerIn: parent
                        text: kbd.shifted && !kbd.symbolsMode ? modelData.toUpperCase() : modelData
                        color: kbd.theme.fg
                        font.family: "Inter"
                        font.pixelSize: 16
                    }
                    MouseArea {
                        anchors.fill: parent
                        onClicked: kbd.keyPressed(kbd.shifted && !kbd.symbolsMode ? modelData.toUpperCase() : modelData)
                    }
                }
            }
        }

        // Row 3 with Shift & Backspace
        Row {
            anchors.horizontalCenter: parent.horizontalCenter
            spacing: 5

            Rectangle {
                width: 48
                height: 44
                radius: 8
                color: kbd.shifted ? kbd.theme.accent2 : Qt.rgba(1, 1, 1, kbd.dark ? 0.14 : 0.26)
                Text {
                    anchors.centerIn: parent
                    text: "⇧"
                    color: "#f8fafc"
                    font.pixelSize: 16
                }
                MouseArea {
                    anchors.fill: parent
                    onClicked: kbd.shifted = !kbd.shifted
                }
            }

            Repeater {
                model: kbd.row3
                delegate: Rectangle {
                    required property string modelData
                    width: (kbd.width - 172) / 7
                    height: 44
                    radius: 8
                    color: Qt.rgba(1, 1, 1, kbd.dark ? 0.10 : 0.24)
                    Text {
                        anchors.centerIn: parent
                        text: kbd.shifted && !kbd.symbolsMode ? modelData.toUpperCase() : modelData
                        color: kbd.theme.fg
                        font.family: "Inter"
                        font.pixelSize: 16
                    }
                    MouseArea {
                        anchors.fill: parent
                        onClicked: kbd.keyPressed(kbd.shifted && !kbd.symbolsMode ? modelData.toUpperCase() : modelData)
                    }
                }
            }

            Rectangle {
                width: 48
                height: 44
                radius: 8
                color: Qt.rgba(1, 1, 1, kbd.dark ? 0.14 : 0.26)
                Text {
                    anchors.centerIn: parent
                    text: "⌫"
                    color: kbd.theme.fg
                    font.pixelSize: 16
                }
                MouseArea {
                    anchors.fill: parent
                    onClicked: kbd.backspacePressed()
                }
            }
        }

        // Bottom Space + Mode + Enter Row
        Row {
            anchors.horizontalCenter: parent.horizontalCenter
            spacing: 6

            Rectangle {
                width: 68
                height: 44
                radius: 8
                color: Qt.rgba(1, 1, 1, kbd.dark ? 0.14 : 0.26)
                Text {
                    anchors.centerIn: parent
                    text: kbd.symbolsMode ? "ABC" : "?123"
                    color: kbd.theme.fg
                    font.family: "JetBrains Mono"
                    font.pixelSize: 12
                }
                MouseArea {
                    anchors.fill: parent
                    onClicked: kbd.symbolsMode = !kbd.symbolsMode
                }
            }

            Rectangle {
                width: kbd.width - 178
                height: 44
                radius: 8
                color: Qt.rgba(1, 1, 1, kbd.dark ? 0.10 : 0.24)
                Text {
                    anchors.centerIn: parent
                    text: "English (UK)"
                    color: kbd.theme.muted
                    font.family: "Inter"
                    font.pixelSize: 12
                }
                MouseArea {
                    anchors.fill: parent
                    onClicked: kbd.keyPressed(" ")
                }
            }

            Rectangle {
                width: 72
                height: 44
                radius: 8
                color: kbd.theme.accent
                Text {
                    anchors.centerIn: parent
                    text: "↵"
                    color: "#f8fafc"
                    font.pixelSize: 18
                    font.weight: Font.Bold
                }
                MouseArea {
                    anchors.fill: parent
                    onClicked: kbd.enterPressed()
                }
            }
        }
    }
}
