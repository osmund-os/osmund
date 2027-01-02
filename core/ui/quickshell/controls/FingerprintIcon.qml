import QtQuick
import QtQuick.Shapes
import qs.theme

// Android-style under-display optical fingerprint sensor icon for Lock Screen, AOD and Settings.
// Supports touch glow & pulse ring, HBM illumination spot over the optical sensor, enrolment
// progress arc, damped mismatch shake, and OLED-safe Always-On Display rendering.
Item {
    id: fp
    property string stateMode: "idle" // idle | scanning | error | success | aod
    property bool hbmSpot: false
    property real progress: -1        // 0.0..1.0 during enrolment, < 0 when hidden
    property real sensorRadius: 42
    property real shakeOffset: 0

    implicitWidth: sensorRadius * 2
    implicitHeight: sensorRadius * 2
    width: sensorRadius * 2
    height: sensorRadius * 2

    readonly property bool isAod: stateMode === "aod"
    readonly property bool isScanning: stateMode === "scanning"
    readonly property bool isError: stateMode === "error"
    readonly property bool isSuccess: stateMode === "success"

    function shake() {
        if (!Theme.reduceMotion) shakeAnim.restart();
    }

    SequentialAnimation {
        id: shakeAnim
        NumberAnimation { target: fp; property: "shakeOffset"; to: -10; duration: 45; easing.type: Theme.easing }
        NumberAnimation { target: fp; property: "shakeOffset"; to: 10; duration: 55; easing.type: Theme.easing }
        NumberAnimation { target: fp; property: "shakeOffset"; to: -7; duration: 55; easing.type: Theme.easing }
        NumberAnimation { target: fp; property: "shakeOffset"; to: 7; duration: 55; easing.type: Theme.easing }
        NumberAnimation { target: fp; property: "shakeOffset"; to: -3; duration: 45; easing.type: Theme.easing }
        NumberAnimation { target: fp; property: "shakeOffset"; to: 0; duration: 45; easing.type: Theme.easing }
    }

    Item {
        id: body
        anchors.fill: parent
        transform: Translate { x: fp.shakeOffset }

        // Outer expanding pulse ring during active scan
        Rectangle {
            id: pulseRing
            anchors.centerIn: parent
            width: parent.width
            height: parent.height
            radius: width / 2
            color: "transparent"
            border.width: 2
            border.color: Theme.alpha(Theme.c.cyan, 0.7)
            visible: fp.isScanning && !Theme.reduceMotion
            scale: 1.0
            opacity: 0.0

            ParallelAnimation {
                running: pulseRing.visible
                loops: Animation.Infinite
                NumberAnimation { target: pulseRing; property: "scale"; from: 1.0; to: 1.48; duration: 750; easing.type: Theme.easing }
                NumberAnimation { target: pulseRing; property: "opacity"; from: 0.85; to: 0.0; duration: 750; easing.type: Theme.easing }
            }
        }

        // Soft touch glow halo when pressing or scanning
        Rectangle {
            anchors.centerIn: parent
            width: parent.width * 1.24
            height: parent.height * 1.24
            radius: width / 2
            visible: !fp.isAod
            color: fp.isError ? Theme.alpha(Theme.c.red, 0.22)
                : fp.isSuccess ? Theme.alpha(Theme.c.green, 0.22)
                : fp.isScanning ? Theme.alpha(Theme.c.cyan, 0.28)
                : "transparent"
            opacity: (fp.isScanning || fp.isError || fp.isSuccess) ? 1.0 : 0.0
            Behavior on opacity { NumberAnimation { duration: Theme.fast; easing.type: Theme.easing } }
        }

        // Main circular sensor housing
        Rectangle {
            id: disc
            anchors.fill: parent
            radius: width / 2
            color: fp.isAod ? "transparent"
                : fp.isError ? Theme.alpha(Theme.c.red, 0.20)
                : fp.isSuccess ? Theme.alpha(Theme.c.green, 0.20)
                : fp.isScanning ? Theme.alpha(Theme.c.accent, 0.24)
                : Theme.alpha(Theme.c.surface, 0.76)
            border.width: fp.isAod ? 1.5 : 2
            border.color: fp.isAod ? Theme.alpha(Theme.c.fg, 0.34)
                : fp.isError ? Theme.c.red
                : fp.isSuccess ? Theme.c.green
                : fp.isScanning ? Theme.c.cyan
                : Theme.alpha(Theme.c.fg, 0.42)
            GlassRim { visible: !fp.isAod; radius: disc.radius }
        }

        // High-Brightness Mode (HBM) optical illumination spot directly over the sensor
        Rectangle {
            id: hbmDisc
            anchors.centerIn: parent
            width: parent.width * 0.88
            height: parent.height * 0.88
            radius: width / 2
            visible: fp.hbmSpot && fp.isScanning
            // Optical sensor needs near-white cyan-tinted illumination under the OLED glass
            color: Qt.rgba(0.92, 0.99, 1.0, 0.96)
        }

        // Enrolment progress ring (visible when progress >= 0)
        Shape {
            anchors.fill: parent
            visible: fp.progress >= 0
            preferredRendererType: Shape.CurveRenderer
            ShapePath {
                strokeColor: fp.progress >= 1.0 ? Theme.c.green : Theme.c.cyan
                strokeWidth: 3.5
                fillColor: "transparent"
                capStyle: ShapePath.RoundCap
                PathAngleArc {
                    centerX: fp.width / 2
                    centerY: fp.height / 2
                    radiusX: fp.width / 2 - 2
                    radiusY: fp.height / 2 - 2
                    startAngle: -90
                    sweepAngle: Math.max(0, Math.min(1, fp.progress)) * 360
                }
            }
        }

        // Android Material-style concentric fingerprint ridges (24x24 viewBox)
        Shape {
            id: ridges
            readonly property real glyphSize: Math.round(fp.width * 0.56)
            width: glyphSize
            height: glyphSize
            anchors.centerIn: parent
            preferredRendererType: Shape.CurveRenderer
            transform: Scale { xScale: ridges.glyphSize / 24; yScale: ridges.glyphSize / 24 }
            ShapePath {
                strokeColor: hbmDisc.visible ? Theme.c.bg
                    : fp.isAod ? Theme.alpha(Theme.c.fg, 0.62)
                    : fp.isError ? Theme.c.red
                    : fp.isSuccess ? Theme.c.green
                    : fp.isScanning ? Theme.c.fg
                    : Theme.c.fg
                strokeWidth: 1.65
                fillColor: "transparent"
                capStyle: ShapePath.RoundCap
                joinStyle: ShapePath.RoundJoin
                PathSvg {
                    // Six concentric Android biometric ridge arcs
                    path: "M12 2.8a9.2 9.2 0 0 1 8.4 5.5 M3.6 8.3a9.2 9.2 0 0 1 8.4-5.5 "
                        + "M5.4 13.8v-2.2a6.6 6.6 0 0 1 13.2 0v2.1a14 14 0 0 1-0.6 4.1 "
                        + "M7.8 18.4a10.5 10.5 0 0 0 0.7-4.1v-2.7a3.5 3.5 0 0 1 7 0v2.6c0 2.1-0.4 4.1-1.2 5.9 "
                        + "M12 11.4v3.2c0 2.1-0.5 4.2-1.5 6.1 "
                        + "M4.8 16.9a12 12 0 0 0 0.6-3.1"
                }
            }
        }
    }
}
