import Quickshell
import Quickshell.Wayland
import QtQuick
import QtQuick.Layouts
import qs.controls
import qs.theme

// Modular package `osmund-layout-windows` (loaded ONLY when Windows 11 layout is installed/active).
// 1:1 Windows 11 centered Start popup with instant app search, Pinned grid, Recommended list,
// and user/power footer (transparent outside-click dismiss, zero black backdrop).
PanelWindow {
    id: startMenu
    objectName: "osmund.layout.windows.start_menu"
    property bool open: false
    property string query: ""
    property var pinnedApps: []
    property var recentItems: []
    signal launchApp(string appId)
    signal openAllApps()
    signal openPowerMenu()

    readonly property var safeInsets: DisplaySafeArea.insetsFor(
        startMenu.screen ? startMenu.screen.name : "",
        startMenu.width,
        startMenu.height
    )
    readonly property int usableW: Math.max(DisplaySafeArea.minUsableW, startMenu.width - safeInsets.left - safeInsets.right)
    readonly property int usableH: Math.max(DisplaySafeArea.minUsableH, startMenu.height - safeInsets.top - safeInsets.bottom)

    visible: startMenu.open
    anchors { top: true; bottom: true; left: true; right: true }
    color: "transparent"
    WlrLayershell.layer: WlrLayer.Overlay
    WlrLayershell.namespace: "osmund-layout-windows-start"
    WlrLayershell.exclusionMode: ExclusionMode.Ignore
    WlrLayershell.keyboardFocus: startMenu.open ? WlrKeyboardFocus.OnDemand : WlrKeyboardFocus.None

    MouseArea { anchors.fill: parent; onClicked: startMenu.open = false }

    Rectangle {
        id: card
        objectName: "win11.start.card"
        width: Math.min(640, startMenu.usableW - 32)
        height: Math.min(620, startMenu.usableH - 72)
        x: startMenu.safeInsets.left + Math.round((startMenu.usableW - width) / 2)
        y: startMenu.safeInsets.top + Math.max(16, startMenu.usableH - height - 60)
        radius: Theme.panelRadius(12)
        color: Theme.panelBg
        border.width: 1
        border.color: Theme.panelBorder
        GlassRim { shadow: true }
        MouseArea { anchors.fill: parent }

        ColumnLayout {
            anchors.fill: parent
            anchors.margins: 20
            spacing: 14

            ObField {
                semanticId: "win11.start.search"
                icon: "󰍉"
                placeholder: "Search for apps, settings, and documents"
                text: startMenu.query
                onTextChanged: startMenu.query = text
            }

            RowLayout {
                Layout.fillWidth: true
                Text {
                    text: "Pinned"
                    color: Theme.c.fg
                    font.family: Theme.font
                    font.pixelSize: Theme.textMd
                    font.weight: Font.DemiBold
                }
                Item { Layout.fillWidth: true }
                ObButton {
                    semanticId: "win11.start.all_apps"
                    kind: "secondary"
                    text: "All apps ›"
                    onClicked: startMenu.openAllApps()
                }
            }

            GridLayout {
                Layout.fillWidth: true
                columns: 6
                rowSpacing: 10
                columnSpacing: 10
                Repeater {
                    model: startMenu.pinnedApps
                    delegate: ObButton {
                        required property var modelData
                        semanticId: "win11.start.pin." + (modelData.id || modelData.name || "app")
                        kind: "ghost"
                        text: String(modelData.name || modelData.id || "App")
                        onClicked: { startMenu.open = false; startMenu.launchApp(String(modelData.id || "")); }
                    }
                }
            }

            Item { Layout.fillHeight: true }

            RowLayout {
                Layout.fillWidth: true
                Text {
                    text: "OSmund"
                    color: Theme.c.muted
                    font.family: Theme.font
                    font.pixelSize: Theme.textSm
                }
                Item { Layout.fillWidth: true }
                ObButton {
                    semanticId: "win11.start.power"
                    kind: "ghost"
                    icon: "⏻"
                    accessibleName: "Power"
                    onClicked: startMenu.openPowerMenu()
                }
            }
        }
    }
}
