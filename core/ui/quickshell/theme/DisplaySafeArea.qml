pragma Singleton

import Quickshell
import Quickshell.Io
import QtQuick

// Per-monitor Display Safe Area insets (~/.config/osmund/display-safe-areas.json,
// with ~/.config/obuntu/display-safe-areas.json compat fallback). Zero polling:
// hot-reloads via FileView and clamps safely so usable area is always >= 320x240.
Singleton {
    id: sa

    readonly property int minUsableW: 320
    readonly property int minUsableH: 240
    property var monitors: ({})
    property int revision: 0
    property bool _hasPrimary: false

    function _clampPair(a, b, maxSum) {
        const na = Math.max(0, Math.min(4096, Math.round(Number(a) || 0)));
        const nb = Math.max(0, Math.min(4096, Math.round(Number(b) || 0)));
        const sum = na + nb;
        if (sum <= maxSum || sum === 0) return [na, nb];
        if (maxSum <= 0) return [0, 0];
        const ca = Math.floor((na * maxSum) / sum);
        return [ca, Math.max(0, maxSum - ca)];
    }

    function insetsFor(screenName, screenW, screenH) {
        // Touch revision so QML bindings re-evaluate immediately on hot-reload.
        const _rev = sa.revision;
        const m = sa.monitors || {};
        const key = String(screenName || "");
        const entry = (key && m[key]) ? m[key] : (m["primary"] || null);
        if (!entry || typeof entry !== "object") {
            return { top: 0, bottom: 0, left: 0, right: 0, blackout_mask: true };
        }
        const sw = Number(screenW) > 0 ? Number(screenW) : 1920;
        const sh = Number(screenH) > 0 ? Number(screenH) : 1080;
        const lr = sa._clampPair(entry.left, entry.right, Math.max(0, sw - sa.minUsableW));
        const tb = sa._clampPair(entry.top, entry.bottom, Math.max(0, sh - sa.minUsableH));
        return {
            top: tb[0],
            bottom: tb[1],
            left: lr[0],
            right: lr[1],
            blackout_mask: entry.blackout_mask !== false
        };
    }

    function _applyRaw(raw) {
        try {
            const parsed = JSON.parse(raw);
            if (parsed && typeof parsed === "object" && parsed.monitors && typeof parsed.monitors === "object") {
                sa.monitors = parsed.monitors;
                sa.revision += 1;
            }
        } catch (e) {}
    }

    FileView {
        path: (Quickshell.env("XDG_CONFIG_HOME") || (Quickshell.env("HOME") + "/.config")) + "/obuntu/display-safe-areas.json"
        printErrors: false
        watchChanges: true
        onFileChanged: reload()
        onLoaded: if (!sa._hasPrimary) sa._applyRaw(text())
    }

    FileView {
        path: (Quickshell.env("XDG_CONFIG_HOME") || (Quickshell.env("HOME") + "/.config")) + "/osmund/display-safe-areas.json"
        printErrors: false
        watchChanges: true
        onFileChanged: reload()
        onLoaded: { sa._hasPrimary = true; sa._applyRaw(text()); }
    }
}
