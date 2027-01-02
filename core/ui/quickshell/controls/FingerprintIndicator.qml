import QtQuick
import qs.theme

// Shared Android-style circular fingerprint / optical UDFPS lock-screen indicator.
// Used by both `LockSurface.qml` (desktop: fprintd / Windows Hello) and `PhoneLock.qml`
// (mobile: under-display optical sensor) so every OS shares one biometric UX and icon language.
Item {
    id: fp
    objectName: "fingerprint-indicator"

    property string state: "ready"          // ready | scanning | matched | error | disabled
    property bool opticalSensor: false      // true for under-display optical sensors (brighter ring)
    property string accessibleLabel: "Fingerprint sensor"
    property int size: Theme.phone ? 68 : 56
    signal triggered()

    implicitWidth: size
    implicitHeight: size
    width: size
    height: size

    readonly property bool isScanning: fp.state === "scanning"
    readonly property bool isMatched: fp.state === "matched"
    readonly property bool isError: fp.state === "error"
    readonly property bool isDisabled: fp.state === "disabled"

    readonly property color ringColor: fp.isError ? Theme.c.red
        : fp.isMatched ? Theme.c.green
        : fp.isDisabled ? Theme.c.muted
        : Theme.c.accent

    Accessible.role: Accessible.Button
    Accessible.name: fp.accessibleLabel
    Accessible.description: fp.state
    Accessible.onPressAction: if (!fp.isDisabled) fp.triggered()

    // Outer Android-style pulse halo while actively scanning (suppressed under reduceMotion)
    Rectangle {
        id: pulseRing
        anchors.centerIn: parent
        width: fp.size + 14
        height: width
        radius: width / 2
        color: "transparent"
        border.width: 2
        border.color: Theme.alpha(fp.ringColor, fp.isScanning ? 0.55 : 0.0)
        visible: fp.isScanning && !Theme.reduceMotion
        scale: 1.0
        opacity: 0.75

        SequentialAnimation on scale {
            running: pulseRing.visible
            loops: Animation.Infinite
            NumberAnimation { from: 0.94; to: 1.08; duration: 750; easing.type: Theme.easing }
            NumberAnimation { from: 1.08; to: 0.94; duration: 750; easing.type: Theme.easing }
        }
    }

    // Core circular sensor ring
    Rectangle {
        anchors.fill: parent
        radius: width / 2
        color: fp.opticalSensor && fp.isScanning
            ? Theme.alpha(Theme.c.fg, 0.22)
            : Theme.alpha(fp.ringColor, fp.isDisabled ? 0.08 : Theme.selectedAlpha)
        border.width: 2
        border.color: fp.ringColor
        Behavior on border.color { ColorAnimation { duration: Theme.fast } }
        Behavior on color { ColorAnimation { duration: Theme.fast } }

        Glyph {
            anchors.centerIn: parent
            name: "finger"
            size: Math.round(fp.size * 0.52)
            ink: fp.isError ? Theme.c.red : (fp.isMatched ? Theme.c.green : Theme.c.fg)
        }
    }

    MouseArea {
        anchors.fill: parent
        enabled: !fp.isDisabled
        cursorShape: Qt.PointingHandCursor
        onClicked: fp.triggered()
    }
}
