import QtQuick

// Shared OSmund Core layout module: macOS (1:1)
// Consumed identically by OSmund Linux (osmund-layout-macos) and OSmund Windows.
QtObject {
    readonly property string layoutId: "macos"
    readonly property string displayName: "macOS"
    readonly property string barEdge: "top"
    readonly property int barHeightPx: 26
    readonly property string taskbarAlign: "none"
    readonly property string dockMode: "bottom-pill"
    readonly property string launcherStyle: "spotlight"
    readonly property string titlebarButtons: "left-dots"
    readonly property bool dockMagnification: true
}
