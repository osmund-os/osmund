import Quickshell.Io
import QtQuick
import qs.theme

// A tall level to slide a finger along, in the iOS style's pull-down. Read and set by a program,
// as PhoneSlider does.
Rectangle {
    id: bar
    property string name: ""
    property string icon: ""
    property var read: ["/usr/lib/osmund/brightness", "get"]
    property var write: ["/usr/lib/osmund/brightness", "set"]
    property string field: ""
    property real least: 0.01
    property real level: 0.5
    property int sent: -1
    readonly property int wanted: Math.round(level * 100)
    readonly property bool shown: visible
    onShownChanged: if (shown) readProc.running = true
    objectName: "tall-" + bar.name.toLowerCase()
    Accessible.role: Accessible.Slider
    Accessible.name: bar.name
    Accessible.description: wanted + "%"
    radius: 40
    clip: true
    color: Theme.dark ? Qt.rgba(0.2, 0.2, 0.24, 0.72) : Qt.rgba(1, 1, 1, 0.62)

    function send() {
        if (setProc.running || bar.sent === bar.wanted) return;
        bar.sent = bar.wanted;
        setProc.command = bar.write.concat([String(bar.wanted)]);
        setProc.running = true;
    }
    Process {
        id: readProc
        command: bar.read
        stdout: StdioCollector { id: readOut }
        onExited: (code, status) => {
            let v = NaN;
            try { v = bar.field === "" ? parseInt(readOut.text) : JSON.parse(readOut.text)[bar.field]; } catch (e) {}
            if (code === 0 && !isNaN(v) && !slide.pressed) { bar.level = v / 100; bar.sent = v; }
        }
    }
    Process { id: setProc; onExited: (code, status) => bar.send() }

    // Filled from the bottom; only the bar itself is round
    Item {
        y: Math.round(parent.height * (1 - bar.level))
        width: parent.width
        height: parent.height - y
        clip: true
        Rectangle { y: -parent.y; width: bar.width; height: bar.height; radius: bar.radius; color: "white" }
    }
    Glyph { anchors.horizontalCenter: parent.horizontalCenter; y: parent.height - 52; name: bar.icon; size: 32; stroke: 2; ink: bar.level > 0.2 ? "black" : Theme.c.fg }
    MouseArea {
        id: slide
        anchors.fill: parent
        function at(y) { bar.level = Math.max(bar.least, Math.min(1, 1 - y / height)); bar.send(); }
        onPressed: m => at(m.y)
        onPositionChanged: m => { if (pressed) at(m.y); }
        onReleased: m => bar.send()
    }
}
