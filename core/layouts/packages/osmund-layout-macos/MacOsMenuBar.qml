import Quickshell
import Quickshell.Wayland
import QtQuick
import QtQuick.Layouts
import qs.controls
import qs.theme

// Modular package `osmund-layout-macos` (loaded ONLY when macOS layout is installed/active).
// 1:1 macOS 26px top menu bar: OSmund mark, active app name, File/Edit/View/Window/Help menus,
// and right Control Centre / Wi-Fi / Battery / Clock.
PanelWindow {
    id: macBar
    objectName: "osmund.layout.macos.menubar"
    property string activeAppName: "Finder"
    property string clockText: Qt.formatDateTime(new Date(), "ddd d MMM  HH:mm")
    signal osmundMenuRequested()
    signal spotlightRequested()
    signal controlCentreRequested()

    readonly property var safeInsets: DisplaySafeArea.barInsetsFor(
        macBar.screen ? macBar.screen.name : "",
        macBar.screen ? macBar.screen.width : 1920,
        macBar.screen ? macBar.screen.height : 1080
    )

    visible: Theme.layout && Theme.layout.id === "macos"
    anchors { top: true; left: true; right: true }
    margins.top: safeInsets.top
    margins.left: safeInsets.left
    margins.right: safeInsets.right
    implicitHeight: 26
    exclusiveZone: 26
    color: "transparent"
    WlrLayershell.layer: WlrLayer.Top
    WlrLayershell.namespace: "osmund-layout-macos-menubar"

    Timer {
        interval: 15000
        running: macBar.visible
        repeat: true
        onTriggered: macBar.clockText = Qt.formatDateTime(new Date(), "ddd d MMM  HH:mm")
    }

    Rectangle {
        anchors.fill: parent
        color: Theme.barBg
        border.width: 1
        border.color: Theme.panelBorder
        GlassRim {}

        RowLayout {
            anchors.fill: parent
            anchors.leftMargin: 12
            anchors.rightMargin: 12
            spacing: 14

            ObButton {
                semanticId: "macos.menubar.osmund"
                kind: "ghost"
                text: "◎"
                accessibleName: "OSmund menu"
                implicitHeight: 22
                onClicked: macBar.osmundMenuRequested()
            }
            Text {
                objectName: "macos.menubar.active_app"
                text: macBar.activeAppName
                color: Theme.c.fg
                font.family: Theme.font
                font.pixelSize: Theme.textSm
                font.weight: Font.Bold
                Accessible.role: Accessible.StaticText
                Accessible.name: macBar.activeAppName
            }
            Repeater {
                model: ["File", "Edit", "View", "Window", "Help"]
                delegate: Text {
                    required property string modelData
                    text: modelData
                    color: Theme.c.fg
                    font.family: Theme.font
                    font.pixelSize: Theme.textSm
                    opacity: 0.86
                }
            }
            Item { Layout.fillWidth: true }
            ObButton {
                semanticId: "macos.menubar.spotlight"
                kind: "ghost"
                text: "󰍉"
                accessibleName: "Spotlight Search"
                implicitHeight: 22
                onClicked: macBar.spotlightRequested()
            }
            ObButton {
                semanticId: "macos.menubar.control_centre"
                kind: "ghost"
                text: "󰤨  󰁹  󰒓"
                accessibleName: "Control Centre"
                implicitHeight: 22
                onClicked: macBar.controlCentreRequested()
            }
            Text {
                objectName: "macos.menubar.clock"
                text: macBar.clockText
                color: Theme.c.fg
                font.family: Theme.font
                font.pixelSize: Theme.textSm
                font.weight: Font.Medium
                Accessible.role: Accessible.StaticText
                Accessible.name: macBar.clockText
            }
        }
    }
}
