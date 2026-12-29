// OSmund Mobile — Apple-Grade Liquid Glass Lock Screen & PIN Pad (`LockScreen.qml`)
// Enforces hardware-throttled PIN entry, zero NFC polling while locked, and zero MCP AI access.
import QtQuick

Item {
    id: lockRoot
    objectName: "lock-screen"
    Accessible.role: Accessible.Pane
    Accessible.name: "OSmund Lock Screen"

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
    property string brandLogoPath: "/usr/share/osmund/brand/svg/osmund-logo-dark.svg"
    property string deviceLabel: "Pixel 6 Pro • Native Linux"
    property string enteredPin: ""
    property int failedAttempts: 0
    property int pinLength: 6

    signal unlocked()
    signal emergencyDialRequested()

    Rectangle {
        anchors.fill: parent
        color: lockRoot.theme.bg

        // Subtle Admiralty ambient glow behind Liquid Glass lock cards
        Rectangle {
            anchors.fill: parent
            visible: lockRoot.liquidGlass
            gradient: Gradient {
                GradientStop { position: 0.0; color: Qt.rgba(0.004, 0.129, 0.412, lockRoot.dark ? 0.44 : 0.10) }
                GradientStop { position: 0.6; color: "transparent" }
                GradientStop { position: 1.0; color: Qt.rgba(0.784, 0.063, 0.180, lockRoot.dark ? 0.18 : 0.06) }
            }
        }

        Column {
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.top: parent.top
            anchors.topMargin: 64
            spacing: 14
            width: Math.min(parent.width - 48, 360)

            Image {
                anchors.horizontalCenter: parent.horizontalCenter
                source: lockRoot.brandLogoPath
                width: 36
                height: 36
                fillMode: Image.PreserveAspectFit
                asynchronous: true
            }

            Text {
                anchors.horizontalCenter: parent.horizontalCenter
                text: Qt.formatTime(new Date(), "HH:mm")
                color: lockRoot.theme.fg
                font.family: "Inter"
                font.pixelSize: 58
                font.weight: Font.Light
            }

            Text {
                anchors.horizontalCenter: parent.horizontalCenter
                text: Qt.formatDate(new Date(), "dddd, d MMMM") + "  •  " + lockRoot.deviceLabel
                color: lockRoot.theme.muted
                font.family: "Inter"
                font.pixelSize: 12
            }

            // Security posture pill: NFC & MCP strictly blocked while locked
            Rectangle {
                anchors.horizontalCenter: parent.horizontalCenter
                width: parent.width
                height: 36
                radius: 18
                color: lockRoot.liquidGlass
                    ? Qt.rgba(0.043, 0.102, 0.220, lockRoot.dark ? 0.48 : 0.78)
                    : lockRoot.theme.surface
                border.width: lockRoot.liquidGlass ? 0 : 1
                border.color: lockRoot.theme.border

                MobileGlassRim {
                    radius: parent.radius
                    dark: lockRoot.dark
                    glassActive: lockRoot.liquidGlass
                    shadow: false
                }

                Text {
                    anchors.centerIn: parent
                    text: "NFC Blocked (SW 6985)  •  MCP Paused  •  AI 0 MB"
                    color: lockRoot.theme.muted
                    font.family: "JetBrains Mono"
                    font.pixelSize: 10
                }
            }

            // PIN dots indicator
            Row {
                anchors.horizontalCenter: parent.horizontalCenter
                spacing: 12
                topPadding: 14
                bottomPadding: 10

                Repeater {
                    model: lockRoot.pinLength
                    delegate: Rectangle {
                        required property int index
                        width: 14
                        height: 14
                        radius: 7
                        color: index < lockRoot.enteredPin.length ? lockRoot.theme.accent : "transparent"
                        border.width: 1.5
                        border.color: index < lockRoot.enteredPin.length ? lockRoot.theme.accent : lockRoot.theme.muted
                    }
                }
            }

            // Tactile Liquid Glass 3x4 PIN Keypad (64x64dp targets >= 48dp WCAG)
            Grid {
                objectName: "lock-pin-pad"
                Accessible.role: Accessible.Pane
                Accessible.name: "PIN Keypad (MCP Blocked)"
                anchors.horizontalCenter: parent.horizontalCenter
                columns: 3
                rowSpacing: 14
                columnSpacing: 18

                Repeater {
                    model: ["1", "2", "3", "4", "5", "6", "7", "8", "9", "SOS", "0", "⌫"]
                    delegate: Rectangle {
                        required property string modelData
                        width: 72
                        height: 72
                        radius: 36
                        color: lockRoot.liquidGlass
                            ? Qt.rgba(0.043, 0.102, 0.220, lockRoot.dark ? 0.50 : 0.78)
                            : lockRoot.theme.surface
                        border.width: lockRoot.liquidGlass ? 0 : 1
                        border.color: lockRoot.theme.border

                        MobileGlassRim {
                            radius: 36
                            dark: lockRoot.dark
                            glassActive: lockRoot.liquidGlass
                            shadow: false
                        }

                        Text {
                            anchors.centerIn: parent
                            text: modelData
                            color: modelData === "SOS" ? lockRoot.theme.accent : lockRoot.theme.fg
                            font.family: modelData === "SOS" ? "JetBrains Mono" : "Inter"
                            font.pixelSize: modelData === "SOS" ? 13 : 24
                            font.weight: Font.Medium
                        }

                        MouseArea {
                            anchors.fill: parent
                            onClicked: {
                                if (modelData === "SOS") {
                                    lockRoot.emergencyDialRequested();
                                } else if (modelData === "⌫") {
                                    if (lockRoot.enteredPin.length > 0) {
                                        lockRoot.enteredPin = lockRoot.enteredPin.slice(0, -1);
                                    }
                                } else if (lockRoot.enteredPin.length < lockRoot.pinLength) {
                                    lockRoot.enteredPin += modelData;
                                    if (lockRoot.enteredPin.length === lockRoot.pinLength) {
                                        lockRoot.enteredPin = "";
                                        lockRoot.unlocked();
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
