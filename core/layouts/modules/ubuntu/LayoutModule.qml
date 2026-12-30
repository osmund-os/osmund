import QtQuick

// Shared OSmund Core layout module: Ubuntu (top bar + left rail dock)
// Consumed identically by OSmund Linux (osmund-layout-ubuntu) and OSmund Windows.
QtObject {
    readonly property string layoutId: "ubuntu"
    readonly property string displayName: "Ubuntu"
    readonly property string barEdge: "top"
    readonly property int barHeightPx: 28
    readonly property string taskbarAlign: "none"
    readonly property string dockMode: "left-rail"
    readonly property string launcherStyle: "start-menu-left"
    readonly property string titlebarButtons: "right-icons"
}
