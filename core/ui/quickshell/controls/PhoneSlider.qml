import Quickshell.Io
import QtQuick
import qs.theme

// A level from 0 to 100, kept by a program: brightness or a volume. A wide bar to slide a finger
// along, anywhere on it.
Rectangle {
    id: bar
    objectName: bar.name.toLowerCase()
    property string name: "Brightness"
    property string icon: "light"
    property var read: ["/usr/lib/osmund/brightness", "get"]
    property var write: ["/usr/lib/osmund/brightness", "set"]
    property string field: ""          // which part of a JSON answer, or empty for a plain number
    property real least: 0.01
    function refresh() { readProc.running = true; }
    property real level: 0.5
    property int sent: -1
    readonly property int wanted: Math.round(level * 100)
    readonly property bool shown: visible
    onShownChanged: if (shown) readProc.running = true
    Component.onCompleted: readProc.running = true
    Accessible.role: Accessible.Slider
    Accessible.name: bar.name
    Accessible.description: wanted + "%"

    height: Theme.controlH + 8
    radius: Theme.radiusLg
    clip: true
    color: Theme.c.surface
    border.width: 1
    border.color: Theme.c.border

    // One at a time while a finger moves, and always the last one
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

    Rectangle {
        visible: bar.level > 0
        width: Math.max(bar.height, Math.round(parent.width * bar.level))
        height: parent.height
        radius: bar.radius
        color: Theme.alpha(Theme.c.accent, Theme.activeAlpha)
        border.width: 1
        border.color: Theme.c.accent
    }
    Glyph { x: 16; anchors.verticalCenter: parent.verticalCenter; name: bar.icon; size: Theme.iconLg; ink: Theme.c.fg }
    Text {
        anchors.right: parent.right
        anchors.rightMargin: 16
        anchors.verticalCenter: parent.verticalCenter
        text: bar.wanted + "%"
        color: Theme.c.fg
        font.family: Theme.font
        font.pixelSize: Theme.textSm
    }
    MouseArea {
        id: slide
        anchors.fill: parent
        function at(x) { bar.level = Math.max(bar.least, Math.min(1, x / width)); bar.send(); }
        onPressed: m => at(m.x)
        onPositionChanged: m => { if (pressed) at(m.x); }
        onReleased: m => bar.send()
    }
}
