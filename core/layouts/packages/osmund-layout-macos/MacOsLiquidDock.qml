import Quickshell
import Quickshell.Wayland
import QtQuick
import QtQuick.Layouts
import qs.controls
import qs.theme

// Modular package `osmund-layout-macos` (loaded ONLY when macOS layout is installed/active).
// 1:1 macOS bottom floating Liquid Glass dock capsule with running indicator dots and hover lift.
PanelWindow {
    id: macDock
    objectName: "osmund.layout.macos.dock"
    property var dockApps: []
    signal appActivated(string appId)
    signal spotlightRequested()

    readonly property var safeInsets: DisplaySafeArea.barInsetsFor(
        macDock.screen ? macDock.screen.name : "",
        macDock.screen ? macDock.screen.width : 1920,
        macDock.screen ? macDock.screen.height : 1080
    )

    visible: Theme.layout && Theme.layout.id === "macos"
    anchors { bottom: true }
    margins.bottom: safeInsets.bottom + 8
    implicitWidth: Math.max(220, dockRow.implicitWidth + 28)
    implicitHeight: 58
    exclusiveZone: 66
    color: "transparent"
    WlrLayershell.layer: WlrLayer.Top
    WlrLayershell.namespace: "osmund-layout-macos-dock"

    Rectangle {
        anchors.fill: parent
        radius: 18
        color: Theme.panelBg
        border.width: 1
        border.color: Theme.panelBorder
        GlassRim { shadow: true }

        RowLayout {
            id: dockRow
            anchors.centerIn: parent
            spacing: 10

            Repeater {
                model: macDock.dockApps
                delegate: Item {
                    required property var modelData
                    objectName: "macos.dock.app." + (modelData.id || modelData.name || "app")
                    implicitWidth: 42
                    implicitHeight: 46
                    Accessible.role: Accessible.Button
                    Accessible.name: String(modelData.name || modelData.id || "App")
                    Accessible.onPressAction: macDock.appActivated(String(modelData.id || ""))

                    Rectangle {
                        anchors.horizontalCenter: parent.horizontalCenter
                        y: dMa.containsMouse ? 0 : 4
                        width: 38
                        height: 38
                        radius: 10
                        color: dMa.containsMouse ? Theme.alpha(Theme.c.fg, Theme.hoverAlpha) : Theme.c.surface
                        border.width: 1
                        border.color: Theme.panelBorder
                        Behavior on y { NumberAnimation { duration: Theme.fast; easing.type: Theme.easing } }
                        Text {
                            anchors.centerIn: parent
                            text: String(modelData.glyph || "󰀻")
                            color: Theme.c.fg
                            font.family: Theme.mono
                            font.pixelSize: Theme.textXl
                        }
                    }
                    // macOS running indicator dot
                    Rectangle {
                        visible: !!modelData.running
                        anchors.horizontalCenter: parent.horizontalCenter
                        anchors.bottom: parent.bottom
                        width: 4
                        height: 4
                        radius: 2
                        color: Theme.c.fg
                    }
                    MouseArea {
                        id: dMa
                        anchors.fill: parent
                        hoverEnabled: true
                        cursorShape: Qt.PointingHandCursor
                        onClicked: macDock.appActivated(String(modelData.id || ""))
                    }
                }
            }
        }
    }
}
