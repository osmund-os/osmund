import Quickshell.Hyprland
import QtQuick

// The screens osmund-wm has already cut down to their good part: `goodPart` in its list of monitors.
// Only loaded under osmund-wm (DisplaySafeArea.qml).
QtObject {
    readonly property var names: {
        const out = [], all = Hyprland.monitors.values;
        for (let i = 0; i < all.length; i++) if (all[i].lastIpcObject && all[i].lastIpcObject.goodPart) out.push(all[i].name);
        return out;
    }
    // That list is only read again when somebody asks
    readonly property Connections listen: Connections {
        target: Hyprland
        function onRawEvent(event) { if (event.name === "safearea") Hyprland.refreshMonitors(); }
    }
}
