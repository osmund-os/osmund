// OSmund Mobile — Apple-Grade Liquid Glass Optical Rim (`MobileGlassRim.qml`)
// Synchronized with `core/ui/quickshell/controls/GlassRim.qml` (PR #25) for mobile GPUs:
//   1. Non-overlapping sub-ignore_alpha soft elevation shadow (zero dark blur ring)
//   2. Feather-light top optical catchlight + whisper bottom lift
//   3. Single razor-crisp 1.0px neutral optical specular rim (`Shape.CurveRenderer`)
//   4. Zero idle GPU cost; automatically deactivates when `glassActive: false` (Power Saver <= 20% battery).
import QtQuick
import QtQuick.Shapes

Loader {
    id: rim
    property real radius: parent && parent.radius !== undefined ? parent.radius : 22
    property bool dark: true
    property bool glassActive: true
    property bool shadow: true
    property real edgeStrength: 0.80
    property real shadowStrength: 0.30

    anchors.fill: parent
    active: rim.glassActive

    sourceComponent: Item {
        id: opt
        readonly property real r: Math.min(rim.radius, rim.width / 2, rim.height / 2)
        readonly property real e: rim.edgeStrength
        readonly property real s: rim.shadowStrength

        // 1. Sub-ignore_alpha soft concentric elevation shadow (max alpha <= 0.11)
        Repeater {
            model: (rim.shadow && opt.s > 0) ? 4 : 0
            Rectangle {
                required property int index
                readonly property real step: 2.5
                readonly property real grow: (index + 1) * step
                readonly property var alphas: [0.10, 0.065, 0.036, 0.016]
                x: -grow
                y: -grow + Math.round((index + 1) * 0.9)
                width: rim.width + grow * 2
                height: rim.height + grow * 2
                radius: opt.r + grow
                color: "transparent"
                border.width: step
                border.color: Qt.rgba(0, 0, 0, Math.min(0.11, alphas[index] * (opt.s / 0.30)))
            }
        }

        // 2. Feather-light optical glass depth wash (crisp top catchlight + gentle bottom lift)
        Rectangle {
            anchors.fill: parent
            anchors.margins: 1
            radius: Math.max(0, opt.r - 1)
            gradient: Gradient {
                GradientStop { position: 0.00; color: Qt.rgba(1, 1, 1, rim.dark ? 0.07 * opt.e : 0.22 * opt.e) }
                GradientStop { position: Math.min(0.10, 12 / Math.max(1, rim.height)); color: Qt.rgba(1, 1, 1, rim.dark ? 0.02 * opt.e : 0.06 * opt.e) }
                GradientStop { position: 0.25; color: "transparent" }
                GradientStop { position: 0.85; color: "transparent" }
                GradientStop { position: 1.00; color: Qt.rgba(1, 1, 1, rim.dark ? 0.03 * opt.e : 0.10 * opt.e) }
            }
        }

        // 3. Light-mode ultra-faint outer hair edge for bright wallpapers
        Rectangle {
            visible: !rim.dark
            anchors.fill: parent
            anchors.margins: -0.5
            radius: opt.r + 0.5
            color: "transparent"
            border.width: 1
            border.color: Qt.rgba(0, 0, 0, 0.06)
        }

        // 4. Single razor-crisp 1.0px neutral optical specular rim (Apple Liquid Glass catchlight)
        Shape {
            anchors.fill: parent
            preferredRendererType: Shape.CurveRenderer
            ShapePath {
                strokeWidth: -1
                fillRule: ShapePath.OddEvenFill
                fillGradient: LinearGradient {
                    x1: 0; y1: 0
                    x2: Math.min(rim.width, rim.height * 1.4); y2: rim.height
                    GradientStop { position: 0.00; color: Qt.rgba(1.0, 1.0, 1.0, rim.dark ? Math.min(0.32, opt.e * 0.34) : Math.min(0.88, opt.e * 0.92)) }
                    GradientStop { position: 0.25; color: Qt.rgba(1.0, 1.0, 1.0, rim.dark ? Math.min(0.14, opt.e * 0.15) : Math.min(0.50, opt.e * 0.54)) }
                    GradientStop { position: 0.55; color: Qt.rgba(1.0, 1.0, 1.0, rim.dark ? Math.min(0.06, opt.e * 0.07) : Math.min(0.28, opt.e * 0.30)) }
                    GradientStop { position: 1.00; color: Qt.rgba(1.0, 1.0, 1.0, rim.dark ? Math.min(0.16, opt.e * 0.18) : Math.min(0.64, opt.e * 0.68)) }
                }
                PathRectangle { width: rim.width; height: rim.height; radius: opt.r }
                PathRectangle {
                    x: 1.0; y: 1.0
                    width: Math.max(0, rim.width - 2.0); height: Math.max(0, rim.height - 2.0)
                    radius: Math.max(0, opt.r - 1.0)
                }
            }
        }
    }
}
