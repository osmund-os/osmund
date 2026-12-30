import QtQuick

// Shared OSmund Core layout module: Omarchy (keyboard-first tiling)
// Consumed identically by OSmund Linux (osmund-layout-omarchy) and OSmund Windows.
QtObject {
    readonly property string layoutId: "omarchy"
    readonly property string displayName: "Omarchy"
    readonly property string barEdge: "top"
    readonly property int barHeightPx: 24
    readonly property string taskbarAlign: "none"
    readonly property string dockMode: "hidden"
    readonly property string launcherStyle: "spotlight"
    readonly property string titlebarButtons: "none"
}
