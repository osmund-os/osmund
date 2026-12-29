// OSmund Mobile — Liquid Glass Quick Settings & Hardware Privacy Drawer (`QuickSettingsDrawer.qml`)
// Top-right pull-down control centre: Radios, Hardware Kill Switches, 120Hz LTPO,
// Liquid Glass / Power Saver, Theme Toggle, Android Sandbox Freezer & 0 MiB Local AI.
import QtQuick

Rectangle {
    id: drawer
    objectName: "quick-settings-drawer"
    Accessible.role: Accessible.Pane
    Accessible.name: "Quick Privacy & Hardware Controls"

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

    property bool wifiEnabled: true
    property bool cellular5gEnabled: true
    property bool bluetoothEnabled: false
    property bool nfcEnabled: false
    property bool micKillEnabled: false
    property bool camKillEnabled: false
    property bool highRefresh120Hz: true
    property bool sandboxFrozen: true
    property real brightness: 0.72

    signal closeRequested()
    signal toggleThemeRequested()
    signal toggleLiquidGlassRequested()

    radius: liquidGlass ? 26 : 16
    color: liquidGlass
        ? Qt.rgba(0.043, 0.102, 0.220, dark ? 0.62 : 0.88)
        : theme.surface
    border.width: liquidGlass ? 0 : 1
    border.color: theme.border
    implicitHeight: 416

    MobileGlassRim {
        radius: drawer.radius
        dark: drawer.dark
        glassActive: drawer.liquidGlass
        shadow: true
    }

    Column {
        anchors.fill: parent
        anchors.margins: 18
        spacing: 12

        Row {
            width: parent.width
            spacing: 8

            Text {
                text: "Quick Privacy & Hardware Controls"
                color: drawer.theme.fg
                font.family: "Inter"
                font.pixelSize: 14
                font.weight: Font.DemiBold
                width: parent.width - 72
            }

            Rectangle {
                width: 64
                height: 28
                radius: 14
                color: drawer.theme.accent2
                Text {
                    anchors.centerIn: parent
                    text: "Done"
                    color: "#f8fafc"
                    font.family: "Inter"
                    font.pixelSize: 11
                    font.weight: Font.Medium
                }
                MouseArea {
                    anchors.fill: parent
                    onClicked: drawer.closeRequested()
                }
            }
        }

        // 2x4 Grid of 56dp Liquid Glass Hardware & Privacy Tiles
        Grid {
            width: parent.width
            columns: 2
            columnSpacing: 10
            rowSpacing: 10

            Repeater {
                model: [
                    { key: "wifi", title: "Wi-Fi 6E", active: drawer.wifiEnabled, sub: drawer.wifiEnabled ? "Random MAC" : "Off" },
                    { key: "5g", title: "5G / VoLTE", active: drawer.cellular5gEnabled, sub: drawer.cellular5gEnabled ? "ModemManager" : "Airplane" },
                    { key: "nfc", title: "NFC Radio", active: drawer.nfcEnabled, sub: drawer.nfcEnabled ? "Unlocked Only" : "Hard Off" },
                    { key: "sandbox", title: "App Sandbox", active: !drawer.sandboxFrozen, sub: drawer.sandboxFrozen ? "Frozen 0% CPU" : "Active" },
                    { key: "mic", title: "Mic Kill", active: drawer.micKillEnabled, sub: drawer.micKillEnabled ? "Hardware Muted" : "Allowed" },
                    { key: "cam", title: "Camera Kill", active: drawer.camKillEnabled, sub: drawer.camKillEnabled ? "Blocked" : "Allowed" },
                    { key: "vrr", title: "10-120Hz LTPO", active: drawer.highRefresh120Hz, sub: drawer.highRefresh120Hz ? "Adaptive VRR" : "60Hz Saver" },
                    { key: "glass", title: "Liquid Glass", active: drawer.liquidGlass, sub: drawer.liquidGlass ? "Optical Blur" : "Solid OLED" }
                ]

                delegate: Rectangle {
                    required property var modelData
                    objectName: "qs-" + modelData.key + "-toggle"
                    Accessible.role: Accessible.CheckBox
                    Accessible.name: modelData.title
                    Accessible.checked: modelData.active
                    width: (parent.width - 10) / 2
                    height: 56
                    radius: drawer.liquidGlass ? 16 : 10
                    color: modelData.active
                        ? Qt.rgba(0.004, 0.129, 0.412, drawer.dark ? 0.78 : 0.90)
                        : Qt.rgba(1, 1, 1, drawer.dark ? 0.06 : 0.18)

                    Column {
                        anchors.verticalCenter: parent.verticalCenter
                        anchors.left: parent.left
                        anchors.leftMargin: 12
                        spacing: 2

                        Text {
                            text: modelData.title
                            color: modelData.active ? "#f8fafc" : drawer.theme.fg
                            font.family: "Inter"
                            font.pixelSize: 12
                            font.weight: Font.DemiBold
                        }
                        Text {
                            text: modelData.sub
                            color: modelData.active ? "#cbd5e1" : drawer.theme.muted
                            font.family: "JetBrains Mono"
                            font.pixelSize: 10
                        }
                    }

                    MouseArea {
                        anchors.fill: parent
                        onClicked: {
                            if (modelData.key === "wifi") drawer.wifiEnabled = !drawer.wifiEnabled;
                            else if (modelData.key === "5g") drawer.cellular5gEnabled = !drawer.cellular5gEnabled;
                            else if (modelData.key === "nfc") drawer.nfcEnabled = !drawer.nfcEnabled;
                            else if (modelData.key === "sandbox") drawer.sandboxFrozen = !drawer.sandboxFrozen;
                            else if (modelData.key === "mic") drawer.micKillEnabled = !drawer.micKillEnabled;
                            else if (modelData.key === "cam") drawer.camKillEnabled = !drawer.camKillEnabled;
                            else if (modelData.key === "vrr") drawer.highRefresh120Hz = !drawer.highRefresh120Hz;
                            else if (modelData.key === "glass") drawer.toggleLiquidGlassRequested();
                        }
                    }
                }
            }
        }

        // Brightness + Theme Switch Row
        Row {
            width: parent.width
            spacing: 10

            Rectangle {
                width: parent.width - 132
                height: 44
                radius: 14
                color: Qt.rgba(1, 1, 1, drawer.dark ? 0.08 : 0.18)

                Rectangle {
                    anchors.left: parent.left
                    anchors.top: parent.top
                    anchors.bottom: parent.bottom
                    width: Math.max(24, parent.width * drawer.brightness)
                    radius: 14
                    color: drawer.theme.accent2
                }

                Text {
                    anchors.centerIn: parent
                    text: "Brightness " + Math.round(drawer.brightness * 100) + "%"
                    color: "#f8fafc"
                    font.family: "JetBrains Mono"
                    font.pixelSize: 11
                }

                MouseArea {
                    anchors.fill: parent
                    onClicked: mouse => {
                        drawer.brightness = Math.max(0.10, Math.min(1.0, mouse.x / parent.width));
                    }
                }
            }

            Rectangle {
                width: 122
                height: 44
                radius: 14
                color: drawer.theme.accent
                Text {
                    anchors.centerIn: parent
                    text: drawer.dark ? "White Cliffs" : "Admiralty"
                    color: "#f8fafc"
                    font.family: "Inter"
                    font.pixelSize: 12
                    font.weight: Font.DemiBold
                }
                MouseArea {
                    anchors.fill: parent
                    onClicked: drawer.toggleThemeRequested()
                }
            }
        }
    }
}
