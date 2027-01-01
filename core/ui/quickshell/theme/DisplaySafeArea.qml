pragma Singleton

import Quickshell
import Quickshell.Io
import QtQuick
import "../panels/GesturePhysics.js" as GesturePhysics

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

    // ---- The phone. The same file, in its "displays" form: what is broken, as rectangles, and whether that counts
    // now. Everything the phone shows lives in the good part: phone-session.qml gives its windows these margins, and
    // the black windows of PhoneDamage.qml keep apps and the rest inside it. A file that can't be read, or that
    // leaves too little to use, means the whole screen.
    readonly property int screenW: Quickshell.screens.length ? Quickshell.screens[0].width : 480
    readonly property int screenH: Quickshell.screens.length ? Quickshell.screens[0].height : 1040
    property var _root: ({})           // the file, so what others keep in it stays
    property var saved: ({ enabled: false, insets: {}, dead_zones: [], line_choice: "clear", touch_works: false })
    property var trying: null          // being tried out, not kept yet
    readonly property var now: sa.trying || sa.saved
    readonly property bool on: sa.now.enabled
    readonly property bool marked: sa.saved.dead_zones.length > 0
    readonly property var part: sa.measure(sa.now)
    readonly property int top: sa.part.insets.top
    readonly property int bottom: sa.part.insets.bottom
    readonly property int left: sa.part.insets.left
    readonly property int right: sa.part.insets.right
    readonly property int partW: sa.part.width
    readonly property int partH: sa.part.height
    // Too low for a layout made for a whole phone
    readonly property bool low: sa.partH < 760

    function measure(area) {
        const whole = { x: 0, y: 0, width: sa.screenW, height: sa.screenH, insets: { top: 0, bottom: 0, left: 0, right: 0 }, kept: [], clamped: false };
        if (!area.enabled) return whole;
        const p = GesturePhysics.computeHealthyViewport(sa.screenW, sa.screenH, area);
        return p.clamped ? Object.assign(whole, { clamped: true }) : p;
    }

    // A thin line across the part, with some room round it, counted from the top of the part. Things that matter
    // are placed beside it
    readonly property int lineRoom: 6
    readonly property var line: sa.part.kept.find(k => k.kind === "line") || null
    readonly property int lineTop: sa.line ? sa.line.y - sa.top - sa.lineRoom : -1
    readonly property int lineEnd: sa.line ? sa.line.y + sa.line.height - sa.top + sa.lineRoom : -1
    // A line in the upper or lower third: pages keep to the bigger side, from here down or up to here
    readonly property int skipTop: sa.line && sa.lineEnd < sa.partH * 0.35 ? sa.lineEnd : 0
    readonly property int skipBottom: sa.line && sa.lineTop > sa.partH * 0.65 ? sa.partH - sa.lineTop : 0
    // Where something `tall` high that wants to be at `y` goes, from `least` to `most`: there, or just past the line,
    // whichever way is nearer and has room
    function beside(y, tall, least, most) {
        if (!sa.line || y >= sa.lineEnd || y + tall <= sa.lineTop) return y;
        const over = sa.lineTop - tall, under = sa.lineEnd;
        const fitsOver = over >= least, fitsUnder = under + tall <= most;
        return fitsOver && (!fitsUnder || y - over < under - y) ? over : fitsUnder ? under : y;
    }
    // The same for a small window that lies over others, and small spots count too
    function clearOf(x, y, wide, tall) {
        const blocks = sa.part.kept.map(k => ({ x: k.x - sa.left - sa.lineRoom, y: k.y - sa.top - sa.lineRoom, x1: k.x - sa.left + k.width + sa.lineRoom, y1: k.y - sa.top + k.height + sa.lineRoom })).sort((a, b) => a.y - b.y);
        for (let i = 0; i < blocks.length; i++) if (x < blocks[i].x1 && x + wide > blocks[i].x && y < blocks[i].y1 && y + tall > blocks[i].y && blocks[i].y1 + tall <= sa.partH) y = blocks[i].y1;
        return y;
    }

    // One press, from the pull-down or a side button. With nothing marked yet: the bottom half is the bad one
    function flip() {
        sa.trying = null;
        const n = Object.assign({}, sa.saved, { enabled: !sa.saved.enabled });
        if (n.enabled && n.dead_zones.length === 0 && !sa._some(n.insets)) n.dead_zones = [{ x: 0, y: Math.round(sa.screenH / 2), width: sa.screenW, height: sa.screenH - Math.round(sa.screenH / 2) }];
        sa.keep(n);
    }
    function _some(insets) { return insets.top > 0 || insets.bottom > 0 || insets.left > 0 || insets.right > 0; }
    function keep(area) {
        sa.saved = area;
        const root = Object.assign({ schema_version: "1.0.0" }, sa._root), first = root.displays && root.displays[0] ? root.displays[0] : { output: "DSI-1", mask_oled_black: true, auto_collapse_dead_zones: true };
        root.displays = [Object.assign({}, first, area)].concat(root.displays ? root.displays.slice(1) : []);
        sa._root = root;
        primary.setText(JSON.stringify(root) + "\n");
        nudge.reload();
    }
    function _number(v) { return typeof v === "number" && v >= 0 && v < 100000 ? Math.round(v) : 0; }
    function _applyPhone(parsed) {
        const e = Array.isArray(parsed.displays) && parsed.displays.length > 0 && parsed.displays[0] && typeof parsed.displays[0] === "object" ? parsed.displays[0] : null;
        sa._root = parsed;
        if (!e) return;
        const i = e.insets && typeof e.insets === "object" ? e.insets : {};
        sa.saved = {
            enabled: e.enabled !== false,
            insets: { top: sa._number(i.top), bottom: sa._number(i.bottom), left: sa._number(i.left), right: sa._number(i.right) },
            dead_zones: (Array.isArray(e.dead_zones) ? e.dead_zones : []).filter(z => z && typeof z === "object").slice(0, 400)
                .map(z => ({ x: sa._number(z.x), y: sa._number(z.y), width: sa._number(z.width !== undefined ? z.width : z.w), height: sa._number(z.height !== undefined ? z.height : z.h) })).filter(z => z.width > 0 && z.height > 0),
            line_choice: e.line_choice === "beside" ? "beside" : "clear",
            touch_works: e.touch_works === true
        };
    }

    function _applyRaw(raw) {
        try {
            const parsed = JSON.parse(raw);
            if (Theme.phone && parsed && typeof parsed === "object" && !Array.isArray(parsed)) sa._applyPhone(parsed);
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

    // The shell writes files when it next looks at one. This makes it look now
    FileView { id: nudge; path: Theme.phone ? "/dev/null" : ""; printErrors: false }
    FileView {
        id: primary
        path: (Quickshell.env("XDG_CONFIG_HOME") || (Quickshell.env("HOME") + "/.config")) + "/osmund/display-safe-areas.json"
        printErrors: false
        watchChanges: true
        onFileChanged: reload()
        onLoaded: { sa._hasPrimary = true; sa._applyRaw(text()); }
    }
}
