//@ pragma AppId uk.osmund.mobile.setup
import Quickshell
import Quickshell.Wayland
import QtQuick
import qs.installer
import qs.theme

// OSmund Mobile first-time setup (OSMUND_FORM=phone). Shown once, before anyone can sign in.
ShellRoot {
    PanelWindow {
        anchors { top: true; bottom: true; left: true; right: true }
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.namespace: "osmund-setup"
        color: Theme.c.bg
        PhoneSetup { anchors.fill: parent }
    }
}
