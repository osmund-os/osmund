import QtQuick

// Shared OSmund Core layout module: Windows 11 (1:1)
// Consumed identically by OSmund Linux (osmund-layout-windows) and OSmund Windows.
QtObject {
    readonly property string layoutId: "windows-11"
    readonly property string displayName: "Windows 11"
    readonly property string barEdge: "bottom"
    readonly property int barHeightPx: 48
    readonly property string taskbarAlign: "centered"
    readonly property string dockMode: "hidden"
    readonly property string launcherStyle: "start-menu-center"
    readonly property string titlebarButtons: "right-icons"
    readonly property bool showSystemTrayRight: true
}
