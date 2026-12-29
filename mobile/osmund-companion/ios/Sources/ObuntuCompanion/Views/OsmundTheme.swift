import SwiftUI

/// User-selectable appearance matching core/themes/manifest.json.
enum OsmundThemeMode: String, CaseIterable, Identifiable {
    case system
    case dark
    case light

    var id: String { rawValue }

    var label: String {
        switch self {
        case .system: return "System"
        case .dark: return "Admiralty Dark"
        case .light: return "White Cliffs Light"
        }
    }

    var colorScheme: ColorScheme? {
        switch self {
        case .system: return nil
        case .dark: return .dark
        case .light: return .light
        }
    }
}

/// Semantic colour tokens derived 1:1 from core/themes/manifest.json
/// (`osmund-admiralty` dark & `osmund-dover-chalk` light).
struct OsmundPalette {
    let isDark: Bool
    let bg: Color
    let surface: Color
    let surfaceAlt: Color
    let border: Color
    let text: Color
    let muted: Color
    let accent: Color
    let navy: Color
    let info: Color
    let ok: Color
    let warn: Color
    let danger: Color

    /// Pantone 186C British Scarlet (#C8102E)
    static let scarlet = Color(red: 200.0 / 255.0, green: 16.0 / 255.0, blue: 46.0 / 255.0)
    /// Pantone 280C Royal Navy (#012169)
    static let royalNavy = Color(red: 1.0 / 255.0, green: 33.0 / 255.0, blue: 105.0 / 255.0)

    /// Admiralty Dark (`osmund-admiralty`)
    static let admiraltyDark = OsmundPalette(
        isDark: true,
        bg: Color(red: 4.0 / 255.0, green: 11.0 / 255.0, blue: 28.0 / 255.0),
        surface: Color(red: 6.0 / 255.0, green: 19.0 / 255.0, blue: 46.0 / 255.0),
        surfaceAlt: Color(red: 9.0 / 255.0, green: 27.0 / 255.0, blue: 66.0 / 255.0),
        border: Color(red: 30.0 / 255.0, green: 62.0 / 255.0, blue: 130.0 / 255.0),
        text: Color(red: 248.0 / 255.0, green: 250.0 / 255.0, blue: 252.0 / 255.0),
        muted: Color(red: 148.0 / 255.0, green: 163.0 / 255.0, blue: 184.0 / 255.0),
        accent: scarlet,
        navy: royalNavy,
        info: Color(red: 59.0 / 255.0, green: 130.0 / 255.0, blue: 246.0 / 255.0),
        ok: Color(red: 34.0 / 255.0, green: 197.0 / 255.0, blue: 94.0 / 255.0),
        warn: Color(red: 217.0 / 255.0, green: 119.0 / 255.0, blue: 6.0 / 255.0),
        danger: Color(red: 248.0 / 255.0, green: 113.0 / 255.0, blue: 113.0 / 255.0)
    )

    /// White Cliffs of Dover Chalk Light (`osmund-dover-chalk`)
    static let whiteCliffsLight = OsmundPalette(
        isDark: false,
        bg: Color(red: 247.0 / 255.0, green: 245.0 / 255.0, blue: 240.0 / 255.0),
        surface: Color(red: 239.0 / 255.0, green: 236.0 / 255.0, blue: 228.0 / 255.0),
        surfaceAlt: Color.white,
        border: Color(red: 216.0 / 255.0, green: 210.0 / 255.0, blue: 197.0 / 255.0),
        text: Color(red: 13.0 / 255.0, green: 27.0 / 255.0, blue: 42.0 / 255.0),
        muted: Color(red: 75.0 / 255.0, green: 91.0 / 255.0, blue: 107.0 / 255.0),
        accent: scarlet,
        navy: royalNavy,
        info: Color(red: 43.0 / 255.0, green: 95.0 / 255.0, blue: 117.0 / 255.0),
        ok: Color(red: 46.0 / 255.0, green: 94.0 / 255.0, blue: 78.0 / 255.0),
        warn: Color(red: 154.0 / 255.0, green: 107.0 / 255.0, blue: 32.0 / 255.0),
        danger: Color(red: 185.0 / 255.0, green: 28.0 / 255.0, blue: 28.0 / 255.0)
    )

    static func forScheme(_ scheme: ColorScheme) -> OsmundPalette {
        scheme == .dark ? .admiraltyDark : .whiteCliffsLight
    }
}

/// Official OSmund vector crest matching core/brand/svg/osmund-logo.svg (100x86 viewBox):
/// severed ring + Pantone 186C British Scarlet diagonal slash.
struct OsmundCrestView: View {
    @Environment(\.colorScheme) private var colorScheme
    var width: CGFloat = 34

    var body: some View {
        let palette = OsmundPalette.forScheme(colorScheme)
        Canvas { ctx, size in
            let sx = size.width / 100.0
            let sy = size.height / 86.0
            let scale = min(sx, sy)
            let center = CGPoint(x: 46.0 * sx, y: 43.0 * sy)
            let radius = 29.0 * scale
            let strokeStyle = StrokeStyle(lineWidth: 12.0 * scale, lineCap: .butt)

            var topArc = Path()
            topArc.addArc(
                center: center,
                radius: radius,
                startAngle: .degrees(166.3),
                endAngle: .degrees(350.6),
                clockwise: false
            )
            ctx.stroke(topArc, with: .color(palette.text), style: strokeStyle)

            var bottomArc = Path()
            bottomArc.addArc(
                center: center,
                radius: radius,
                startAngle: .degrees(20.9),
                endAngle: .degrees(136.1),
                clockwise: false
            )
            ctx.stroke(bottomArc, with: .color(palette.text), style: strokeStyle)

            var slash = Path()
            slash.move(to: CGPoint(x: 6.0 * sx, y: 64.0 * sy))
            slash.addCurve(
                to: CGPoint(x: 94.0 * sx, y: 44.0 * sy),
                control1: CGPoint(x: 30.0 * sx, y: 48.0 * sy),
                control2: CGPoint(x: 58.0 * sx, y: 42.0 * sy)
            )
            slash.addCurve(
                to: CGPoint(x: 14.0 * sx, y: 70.0 * sy),
                control1: CGPoint(x: 72.0 * sx, y: 54.0 * sy),
                control2: CGPoint(x: 44.0 * sx, y: 61.0 * sy)
            )
            slash.closeSubpath()
            ctx.fill(slash, with: .color(palette.accent))
        }
        .frame(width: width, height: width * 0.86)
        .accessibilityHidden(true)
    }
}

/// Compact OSmund crest + wordmark header.
struct OsmundWordmarkView: View {
    @Environment(\.colorScheme) private var colorScheme
    var crestWidth: CGFloat = 28
    var subtitle: String? = "Companion"

    var body: some View {
        let palette = OsmundPalette.forScheme(colorScheme)
        HStack(spacing: 10) {
            OsmundCrestView(width: crestWidth)
            Text("OSmund")
                .font(.title3.weight(.bold))
                .foregroundStyle(palette.text)
            if let subtitle, !subtitle.isEmpty {
                Text(subtitle)
                    .font(.subheadline.weight(.medium))
                    .foregroundStyle(palette.muted)
            }
        }
    }
}
