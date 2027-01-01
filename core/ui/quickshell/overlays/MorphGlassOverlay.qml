import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import QtQuick
import qs.controls
import qs.theme

// Shared cross-OS MorphGlass liquid-fusion overlay.
// Renders:
//   1. Live magnetic metaball liquid-glass bridge while dragging a window near another window/cluster
//   2. Unified MorphGlass cluster outer frosted shell + inner hairline dividers for fused bento clusters
// Driven by compositor/WM IPC (`qs -p shell.qml ipc call morphglass setState '<json>'`), or on Linux by
// $XDG_RUNTIME_DIR/osmund-morphglass.json: starting a process per frame cannot keep up with a drag.
// Zero CPU and completely hidden when idle; click-through mask so windows underneath stay interactive.
PanelWindow {
    id: mg
    objectName: "osmund.morphglass"

    property var bridge: null
    property var clusters: []
    property int shellPaddingPx: 8
    property int cornerRadiusPx: 18
    property bool active: false

    readonly property bool hasActiveVisuals: mg.active && (mg.bridge !== null || (mg.clusters && mg.clusters.length > 0))
    readonly property var safeInsets: DisplaySafeArea.insetsFor(
        mg.screen ? mg.screen.name : "",
        mg.screen ? mg.screen.width : 1920,
        mg.screen ? mg.screen.height : 1080
    )

    function applyStateJson(raw) {
        try {
            const parsed = JSON.parse(raw);
            if (!parsed || typeof parsed !== "object") return false;
            mg.active = parsed.enabled !== false;
            mg.shellPaddingPx = Math.max(2, Math.min(24, Number(parsed.shell_padding_px) || 8));
            mg.cornerRadiusPx = Math.max(8, Math.min(32, Number(parsed.corner_radius_px) || 18));
            const bridge = (parsed.bridge && typeof parsed.bridge === "object") ? parsed.bridge : null;
            const clusters = Array.isArray(parsed.clusters) ? parsed.clusters : [];
            // Coordinates cover the whole desktop; this surface covers one screen of it.
            const at = (bridge && bridge.rect) || (clusters.length > 0 && clusters[0].bounds) || null;
            const sc = at ? mg.screenAt(at.x + at.w / 2, at.y + at.h / 2) : null;
            if (sc && mg.screen !== sc) mg.screen = sc;
            const ox = sc ? sc.x : 0;
            const oy = sc ? sc.y : 0;
            const local = r => ({ x: r.x - ox, y: r.y - oy, w: r.w, h: r.h });
            mg.bridge = bridge && bridge.rect ? Object.assign({}, bridge, { rect: local(bridge.rect) }) : null;
            mg.clusters = clusters.filter(c => c && c.bounds).map(c => Object.assign({}, c, {
                bounds: local(c.bounds),
                dividers: (c.dividers || []).filter(d => d && d.rect).map(d => Object.assign({}, d, { rect: local(d.rect) }))
            }));
            bridgeCanvas.requestPaint();
            return true;
        } catch (e) {
            return false;
        }
    }

    function screenAt(x, y) {
        for (const s of Quickshell.screens)
            if (x >= s.x && x < s.x + s.width && y >= s.y && y < s.y + s.height) return s;
        return null;
    }

    function clearState() {
        mg.bridge = null;
        mg.clusters = [];
        mg.active = false;
        bridgeCanvas.requestPaint();
    }

    function statusJson() {
        return JSON.stringify({
            active: mg.active,
            has_bridge: mg.bridge !== null,
            cluster_count: mg.clusters ? mg.clusters.length : 0,
            shell_padding_px: mg.shellPaddingPx,
            corner_radius_px: mg.cornerRadiusPx
        });
    }

    FileView {
        id: stateFile
        path: (Quickshell.env("XDG_RUNTIME_DIR") || "/run/user/none") + "/osmund-morphglass.json"
        printErrors: false   // optional file: a missing one is normal, not log spam
        watchChanges: true
        onFileChanged: reload()
        onLoaded: mg.applyStateJson(stateFile.text())
    }

    visible: mg.hasActiveVisuals
    anchors { top: true; bottom: true; left: true; right: true }
    color: "transparent"
    mask: Region {}
    WlrLayershell.layer: WlrLayer.Overlay
    WlrLayershell.namespace: "osmund-morphglass"
    WlrLayershell.exclusionMode: ExclusionMode.Ignore
    WlrLayershell.keyboardFocus: WlrKeyboardFocus.None

    Item {
        id: stage
        anchors.fill: parent
        Accessible.role: Accessible.Pane
        Accessible.name: "MorphGlass liquid window fusion overlay"

        // Unified MorphGlass cluster outer shells + inner hairline dividers
        Repeater {
            model: mg.clusters
            delegate: Item {
                id: clusterItem
                required property var modelData
                readonly property var b: modelData.bounds || ({ x: 0, y: 0, w: 0, h: 0 })
                readonly property int pad: mg.shellPaddingPx
                visible: !modelData.minimized && b.w > 0 && b.h > 0
                x: Math.max(mg.safeInsets.left, b.x - pad)
                y: Math.max(mg.safeInsets.top, b.y - pad)
                width: b.w + pad * 2
                height: b.h + pad * 2
                objectName: "morphglass.cluster." + modelData.id
                Accessible.role: Accessible.Grouping
                Accessible.name: "MorphGlass cluster " + modelData.id

                // Outer frosted Liquid Glass rim wrapping the entire fused cluster
                // Interior MUST stay transparent so the real windows inside remain 100% visible!
                Rectangle {
                    anchors.fill: parent
                    radius: mg.cornerRadiusPx
                    color: "transparent"
                    border.width: Math.max(3, mg.shellPaddingPx)
                    border.color: Theme.alpha(Theme.c.surface, 0.62)
                    GlassRim {}

                    // Crisp outer specular hairline
                    Rectangle {
                        anchors.fill: parent
                        radius: parent.radius
                        color: "transparent"
                        border.width: 1
                        border.color: Theme.alpha(Theme.c.fg, 0.32)
                    }
                }

                // Thin inner hairline dividers between fused windows
                Repeater {
                    model: modelData.dividers || []
                    delegate: Rectangle {
                        required property var modelData
                        readonly property var dr: modelData.rect || ({ x: 0, y: 0, w: 2, h: 2 })
                        x: (dr.x - clusterItem.x)
                        y: (dr.y - clusterItem.y)
                        width: Math.max(2, dr.w)
                        height: Math.max(2, dr.h)
                        radius: 1
                        color: Theme.alpha(Theme.c.border, 0.85)
                    }
                }
            }
        }

        // Live magnetic metaball liquid-surface-tension bridge rendered while dragging
        Canvas {
            id: bridgeCanvas
            anchors.fill: parent
            visible: mg.bridge !== null
            onPaint: {
                const ctx = getContext("2d");
                ctx.clearRect(0, 0, width, height);
                const br = mg.bridge;
                if (!br || !br.rect) return;
                const r = br.rect;
                const strength = Math.max(0.05, Math.min(1.0, Number(br.strength) || 0.5));
                const edge = String(br.edge || "right");
                const horiz = (edge === "left" || edge === "right");
                const pinch = Math.max(0.18, 0.44 * (1.0 - strength * 0.65));

                ctx.save();
                ctx.beginPath();
                if (horiz) {
                    const x0 = r.x;
                    const x1 = r.x + Math.max(4, r.w);
                    const xm = (x0 + x1) * 0.5;
                    const y0 = r.y;
                    const y1 = r.y + Math.max(24, r.h);
                    const inset = (y1 - y0) * pinch;
                    ctx.moveTo(x0, y0);
                    ctx.bezierCurveTo(xm, y0 + inset, xm, y0 + inset, x1, y0);
                    ctx.lineTo(x1, y1);
                    ctx.bezierCurveTo(xm, y1 - inset, xm, y1 - inset, x0, y1);
                    ctx.closePath();
                } else {
                    const x0 = r.x;
                    const x1 = r.x + Math.max(24, r.w);
                    const y0 = r.y;
                    const y1 = r.y + Math.max(4, r.h);
                    const ym = (y0 + y1) * 0.5;
                    const inset = (x1 - x0) * pinch;
                    ctx.moveTo(x0, y0);
                    ctx.bezierCurveTo(x0 + inset, ym, x0 + inset, ym, x0, y1);
                    ctx.lineTo(x1, y1);
                    ctx.bezierCurveTo(x1 - inset, ym, x1 - inset, ym, x1, y0);
                    ctx.closePath();
                }
                ctx.fillStyle = Theme.alpha(Theme.c.surface, 0.52 + 0.24 * strength);
                ctx.fill();
                ctx.lineWidth = 1.5;
                ctx.strokeStyle = Theme.alpha(Theme.c.fg, 0.38 + 0.32 * strength);
                ctx.stroke();
                ctx.restore();
            }
        }
    }
}
