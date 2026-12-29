import QtQuick
import QtQuick.Shapes
import qs.theme

// Apple-grade Liquid Glass optical layer drawn over Hyprland's Kawase backdrop blur:
//   1. Whisper-soft non-overlapping elevation shadow (when `shadow: true`; max alpha <= 0.11 so
//      scrim + shadow stays strictly below Hyprland's ignore_alpha = 0.32 — zero black blur ring!)
//   2. Ultra-clean top optical catchlight (feather-light glass sheen, zero milky top fog)
//   3. Subtle pointer-tracking specular glint (passive HoverHandler, zero idle GPU cost)
//   4. Single razor-crisp 1px neutral optical specular rim (no double borders, no neon gradients)
// Put first inside a surface's Rectangle. Inactive on solid themes (zero cost).
Loader {
    id: rim
    property real radius: parent && parent.radius !== undefined ? parent.radius : 0
    property bool shadow: false
    anchors.fill: parent
    active: Theme.isGlass
    sourceComponent: Item {
        id: opt
        readonly property real r: Math.min(rim.radius, rim.width / 2, rim.height / 2)
        readonly property real e: Theme.isGlass ? Theme.glass.edge : 0
        readonly property real s: Theme.isGlass ? Theme.glass.shadow : 0

        // Passive hover tracker: gentle optical specular highlight while hovered, zero idle cost
        HoverHandler { id: hh }

        // 1. Delicate non-overlapping elevation drop shadow (strictly sub-ignore_alpha so Hyprland
        //    never snaps or blurs the shadow into a dark halo around floating panels)
        Repeater {
            model: (rim.shadow && opt.s > 0) ? 5 : 0
            Rectangle {
                required property int index
                // Non-overlapping 2.5px concentric bands growing outward 2..14px with soft downward drop
                readonly property real step: 2.5
                readonly property real grow: (index + 1) * step
                readonly property var alphas: [0.11, 0.072, 0.044, 0.024, 0.011]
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

        // 2. Feather-light optical glass depth wash (crisp top catchlight + whisper bottom lift)
        Rectangle {
            anchors.fill: parent
            anchors.margins: 1
            radius: Math.max(0, opt.r - 1)
            gradient: Gradient {
                GradientStop { position: 0.00; color: Theme.glassLight(Theme.dark ? 0.07 : 0.22) }
                GradientStop { position: Math.min(0.08, 12 / Math.max(1, rim.height)); color: Theme.glassLight(Theme.dark ? 0.02 : 0.06) }
                GradientStop { position: Math.min(0.22, 32 / Math.max(1, rim.height)); color: "transparent" }
                GradientStop { position: Math.max(0.86, 1 - 24 / Math.max(1, rim.height)); color: "transparent" }
                GradientStop { position: 1.00; color: Theme.glassLight(Theme.dark ? 0.03 : 0.10) }
            }
        }

        // 3. Pointer-reactive optical glass glint (invisible when not hovered -> zero idle cost)
        Item {
            anchors.fill: parent
            anchors.margins: 1
            clip: true
            visible: !Theme.reduceMotion
            opacity: hh.hovered ? 1.0 : 0.0
            Behavior on opacity { NumberAnimation { duration: Theme.normal; easing.type: Theme.easing } }

            Rectangle {
                readonly property real d: Math.min(220, Math.max(110, Math.min(rim.width, rim.height) * 0.75))
                width: d; height: d
                radius: d / 2
                x: hh.point.position.x - d / 2
                y: hh.point.position.y - d / 2
                Behavior on x { NumberAnimation { duration: Theme.fast; easing.type: Theme.easing } }
                Behavior on y { NumberAnimation { duration: Theme.fast; easing.type: Theme.easing } }
                gradient: Gradient {
                    orientation: Gradient.Horizontal
                    GradientStop { position: 0.0; color: "transparent" }
                    GradientStop { position: 0.5; color: Theme.glassLight(Theme.dark ? 0.055 : 0.12) }
                    GradientStop { position: 1.0; color: "transparent" }
                }
            }
        }

        // 4. Light-mode ultra-faint outer hair edge so white glass stays crisp on bright wallpapers
        Rectangle {
            visible: !Theme.dark
            anchors.fill: parent
            anchors.margins: -0.5
            radius: opt.r + 0.5
            color: "transparent"
            border.width: 1
            border.color: Qt.rgba(0, 0, 0, 0.06)
        }

        // 5. Single razor-crisp 1.0px neutral optical specular rim (Apple Liquid Glass catchlight)
        Shape {
            anchors.fill: parent
            preferredRendererType: Shape.CurveRenderer
            ShapePath {
                strokeWidth: -1
                fillRule: ShapePath.OddEvenFill
                fillGradient: LinearGradient {
                    x1: 0; y1: 0
                    x2: Math.min(rim.width, rim.height * 1.4); y2: rim.height
                    GradientStop { position: 0.00; color: Qt.rgba(1.0, 1.0, 1.0, Theme.dark ? Math.min(0.32, opt.e * 0.34) : Math.min(0.88, opt.e * 0.92)) }
                    GradientStop { position: 0.25; color: Qt.rgba(1.0, 1.0, 1.0, Theme.dark ? Math.min(0.14, opt.e * 0.15) : Math.min(0.50, opt.e * 0.54)) }
                    GradientStop { position: 0.55; color: Qt.rgba(1.0, 1.0, 1.0, Theme.dark ? Math.min(0.06, opt.e * 0.07) : Math.min(0.28, opt.e * 0.30)) }
                    GradientStop { position: 1.00; color: Qt.rgba(1.0, 1.0, 1.0, Theme.dark ? Math.min(0.16, opt.e * 0.18) : Math.min(0.64, opt.e * 0.68)) }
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
