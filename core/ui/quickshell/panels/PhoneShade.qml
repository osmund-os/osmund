import Quickshell
import Quickshell.Io
import QtQuick
import qs.controls
import qs.theme

// Pulled down from the top bar: the way into the desktop's own panels. Each tile opens the panel
// that its icon in the desktop bar opens.
Rectangle {
    id: shade
    objectName: "quick-settings"
    Accessible.role: Accessible.Pane
    Accessible.name: "Quick settings"
    property bool keyboardOn: false
    property var only: []              // tiles to show, by key; empty shows them all
    property bool camOn: true
    property bool micOn: true
    property bool locOn: false
    signal panelRequested(string name)
    signal keyboardRequested()
    signal lockRequested()
    signal halfRequested()             // use only the good part of a broken screen, or all of it again
    signal closeRequested()

    // Outdoor brightness and the camera's light. Both can end without us, so ask when this opens
    property bool sun: false
    property bool torch: false
    function flip(k) {
        const on = !(k === "sun" ? shade.sun : shade.torch);
        flipProc.command = k === "sun" ? ["/usr/lib/osmund/brightness", "sun", on ? "on" : "off"] : ["/usr/lib/osmund/torch", on ? "on" : "off"];
        flipProc.running = true;
    }
    onVisibleChanged: if (shade.visible && Theme.phone) { lightsRead.running = true; shade.look(); }
    Process { id: flipProc; onExited: (code, status) => lightsRead.running = true }
    Process {
        id: lightsRead
        command: ["sh", "-c", "/usr/lib/osmund/brightness sun get; /usr/lib/osmund/torch get"]
        stdout: StdioCollector { id: lightsOut }
        onExited: (code, status) => { const w = lightsOut.text.trim().split("\n"); shade.sun = w[0] === "on"; shade.torch = w[1] === "on"; }
    }

    Component.onCompleted: privRead.running = true
    function toggleSensor(sensor, cur) {
        privSet.sensor = sensor;
        privSet.stateArg = cur ? "off" : "on";
        privSet.running = true;
    }
    Process {
        id: privRead
        command: ["/usr/lib/osmund/privacy-switches", "status"]
        stdout: StdioCollector { id: pReadOut }
        onExited: (code, status) => {
            try {
                const j = JSON.parse(pReadOut.text);
                if (j && j.ok) { shade.camOn = j.camera !== false; shade.micOn = j.microphone !== false; shade.locOn = j.location === true; }
            } catch (e) {}
        }
    }
    Process {
        id: privSet
        property string sensor: ""
        property string stateArg: "off"
        command: ["sudo", "-n", "/usr/lib/osmund/privacy-switches", "set", sensor, stateArg]
        stdout: StdioCollector { id: pSetOut }
        onExited: (code, status) => {
            try {
                const j = JSON.parse(pSetOut.text);
                if (j && j.ok) { shade.camOn = j.camera !== false; shade.micOn = j.microphone !== false; shade.locOn = j.location === true; }
            } catch (e) {}
        }
    }

    property int fullHeight: 0         // the room there is: iOS and Android use all of it
    readonly property bool plain: Theme.phoneOsmund
    // The good part of a broken screen: every switch still in sight, without scrolling
    readonly property bool low: DisplaySafeArea.low
    height: shade.plain ? col.height + 32 : shade.fullHeight
    radius: shade.plain ? Theme.panelRadius(Theme.radiusLg) : 0
    color: shade.plain ? Theme.panelBg : "transparent"
    border.width: shade.plain ? 1 : 0
    border.color: Theme.panelBorder
    GlassRim { visible: shade.plain }
    // Swiping up puts it away, wherever the finger starts
    readonly property int swipe: 40
    MouseArea {
        anchors.fill: parent
        property real from: 0
        onPressed: m => { from = m.y; }
        onReleased: m => { if (from - m.y > shade.swipe) shade.closeRequested(); }
    }

    PhoneShadeIos { visible: Theme.phoneIos; anchors.fill: parent; shade: shade }
    PhoneShadeAndroid { visible: Theme.phoneAndroid; anchors.fill: parent; shade: shade }

    // Whether a switch is on, and what a tap on it does: the same in every style
    function isOn(k) {
        return k === "keyboard" ? shade.keyboardOn : k === "sun" ? shade.sun : k === "torch" ? shade.torch : k === "priv-cam" ? shade.camOn
            : k === "priv-mic" ? shade.micOn : k === "priv-loc" ? shade.locOn : k === "bluetooth" ? shade.bt.on : k === "network" ? shade.online : k === "look" ? Theme.dark : k === "half" ? DisplaySafeArea.on : false;
    }
    // Bluetooth, and what is connected to it, from PhoneBluez
    property var bt: ({ present: false, on: false, devices: [] })
    readonly property var btDevices: shade.bt.devices.filter(d => d.connected)
    readonly property string btName: !shade.bt.present ? "Not found" : !shade.bt.on ? "Off" : shade.btDevices.length === 0 ? "On, nothing connected" : shade.btDevices.map(d => d.name + (d.battery !== null ? " " + d.battery + "%" : "")).join(", ")
    signal bluetoothRequested(bool on)
    // Holding a switch opens its page. One timer for all: in our engine one inside a tile never goes off
    property string pressing: ""
    property bool wasHeld: false
    function press(k) { shade.wasHeld = false; shade.pressing = k; if (k === "bluetooth") holdTimer.restart(); }
    function letGo() { holdTimer.stop(); }
    Timer { id: holdTimer; interval: 450; onTriggered: { shade.wasHeld = true; shade.panelRequested(shade.pressing); } }
    property var bat: ({ present: false })
    Process {
        id: batProc
        command: ["/usr/lib/osmund/battery"]
        stdout: StdioCollector { id: batOut }
        onExited: (code, status) => { try { shade.bat = JSON.parse(batOut.text); } catch (e) {} }
    }
    function look() { batProc.running = true; }
    Timer { interval: 5000; repeat: true; running: shade.visible && Theme.phone; onTriggered: shade.look() }
    property bool online: false
    property string network: ""
    function go(k) {
        if (k === "look") Theme.saveLook(!Theme.dark);
        else if (k === "sun" || k === "torch") shade.flip(k);
        else if (k === "bluetooth") shade.bluetoothRequested(!shade.bt.on);
        else if (k === "keyboard") shade.keyboardRequested();
        else if (k === "lock") shade.lockRequested();
        else if (k === "half") shade.halfRequested();
        else if (k === "priv-cam") shade.toggleSensor("camera", shade.camOn);
        else if (k === "priv-mic") shade.toggleSensor("microphone", shade.micOn);
        else if (k === "priv-loc") shade.toggleSensor("location", shade.locOn);
        else shade.panelRequested(k);
    }

    Column {
        id: col
        visible: shade.plain
        x: 16
        y: 16
        width: parent.width - 32
        spacing: shade.low ? 10 : 16
        Item {
            visible: !shade.low
            width: parent.width
            height: 28
            OsmundWordmark { size: 26; anchors.verticalCenter: parent.verticalCenter }
            Text {
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                text: Qt.formatDate(new Date(), "ddd d MMM")
                color: Theme.c.muted
                font.family: Theme.mono
                font.pixelSize: Theme.textSm
            }
        }
        PhoneSlider { visible: Theme.phone; width: parent.width }
        PhoneSlider { visible: Theme.phone; name: "Media volume"; icon: "sound"; read: ["/usr/lib/osmund/volume", "get"]; field: "media"; write: ["/usr/lib/osmund/volume", "set", "media"]; least: 0; width: parent.width }
        PhoneBattery { visible: Theme.phone && !shade.low; width: parent.width; info: shade.bat }
        Grid {
            columns: 3
            spacing: 10
            Repeater {
                model: [
                    { key: "network", icon: "wifi", label: "Wi-Fi", sub: shade.online ? shade.network : "Off" },
                    { key: "bluetooth", icon: "bluetooth", label: "Bluetooth", sub: !shade.bt.on ? "Off" : shade.btDevices.length === 0 ? "On" : shade.btDevices[0].name },
                    { key: "audio", icon: "sound", label: "Sound" },
                    { key: "power", icon: "battery", label: "Battery" },
                    { key: "notifications", icon: "bell", label: "Notifications" },
                    { key: "sun", icon: "light", label: shade.sun ? "Extra: On" : "Extra bright" },
                    { key: "torch", icon: "torch", label: shade.torch ? "Torch: On" : "Torch" },
                    { key: "half", icon: "half", label: DisplaySafeArea.on ? "Damaged: On" : "Damaged: Off", name: "Damaged screen" + (DisplaySafeArea.on ? ", on" : ", off") },
                    { key: "look", icon: Theme.dark ? "light" : "dark", label: Theme.dark ? "Light look" : "Dark look" },
                    { key: "dialer", icon: "phone", label: "Phone" },
                    { key: "messages", icon: "chat", label: "SMS" },
                    { key: "camera", icon: "camera", label: "Camera" },
                    { key: "priv-cam", icon: "camera", label: shade.camOn ? "Cam: On" : "Cam: Off" },
                    { key: "priv-mic", icon: "mic", label: shade.micOn ? "Mic: On" : "Mic: Off" },
                    { key: "priv-loc", icon: "pin", label: shade.locOn ? "GPS: On" : "GPS: Off" },
                    { key: "ai", icon: "sparkle", label: "OSmund AI" },
                    { key: "aihub", icon: "cpu", label: "AI Hub" },
                    { key: "keyboard", icon: "keyboard", label: "Keyboard" },
                    { key: "settings", icon: "settings", label: "Settings" },
                    { key: "about", icon: "info", label: "About" },
                    { key: "lock", icon: "lock", label: "Lock" },
                    { key: "session", icon: "power", label: "Power off" }
                ].filter(t => shade.only.length === 0 || shade.only.indexOf(t.key) >= 0)
                delegate: Rectangle {
                    id: tile
                    required property var modelData
                    readonly property bool on: shade.isOn(modelData.key) && ["network", "look"].indexOf(modelData.key) < 0
                    objectName: "tile-" + modelData.key
                    Accessible.role: Accessible.Button
                    Accessible.name: modelData.name || modelData.label
                    Accessible.onPressAction: tile.go()
                    function go() { shade.go(modelData.key); }
                    width: Math.floor((col.width - 20) / 3)
                    height: shade.low ? 48 : 84
                    radius: 12
                    color: tileMa.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : on ? Theme.alpha(Theme.c.accent, Theme.activeAlpha) : Theme.c.surface
                    border.width: 1
                    border.color: on || tileMa.pressed ? Theme.c.accent : Theme.c.border
                    Glyph { visible: shade.low; x: 10; anchors.verticalCenter: parent.verticalCenter; name: tile.modelData.icon; size: Theme.icon }
                    Text { visible: shade.low; x: 36; width: parent.width - 40; anchors.verticalCenter: parent.verticalCenter; elide: Text.ElideRight; text: tile.modelData.label; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textSm }
                    Column {
                        visible: !shade.low
                        anchors.centerIn: parent
                        spacing: tile.modelData.sub ? 4 : 8
                        Glyph { anchors.horizontalCenter: parent.horizontalCenter; name: tile.modelData.icon; size: 26 }
                        Text {
                            anchors.horizontalCenter: parent.horizontalCenter
                            text: tile.modelData.label
                            color: Theme.c.fg
                            font.family: Theme.font
                            font.pixelSize: Theme.textSm
                        }
                        Text {
                            visible: (tile.modelData.sub || "") !== ""
                            anchors.horizontalCenter: parent.horizontalCenter
                            width: tile.width - 12
                            horizontalAlignment: Text.AlignHCenter
                            elide: Text.ElideRight
                            text: tile.modelData.sub || ""
                            textFormat: Text.PlainText
                            color: Theme.c.muted
                            font.family: Theme.font
                            font.pixelSize: Theme.textXs
                        }
                    }
                    MouseArea {
                        id: tileMa
                        anchors.fill: parent
                        property real from: 0
                        property real moved: 0
                        onPressed: m => { from = m.y; moved = 0; shade.press(tile.modelData.key); }
                        onReleased: m => { shade.letGo(); moved = from - m.y; if (moved > shade.swipe) shade.closeRequested(); }
                        // A drag that ends on the tile it began on is not a tap
                        onClicked: if (Math.abs(moved) < 20 && !shade.wasHeld) tile.go()
                    }
                }
            }
        }
        Rectangle { visible: !shade.low; anchors.horizontalCenter: parent.horizontalCenter; width: 44; height: 4; radius: 2; color: Theme.c.border }
    }
}
