import QtQuick
import qs.theme

// Slide the knob to the far end to do it. For what must not happen by a stray touch, like stopping an
// alarm in your sleep. Let go early and it goes back.
Rectangle {
    id: slide
    property string text: "Slide to stop"
    property string name: "Stop"
    property string icon: "close"
    signal done()
    objectName: "slide-" + slide.name.toLowerCase()
    Accessible.role: Accessible.Button
    Accessible.name: slide.name
    Accessible.onPressAction: slide.done()

    height: 76
    radius: height / 2
    color: Theme.c.surface
    border.width: 1
    border.color: Theme.c.border
    readonly property int far: width - knob.width - 12
    property real at: 0
    property bool held: false
    property bool back: false
    onVisibleChanged: { slide.back = false; slide.held = false; slide.at = 0; }
    Behavior on at { enabled: slide.back && !Theme.reduceMotion; NumberAnimation { duration: Theme.normal; easing.type: Theme.easing } }

    Text {
        anchors.centerIn: parent
        anchors.horizontalCenterOffset: 24
        opacity: slide.at > 24 ? 0 : 1
        text: slide.text
        color: Theme.c.fg
        font.family: Theme.font
        font.pixelSize: Theme.textLg
        font.weight: Font.DemiBold
    }
    Rectangle {
        id: knob
        x: 6 + Math.round(slide.at)
        anchors.verticalCenter: parent.verticalCenter
        width: 88
        height: slide.height - 12
        radius: height / 2
        color: slide.held ? Qt.darker(Theme.c.red, 1.18) : Theme.c.red
        Glyph { anchors.centerIn: parent; name: slide.icon; size: 30; stroke: 2.2; ink: Theme.onColor(Theme.c.red) }
    }
    MouseArea {
        objectName: slide.objectName + "-finger"
        anchors.fill: parent
        anchors.margins: -36           // a thumb that wanders up or down still holds it
        property real from: 0
        onPressed: m => { slide.back = false; from = m.x; slide.held = m.x < 36 + 6 + knob.width + 24; }
        onPositionChanged: m => { if (slide.held) slide.at = Math.max(0, Math.min(slide.far, m.x - from)); }
        onReleased: m => {
            if (!slide.held) return;
            slide.held = false;
            const all = slide.at >= slide.far * 0.85;
            slide.back = true;
            slide.at = 0;
            if (all) slide.done();
        }
    }
}
