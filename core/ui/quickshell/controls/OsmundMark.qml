import QtQuick
import QtQuick.Shapes
import qs.theme

// The OSmund ring and scarlet sweep, as in core/brand/svg/osmund-logo-*.svg. The cut the SVG makes
// with a mask is already in the ring's outline here, so it is crisp at any size on any background.
Item {
    id: mark
    property real size: 32                       // height; the mark is 100 x 86
    property color ink: Theme.c.fg
    property color sweep: Theme.c.accent
    implicitWidth: Math.round(size * 100 / 86)
    implicitHeight: size
    Accessible.role: Accessible.Graphic
    Accessible.name: "OSmund"

    Shape {
        width: 100
        height: 86
        preferredRendererType: Shape.CurveRenderer
        transform: Scale { xScale: mark.size / 86; yScale: mark.size / 86 }
        ShapePath {
            strokeWidth: -1
            fillColor: mark.ink
            PathSvg { path: "M66.46 53.50 L68.77 53.33 L71.00 53.19 L73.19 53.08 L75.34 52.99 L77.47 52.93 L79.57 52.90 A35 35 0 0 1 19.11 65.40 L21.01 64.56 L22.96 63.74 L24.94 62.93 L26.96 62.15 L29.05 61.38 L31.22 60.62 A23 23 0 0 0 66.46 53.50 Z M23.54 47.95 L21.65 48.66 L19.77 49.39 L17.89 50.14 L16.03 50.92 L14.17 51.72 L12.33 52.55 A35 35 0 1 1 80.69 38.38 L78.68 38.41 L76.66 38.45 L74.65 38.51 L72.64 38.59 L70.63 38.69 L68.61 38.81 A23 23 0 1 0 23.54 47.95 Z" }
        }
        ShapePath {
            strokeWidth: -1
            fillColor: mark.sweep
            PathSvg { path: "M6 64 C30 48 58 42 94 44 C72 54 44 61 14 70 Z" }
        }
    }
}
