import QtQuick
import qs.theme

// A wheel of numbers to scroll with a finger: hours, minutes, seconds. It goes round, follows the
// finger, runs on a little when let go, and a tap on a number brings it to the middle.
Item {
    id: wheel
    property string name: "Hours"
    property int count: 24
    property int value: 0
    property int step: 1               // how far a screen reader moves it
    property int rowH: 56
    property int size: 34
    signal picked(int value)
    objectName: "wheel-" + wheel.name.toLowerCase()
    Accessible.role: Accessible.SpinBox
    Accessible.name: wheel.name + ", " + wheel.value
    Accessible.onIncreaseAction: wheel.turnTo(wheel.at + wheel.step)
    Accessible.onDecreaseAction: wheel.turnTo(wheel.at - wheel.step)
    width: 120
    height: rowH * 5
    clip: true

    // How many rows it has turned. It keeps counting past the end, and the number shown wraps round.
    property real at: 0
    property bool held: false
    readonly property int middle: Math.round(wheel.at)
    function number(i) { return ((i % wheel.count) + wheel.count) % wheel.count; }
    function show(v) { wheel.moving = false; wheel.at = v; wheel.value = v; }
    property bool moving: false
    function turnTo(row) {
        wheel.moving = true;
        wheel.at = row;
        const v = wheel.number(row);
        if (v !== wheel.value) { wheel.value = v; wheel.picked(v); }
    }
    Behavior on at { enabled: wheel.moving && !Theme.reduceMotion; NumberAnimation { duration: 240; easing.type: Easing.OutCubic } }

    Rectangle { anchors.centerIn: parent; width: parent.width; height: wheel.rowH; radius: Theme.radiusLg; color: Theme.c.surface; border.width: 1; border.color: Theme.c.border }
    Repeater {
        model: 7
        delegate: Text {
            required property int index
            readonly property int row: Math.floor(wheel.at) + index - 3
            readonly property bool on: row === wheel.middle
            width: wheel.width
            height: wheel.rowH
            y: Math.round((row - wheel.at + 2) * wheel.rowH)
            horizontalAlignment: Text.AlignHCenter
            verticalAlignment: Text.AlignVCenter
            text: String(wheel.number(row)).padStart(2, "0")
            color: on ? Theme.c.fg : Theme.c.muted
            font.family: Theme.mono
            font.pixelSize: wheel.size
            font.weight: on ? Font.DemiBold : Font.Normal
        }
    }
    MouseArea {
        id: finger
        objectName: wheel.objectName + "-finger"
        anchors.fill: parent
        property real fromY: 0
        property real fromAt: 0
        property real lastY: 0
        property real lastMs: 0
        property real speed: 0         // rows a millisecond
        property real furthest: 0
        onPressed: m => { wheel.moving = false; wheel.at = wheel.at; fromY = m.y; lastY = m.y; fromAt = wheel.at; lastMs = Date.now(); speed = 0; furthest = 0; wheel.held = true; }
        onPositionChanged: m => {
            if (!wheel.held) return;
            const now = Date.now(), ms = Math.max(1, now - lastMs);
            speed = 0.6 * (lastY - m.y) / wheel.rowH / ms + 0.4 * speed;
            lastY = m.y;
            lastMs = now;
            furthest = Math.max(furthest, Math.abs(m.y - fromY));
            wheel.at = fromAt + (fromY - m.y) / wheel.rowH;
        }
        onReleased: m => {
            wheel.held = false;
            if (furthest < 8) { wheel.turnTo(Math.round(fromAt) + Math.floor(m.y / wheel.rowH) - 2); return; }
            // A finger that rested before it left throws nothing
            const run = Date.now() - lastMs > 80 ? 0 : Math.max(-12, Math.min(12, speed * 170));
            wheel.turnTo(Math.round(wheel.at + run));
        }
    }
}
