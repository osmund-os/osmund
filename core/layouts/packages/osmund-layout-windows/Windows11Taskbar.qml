import Quickshell
import Quickshell.Wayland
import QtQuick
import QtQuick.Layouts
import qs.controls
import qs.theme

// Modular package `osmund-layout-windows` (loaded ONLY when Windows 11 layout is installed/active).
// 1:1 Windows 11 48px bottom centered taskbar: Start icon, centered pinned/running apps with
// active pill indicator, right system tray (Wi-Fi, Volume, Battery, Bell, Clock/Date).
PanelWindow {
    id: winBar
    objectName: "osmund.layout.windows.taskbar"
    property var pinnedApps: []
    property string clockTime: Qt.formatTime(new Date(), "HH:mm")
    property string clockDate: Qt.formatDate(new Date(), "dd/MM/yyyy")
    signal startToggled()
    signal quickSettingsToggled()
    signal notificationsToggled()
    signal appActivated(string appId)

    readonly property var safeInsets: DisplaySafeArea.barInsetsFor(
        winBar.screen ? winBar.screen.name : "",
        winBar.screen ? winBar.screen.width : 1920,
        winBar.screen ? winBar.screen.height : 1080
    )

    visible: Theme.layout && Theme.layout.id === "windows-11"
    anchors { bottom: true; left: true; right: true }
    margins.bottom: safeInsets.bottom
    margins.left: safeInsets.left
    margins.right: safeInsets.right
    implicitHeight: 48
    exclusiveZone: 48
    color: "transparent"
    WlrLayershell.layer: WlrLayer.Top
    WlrLayershell.namespace: "osmund-layout-windows-taskbar"

    Timer {
        interval: 15000
        running: winBar.visible
        repeat: true
        onTriggered: {
            const now = new Date();
            winBar.clockTime = Qt.formatTime(now, "HH:mm");
            winBar.clockDate = Qt.formatDate(now, "dd/MM/yyyy");
        }
    }

    Rectangle {
        anchors.fill: parent
        color: Theme.barBg
        border.width: 1
        border.color: Theme.panelBorder
        GlassRim {}

        // Centered Start + pinned/running app icons
        RowLayout {
            anchors.centerIn: parent
            spacing: 6

            ObButton {
                semanticId: "win11.taskbar.start"
                kind: "ghost"
                icon: "⊞"
                accessibleName: "Start"
                description: "Open Windows 11 Start menu"
                implicitWidth: 40
                implicitHeight: 38
                onClicked: winBar.startToggled()
            }

            Repeater {
                model: winBar.pinnedApps
                delegate: Rectangle {
                    required property var modelData
                    objectName: "win11.taskbar.app." + (modelData.id || modelData.name || "app")
                    implicitWidth: 40
                    implicitHeight: 38
                    radius: Theme.radiusMd
                    color: appMa.containsMouse ? Theme.alpha(Theme.c.fg, Theme.hoverAlpha) : "transparent"
                    Accessible.role: Accessible.Button
                    Accessible.name: String(modelData.name || modelData.id || "App")
                    Accessible.onPressAction: winBar.appActivated(String(modelData.id || ""))

                    Text {
                        anchors.centerIn: parent
                        text: String(modelData.glyph || "󰀻")
                        color: Theme.c.fg
                        font.family: Theme.mono
                        font.pixelSize: Theme.textLg
                    }
                    Rectangle {
                        visible: !!modelData.running
                        anchors.horizontalCenter: parent.horizontalCenter
                        anchors.bottom: parent.bottom
                        anchors.bottomMargin: 2
                        width: modelData.focused ? 16 : 6
                        height: 3
                        radius: 1.5
                        color: modelData.focused ? Theme.c.accent : Theme.c.muted
                    }
                    MouseArea {
                        id: appMa
                        anchors.fill: parent
                        hoverEnabled: true
                        cursorShape: Qt.PointingHandCursor
                        onClicked: winBar.appActivated(String(modelData.id || ""))
                    }
                }
            }
        }

        // Right system tray (Wi-Fi / Volume / Battery / Clock / Notifications)
        RowLayout {
            anchors.right: parent.right
            anchors.rightMargin: 12
            anchors.verticalCenter: parent.verticalCenter
            spacing: 8

            ObButton {
                semanticId: "win11.taskbar.quicksettings"
                kind: "ghost"
                text: "󰤨  󰕾  󰁹"
                accessibleName: "Quick settings"
                onClicked: winBar.quickSettingsToggled()
            }
            Rectangle {
                objectName: "win11.taskbar.clock"
                implicitWidth: clockCol.implicitWidth + 14
                implicitHeight: 38
                radius: Theme.radiusMd
                color: clkMa.containsMouse ? Theme.alpha(Theme.c.fg, Theme.hoverAlpha) : "transparent"
                Accessible.role: Accessible.Button
                Accessible.name: "Clock and notifications " + winBar.clockTime
                Accessible.onPressAction: winBar.notificationsToggled()

                Column {
                    id: clockCol
                    anchors.centerIn: parent
                    Text {
                        anchors.right: parent.right
                        text: winBar.clockTime
                        color: Theme.c.fg
                        font.family: Theme.font
                        font.pixelSize: Theme.textSm
                        font.weight: Font.Medium
                    }
                    Text {
                        anchors.right: parent.right
                        text: winBar.clockDate
                        color: Theme.c.muted
                        font.family: Theme.font
                        font.pixelSize: Theme.textXs
                    }
                }
                MouseArea {
                    id: clkMa
                    anchors.fill: parent
                    hoverEnabled: true
                    cursorShape: Qt.PointingHandCursor
                    onClicked: winBar.notificationsToggled()
                }
            }
        }
    }
}
