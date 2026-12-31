import Quickshell.Io
import QtQuick
import qs.theme

// The screen's brightness: a wide bar to slide a finger along, anywhere on it.
Rectangle {
    id: bar
    objectName: "brightness"
    property real level: 0.5
    property int sent: -1
    readonly property int wanted: Math.round(level * 100)
    readonly property bool shown: visible
    onShownChanged: if (shown) readProc.running = true
    Component.onCompleted: readProc.running = true
    Accessible.role: Accessible.Slider
    Accessible.name: "Brightness"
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
        setProc.command = ["/usr/lib/osmund/brightness", "set", String(bar.wanted)];
        setProc.running = true;
    }
    Process {
        id: readProc
        command: ["/usr/lib/osmund/brightness", "get"]
        stdout: StdioCollector { id: readOut }
        onExited: (code, status) => {
            const v = parseInt(readOut.text);
            if (code === 0 && !isNaN(v) && !slide.pressed) { bar.level = v / 100; bar.sent = v; }
        }
    }
    Process { id: setProc; onExited: (code, status) => bar.send() }

    Rectangle {
        width: Math.max(bar.height, Math.round(parent.width * bar.level))
        height: parent.height
        radius: bar.radius
        color: Theme.alpha(Theme.c.accent, Theme.activeAlpha)
        border.width: 1
        border.color: Theme.c.accent
    }
    Glyph { x: 16; anchors.verticalCenter: parent.verticalCenter; name: "light"; size: Theme.iconLg; ink: Theme.c.fg }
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
        function at(x) { bar.level = Math.max(0.01, Math.min(1, x / width)); bar.send(); }
        onPressed: m => at(m.x)
        onPositionChanged: m => { if (pressed) at(m.x); }
        onReleased: m => bar.send()
    }
}
