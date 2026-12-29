// OSmund Mobile — Liquid Glass Unified App Launcher (`AppLauncherGrid.qml`)
// Launches Native Linux ELF64, Zero-Emulation Apple iOS (.ipa AOT), and Android (.apk AOT)
// apps inside per-app Bubblewrap + seccomp + W^X + cgroup v2 freezer sandboxes.
import QtQuick

Rectangle {
    id: launcher
    objectName: "app-launcher-grid"
    Accessible.role: Accessible.Grouping
    Accessible.name: "All Apps Zero CPU Emulation"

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

    signal appLaunched(string appId, string ecosystem)
    signal closeRequested()

    radius: liquidGlass ? 26 : 16
    color: liquidGlass
        ? Qt.rgba(0.043, 0.102, 0.220, dark ? 0.66 : 0.90)
        : theme.surface
    border.width: liquidGlass ? 0 : 1
    border.color: theme.border
    implicitHeight: 380

    MobileGlassRim {
        radius: launcher.radius
        dark: launcher.dark
        glassActive: launcher.liquidGlass
        shadow: true
    }

    readonly property var apps: [
        { id: "uk.osmund.dialer", name: "Phone", eco: "Linux", badge: "VoLTE/5G" },
        { id: "uk.osmund.messages", name: "Messages", eco: "Linux", badge: "SMS/RCS" },
        { id: "uk.osmund.browser", name: "Browser", eco: "Linux", badge: "bwrap" },
        { id: "uk.osmund.wallet", name: "Wallet", eco: "Linux", badge: ".pkpass/GW" },
        { id: "uk.osmund.terminal", name: "Terminal", eco: "Linux", badge: "ARM64" },
        { id: "uk.osmund.ai", name: "Local AI", eco: "Linux", badge: "0 MB idle" },
        { id: "apple.ipa.notes", name: "iOS App", eco: "Apple", badge: "IPA AOT" },
        { id: "org.signal.android", name: "Signal", eco: "Android", badge: "APK AOT" },
        { id: "com.trainline.uk", name: "Trainline", eco: "Android", badge: "Frozen 0%" }
    ]

    Column {
        anchors.fill: parent
        anchors.margins: 18
        spacing: 12

        Row {
            width: parent.width
            Text {
                text: "All Apps • Zero CPU Emulation"
                color: launcher.theme.fg
                font.family: "Inter"
                font.pixelSize: 14
                font.weight: Font.DemiBold
                width: parent.width - 64
            }
            Rectangle {
                width: 64
                height: 28
                radius: 14
                color: launcher.theme.accent2
                Text {
                    anchors.centerIn: parent
                    text: "Close"
                    color: "#f8fafc"
                    font.family: "Inter"
                    font.pixelSize: 11
                }
                MouseArea {
                    anchors.fill: parent
                    onClicked: launcher.closeRequested()
                }
            }
        }

        Grid {
            width: parent.width
            columns: 3
            columnSpacing: 10
            rowSpacing: 10

            Repeater {
                model: launcher.apps
                delegate: Rectangle {
                    required property var modelData
                    objectName: "app-tile-" + modelData.id
                    Accessible.role: Accessible.Button
                    Accessible.name: modelData.name + " (" + modelData.eco + ")"
                    width: (parent.width - 20) / 3
                    height: 92
                    radius: launcher.liquidGlass ? 18 : 12
                    color: Qt.rgba(1, 1, 1, launcher.dark ? 0.08 : 0.22)

                    Column {
                        anchors.centerIn: parent
                        spacing: 4
                        Text {
                            anchors.horizontalCenter: parent.horizontalCenter
                            text: modelData.name
                            color: launcher.theme.fg
                            font.family: "Inter"
                            font.pixelSize: 13
                            font.weight: Font.DemiBold
                        }
                        Text {
                            anchors.horizontalCenter: parent.horizontalCenter
                            text: modelData.eco
                            color: modelData.eco === "Apple" ? launcher.theme.cyan : (modelData.eco === "Android" ? launcher.theme.green : launcher.theme.muted)
                            font.family: "Inter"
                            font.pixelSize: 11
                        }
                        Text {
                            anchors.horizontalCenter: parent.horizontalCenter
                            text: modelData.badge
                            color: launcher.theme.muted
                            font.family: "JetBrains Mono"
                            font.pixelSize: 9
                        }
                    }

                    MouseArea {
                        anchors.fill: parent
                        onClicked: launcher.appLaunched(modelData.id, modelData.eco)
                    }
                }
            }
        }
    }
}
