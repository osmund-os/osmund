// SPDX-License-Identifier: MIT
// OSmund Mobile quick settings. Every switch here does what it says, or isn't shown.
import Quickshell
import QtQuick

Rectangle {
    id: drawer
    objectName: "quick-settings-drawer"
    Accessible.role: Accessible.Pane
    Accessible.name: "Quick settings"

    property var theme: ({})
    property bool dark: true
    property bool keyboardShown: false
    property bool confirmPower: false
    readonly property bool wifiOn: Networking.wifiEnabled

    signal closeRequested()
    signal toggleThemeRequested()
    signal toggleKeyboardRequested()
    signal lockRequested()

    function use(key) {
        if (key === "wifi") Quickshell.execDetached(["nmcli", "radio", "wifi", wifiOn ? "off" : "on"]);
        else if (key === "look") toggleThemeRequested();
        else if (key === "keys") toggleKeyboardRequested();
        else if (key === "lock") lockRequested();
        else if (key === "restart") Quickshell.execDetached(["systemctl", "reboot"]);
        else if (key === "off") Quickshell.execDetached(["systemctl", "poweroff"]);
        if (key === "power") confirmPower = true;
        else if (key === "cancel") confirmPower = false;
        else if (key !== "wifi" && key !== "look") closeRequested();
    }
    onVisibleChanged: if (!visible) confirmPower = false

    color: theme.surface
    radius: 26
    height: 234

    Grid {
        anchors.horizontalCenter: parent.horizontalCenter
        y: 18
        columns: 2
        columnSpacing: 12
        rowSpacing: 12
        Repeater {
            model: drawer.confirmPower ? [
                { key: "restart", title: "Restart", sub: "", on: true },
                { key: "off", title: "Turn off", sub: "", on: true },
                { key: "cancel", title: "Cancel", sub: "", on: false }
            ] : [
                { key: "wifi", title: "Wi-Fi", sub: drawer.wifiOn ? (Networking.ssid || "Not connected") : "Off", on: drawer.wifiOn },
                { key: "look", title: drawer.dark ? "Dark" : "Light", sub: "Tap to change", on: false },
                { key: "keys", title: "Keyboard", sub: drawer.keyboardShown ? "Shown" : "Hidden", on: drawer.keyboardShown },
                { key: "lock", title: "Lock", sub: "", on: false },
                { key: "power", title: "Power", sub: "Restart or turn off", on: false }
            ]
            delegate: Rectangle {
                required property var modelData
                objectName: "qs-" + modelData.key
                Accessible.role: Accessible.Button
                Accessible.name: modelData.title
                width: (drawer.width - 48) / 2
                height: 58
                radius: 18
                color: modelData.on ? drawer.theme.accent : drawer.theme.bg
                Column {
                    x: 16
                    anchors.verticalCenter: parent.verticalCenter
                    spacing: 2
                    Text {
                        text: modelData.title
                        color: modelData.on ? "#ffffff" : drawer.theme.fg
                        font.family: "Inter"
                        font.pixelSize: 16
                    }
                    Text {
                        visible: modelData.sub !== ""
                        text: modelData.sub
                        color: modelData.on ? "#ffffff" : drawer.theme.muted
                        font.family: "Inter"
                        font.pixelSize: 13
                    }
                }
                MouseArea { anchors.fill: parent; onClicked: drawer.use(modelData.key) }
            }
        }
    }
}
