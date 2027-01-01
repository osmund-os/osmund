//@ pragma AppId uk.osmund.mobile.setup
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import QtQuick
import qs.installer
import qs.theme

// OSmund Mobile first-time setup (OSMUND_FORM=phone). Shown once, before anyone can sign in. On a phone that is set
// up there is nothing here but a line saying so, whoever starts it: the service has the same condition, and mobile-setup refuses.
ShellRoot {
    id: root
    property bool looked: false
    property bool done: false
    property var page: null
    // Every page here has buttons that must be reached, so what is broken is kept out altogether
    Component.onCompleted: DisplaySafeArea.reach = "patch"
    FileView {
        path: Quickshell.env("OSMUND_SETUP_DONE") || "/var/lib/osmund/setup-done"
        printErrors: false
        onLoaded: { root.done = true; root.looked = true; }
        onLoadFailed: root.looked = true
    }
    PanelWindow {
        anchors { top: true; bottom: true; left: true; right: true }
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.namespace: "osmund-setup"
        // A broken part, once it is marked, stays black
        color: DisplaySafeArea.on ? "black" : Theme.c.bg
        Loader {
            x: DisplaySafeArea.left
            y: DisplaySafeArea.top
            width: DisplaySafeArea.partW
            height: DisplaySafeArea.partH
            active: root.looked && !root.done
            sourceComponent: Component { PhoneSetup { anchors.fill: parent; Component.onCompleted: root.page = this } }
        }
        Text { visible: root.done; anchors.centerIn: parent; width: parent.width - 64; horizontalAlignment: Text.AlignHCenter; wrapMode: Text.Wrap; text: "This phone is already set up."; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textLg }
    }
}
