pragma Singleton

import Quickshell
import Quickshell.Io
import QtQuick
import "../panels/GesturePhysics.js" as GesturePhysics

// The good part of every screen, from ~/.config/osmund/display-safe-areas.json (core/docs/SCREEN-DAMAGE.md; the
// obuntu path is read when there is no osmund one). The usable part is always at least 320x240.
//
// Margins are counted once. Who adds them depends on the window and on the compositor:
//   insetsFor      a window over the whole screen (ExclusionMode.Ignore) keeps its content clear of them itself
//   barInsetsFor   a bar or dock. Hyprland and osmund-wm already put those inside the good part, so it is nothing there
//   enforced       osmund-wm or the system made the good part the whole screen: nobody adds anything
Singleton {
    id: sa

    readonly property int minUsableW: 320
    readonly property int minUsableH: 240
    property var monitors: ({})
    property var displays: ({})        // what was marked, by screen. Newer than `monitors`, which only has the margins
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
        const key = String(screenName || "");
        if (sa.enforced(key)) return { top: 0, bottom: 0, left: 0, right: 0, blackout_mask: false };
        const marked = sa.displays[key] || sa.displays["primary"] || null;
        if (marked && !Theme.phone) {
            const p = sa.partOf(marked, Number(screenW) > 0 ? Number(screenW) : 1920, Number(screenH) > 0 ? Number(screenH) : 1080);
            return { top: p.insets.top, bottom: p.insets.bottom, left: p.insets.left, right: p.insets.right, blackout_mask: marked.mask_oled_black };
        }
        const m = sa.monitors || {};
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

    readonly property string session: Quickshell.env("HYPRLAND_INSTANCE_SIGNATURE") || ""
    readonly property bool compositorPlacesBars: sa.session !== ""
    function enforced(screenName) {
        const _rev = sa.revision, key = String(screenName || ""), marked = sa.displays[key];
        return (!!marked && marked.applied_by === "system") || (!!cut.item && cut.item.names.indexOf(key) >= 0) || (Theme.phone && sa.cutOff !== null);
    }
    function barInsetsFor(screenName, screenW, screenH) {
        const i = sa.insetsFor(screenName, screenW, screenH);
        return sa.compositorPlacesBars ? { top: 0, bottom: 0, left: 0, right: 0, blackout_mask: i.blackout_mask } : i;
    }

    // Notch-split top bar geometry inside the usable safe area of `screenName`.
    // Matches `osmund_core::MonitorSafeArea::notch_split_bar`: honours damaged-screen insets
    // first, then splits the top bar into left and right flanking regions when a notch is present.
    function notchSplitFor(screenName, screenW, screenH, barH) {
        const _rev = sa.revision;
        const key = String(screenName || "");
        const sw = Number(screenW) > 0 ? Number(screenW) : 1920;
        const sh = Number(screenH) > 0 ? Number(screenH) : 1080;
        const bh = Math.max(0, Math.round(Number(barH) || 24));
        const ins = sa.insetsFor(key, sw, sh);
        const ux = ins.left;
        const uy = ins.top;
        const uw = Math.max(0, sw - ins.left - ins.right);
        const uh = Math.max(0, sh - ins.top - ins.bottom);
        const uRight = ux + uw;

        const m = sa.monitors || {};
        const entry = (key && m[key]) ? m[key] : (m["primary"] || null);
        const n = entry && entry.notch && typeof entry.notch === "object" ? entry.notch : null;
        const nw = n ? Math.max(0, Math.round(Number(n.width) || 0)) : 0;
        const nh = n ? Math.max(0, Math.round(Number(n.height) || 0)) : 0;
        if (!n || nw <= 0 || nh <= 0) {
            const h0 = Math.min(bh, uh);
            return {
                has_notch: false,
                bar_height: h0,
                left: { x: ux, y: uy, width: uw, height: h0 },
                right: { x: uRight, y: uy, width: 0, height: h0 },
                notch: { x: 0, y: 0, width: 0, height: 0 }
            };
        }
        const rawX = n.x !== undefined ? Math.round(Number(n.x) || 0) : Math.floor((sw - nw) / 2);
        const nLeft = Math.max(ux, rawX);
        const nRight = Math.min(uRight, rawX + nw);
        const outH = Math.min(Math.max(bh, nh), uh);
        if (nRight <= nLeft) {
            const h0 = Math.min(bh, uh);
            return {
                has_notch: false,
                bar_height: h0,
                left: { x: ux, y: uy, width: uw, height: h0 },
                right: { x: uRight, y: uy, width: 0, height: h0 },
                notch: { x: 0, y: 0, width: 0, height: 0 }
            };
        }
        return {
            has_notch: true,
            bar_height: outH,
            left: { x: ux, y: uy, width: nLeft - ux, height: outH },
            right: { x: nRight, y: uy, width: uRight - nRight, height: outH },
            notch: { x: nLeft, y: uy, width: nRight - nLeft, height: outH }
        };
    }
    LazyLoader { id: cut; active: sa.onOsmundWm && !Theme.phone; source: "CutScreens.qml" }

    // What is black inside a monitor, and the margins that are. Nothing where the compositor does it, or where only an
    // older program's margins are known
    function blackOn(screenName, w, h) {
        const _rev = sa.revision, key = String(screenName || ""), marked = sa.displays[key];
        if (!marked || !marked.mask_oled_black || w <= 0 || h <= 0 || sa.enforced(key)) return { pieces: [], insets: { top: 0, bottom: 0, left: 0, right: 0 } };
        const p = sa.partOf(marked, w, h);
        return { pieces: sa.grouped(p.kept), insets: p.insets };
    }
    // For the marking page on a monitor: what would be left with these marks
    function weigh(area, w, h, reach) { return sa._work(Object.assign({ output: "" }, area, { reach: reach }), w, h); }
    // What is marked there now, an older program's margins as strips
    function marksOn(screenName, w, h) {
        const key = String(screenName || ""), marked = sa.displays[key], i = marked ? marked.insets : sa.insetsFor(key, w, h), out = marked ? marked.dead_zones.slice() : [];
        if (i.top > 0) out.push({ x: 0, y: 0, width: w, height: i.top });
        if (i.bottom > 0) out.push({ x: 0, y: h - i.bottom, width: w, height: i.bottom });
        if (i.left > 0) out.push({ x: 0, y: 0, width: i.left, height: h });
        if (i.right > 0) out.push({ x: w - i.right, y: 0, width: i.right, height: h });
        return { zones: out, choice: marked ? marked.choice : "clear", on: !marked || marked.enabled };
    }
    signal pageAsked(string screenName)      // somebody wants to mark that screen

    // The good part of a screen of w by h. Too little left, or turned since it was marked: the whole screen, `clamped`
    property var _parts: ({})          // worked out once for each screen: every window on it asks
    function partOf(marked, w, h) {
        const key = sa.revision + " " + marked.output + " " + w + " " + h;
        if (!sa._parts[key]) {
            if (Object.keys(sa._parts).length > 16) sa._parts = {};
            sa._parts[key] = sa._work(marked, w, h);
        }
        return sa._parts[key];
    }
    function _work(marked, w, h) {
        const whole = { x: 0, y: 0, width: w, height: h, insets: { top: 0, bottom: 0, left: 0, right: 0 }, kept: [], clamped: false };
        if (!marked.enabled) return whole;
        const area = GesturePhysics.fittedTo(w, h, marked);
        const p = area ? GesturePhysics.computeHealthyViewport(w, h, area, h > w ? undefined : { width: sa.minUsableW, height: sa.minUsableH }) : null;
        return !p || p.clamped ? Object.assign(whole, { clamped: true }) : p;
    }

    // ---- The phone. The same file, in its "displays" form: what is broken, as rectangles, and whether that counts
    // now. Everything the phone shows lives in the good part: phone-session.qml gives its windows these margins, and
    // the black windows of PhoneDamage.qml keep apps and the rest inside it. A file that can't be read, or that
    // leaves too little to use, means the whole screen.
    readonly property int screenW: Quickshell.screens.length ? Quickshell.screens[0].width : 480
    readonly property int screenH: Quickshell.screens.length ? Quickshell.screens[0].height : 1040
    // osmund-wm made the screen only the good part of the panel: { goodPart, panel }. Marks are always on the panel
    property var cutOff: null
    readonly property int panelW: sa.cutOff ? sa.cutOff.panel.width : sa.screenW
    readonly property int panelH: sa.cutOff ? sa.cutOff.panel.height : sa.screenH
    readonly property bool onOsmundWm: sa.session.indexOf("osmund_wm_") === 0
    function _cutIs(line) {
        try {
            const all = JSON.parse(line), c = all[sa.screenName], r = c && c.goodPart, p = c && c.panel;
            sa.cutOff = r && p && r.width > 0 && r.height > 0 && p.width > 0 && p.height > 0 ? c : null;
        } catch (e) {}
    }
    Process {
        id: watchCut
        running: Theme.phone && sa.onOsmundWm
        command: ["osmund-mobile", "safe-area", "cut", "--watch"]
        stdout: SplitParser { onRead: line => sa._cutIs(line) }
        onExited: again.restart()
    }
    Timer { id: again; interval: 2000; onTriggered: if (Theme.phone && sa.onOsmundWm) watchCut.running = true }
    property var _root: ({})           // the file, so what others keep in it stays
    property var saved: ({ enabled: false, insets: {}, dead_zones: [], choice: "clear", touch_works: false })
    property var trying: null          // being tried out, not kept yet
    readonly property var now: sa.trying || sa.saved
    readonly property bool on: sa.now.enabled
    readonly property bool marked: sa.saved.dead_zones.length > 0
    // What is up now has to be reachable whole, so what is broken is kept off it altogether, if enough is left. Set by
    // phone-session.qml: "patch" for pages with a button everywhere, "spot" where a button must never fail
    property string reach: ""
    // How much of the screen that is about, from the bottom up; 0 is all of it. What is broken above it is no reason
    // to give anything up
    property int reachTall: 0
    readonly property var part: sa.measure(sa.now, sa.reach, sa.reachTall)
    readonly property int top: sa.part.insets.top
    readonly property int bottom: sa.part.insets.bottom
    readonly property int left: sa.part.insets.left
    readonly property int right: sa.part.insets.right
    readonly property int partW: sa.part.width
    readonly property int partH: sa.part.height
    // Too low for a layout made for a whole phone
    readonly property bool low: sa.partH < 760

    // What is broken inside a clear area is black (`patches`), and everything else of the screen stays in use. With
    // `reach`, or when a patch lies where pages have their header or their buttons, it is a part without it
    // Where osmund-wm gives another part than these marks do, it was told to: switched off blind, or a page needs all of
    // the panel. Then nothing is added. Only what is being tried is not known to it yet
    function measure(area, reach, tall) {
        if (!sa.cutOff) return sa.onPanel(area, reach, tall);
        const g = sa.cutOff.goodPart;
        if (!sa.trying) {
            const fitted = area.enabled ? GesturePhysics.fittedTo(sa.panelW, sa.panelH, area) : null;
            const p = fitted ? GesturePhysics.computeHealthyViewport(sa.panelW, sa.panelH, fitted) : { x: 0, y: 0, width: sa.panelW, height: sa.panelH };
            // It rounds to whole pixels of the panel
            const near = (a, b) => Math.abs(a - b) <= 2;
            if (!near(p.x, g.x) || !near(p.y, g.y) || !near(p.width, g.width) || !near(p.height, g.height))
                return { x: 0, y: 0, width: g.width, height: g.height, insets: { top: 0, bottom: 0, left: 0, right: 0 }, kept: [], clamped: false };
        }
        return GesturePhysics.withinCut(sa.onPanel(area, reach, tall), g);
    }
    function onPanel(area, reach, tall) {
        const whole = { x: 0, y: 0, width: sa.panelW, height: sa.panelH, insets: { top: 0, bottom: 0, left: 0, right: 0 }, kept: [], clamped: false };
        if (!area.enabled) return whole;
        const fitted = GesturePhysics.fittedTo(sa.panelW, sa.panelH, area);
        let p = fitted ? GesturePhysics.computeHealthyViewport(sa.panelW, sa.panelH, fitted) : { clamped: true };
        const onBars = k => k.round.y < p.y + Theme.phoneBarH + 64 || k.round.y + k.round.height > p.y + p.height - Theme.phoneNavH - 72;
        // In a low part pages are laid out another way, with buttons at the top too
        const from = tall > 0 && p.height >= 760 ? p.y + p.height - tall : 0, near = k => k.round.y + k.round.height > from;
        const asks = reach && p.kept.some(k => near(k) && (k.kind === "patch" || (reach === "spot" && k.kind === "spot"))) ? reach : "";
        const want = asks || (!p.clamped && p.kept.some(k => k.kind === "patch" && onBars(k)) ? "patch" : "");
        if (!p.clamped && want !== "" && p.kept.some(k => k.kind === "patch" || k.kind === "spot")) {
            const q = GesturePhysics.computeHealthyViewport(sa.panelW, sa.panelH, Object.assign({}, fitted, { reach: want }));
            const less = q.clamped && want === "spot" ? GesturePhysics.computeHealthyViewport(sa.panelW, sa.panelH, Object.assign({}, fitted, { reach: "patch" })) : q;
            if (!less.clamped) p = less;
            // No part without it: a button may lie under it, and has to work all the same
            else if (asks !== "") p = Object.assign({}, p, { through: true });
        }
        return p.clamped ? Object.assign(whole, { clamped: true }) : p;
    }

    // A thin line across the part, with some room round it, counted from the top of the part. Things that matter
    // are placed beside it
    readonly property int lineRoom: 6
    readonly property var line: { const k = sa.part.kept.find(k => k.kind === "line"); return k ? k.round : null; }
    readonly property int lineTop: sa.line ? sa.line.y - sa.top - sa.lineRoom : -1
    readonly property int lineEnd: sa.line ? sa.line.y + sa.line.height - sa.top + sa.lineRoom : -1
    // A line in the upper or lower third: pages keep to the bigger side, from here down or up to here
    readonly property int skipTop: sa.line && sa.lineEnd < sa.partH * 0.35 ? sa.lineEnd : 0
    readonly property int skipBottom: sa.line && sa.lineTop > sa.partH * 0.65 ? sa.partH - sa.lineTop : 0
    // What is black inside the part, by piece: { kind, round, rects }, on the screen
    readonly property var pieces: sa.grouped(sa.part.kept)
    function grouped(kept) {
        const out = [];
        for (let i = 0; i < kept.length; i++) {
            const k = kept[i];
            if (!out[k.piece]) out[k.piece] = { kind: k.kind, round: k.round, rects: [] };
            out[k.piece].rects.push({ x: k.x, y: k.y, width: k.width, height: k.height });
        }
        return out;
    }
    // Lines and patches as bands across the part, with some room round them: { from, to }
    readonly property var bands: sa.pieces.filter(p => p.kind === "line" || p.kind === "patch").map(p => ({ from: p.round.y - sa.top - sa.lineRoom, to: p.round.y + p.round.height - sa.top + sa.lineRoom }))
    // Where something `tall` high that wants to be at `y` goes, from `least` to `most`: there, or just past a line or
    // patch, whichever way is nearer and has room
    function beside(y, tall, least, most) {
        const free = v => v === y || (v >= least && v + tall <= most), hit = v => sa.bands.some(b => v < b.to && v + tall > b.from);
        if (!hit(y)) return y;
        let best = y, far = Infinity;
        for (let i = 0; i < sa.bands.length; i++) {
            const ways = [sa.bands[i].to, sa.bands[i].from - tall];
            for (let w = 0; w < 2; w++) if (free(ways[w]) && !hit(ways[w]) && Math.abs(ways[w] - y) < far) { best = ways[w]; far = Math.abs(ways[w] - y); }
        }
        return best;
    }
    // The same for a small window that lies over others, and small spots count too
    function clearOf(x, y, wide, tall) {
        const blocks = sa.part.kept.map(k => ({ x: k.x - sa.left - sa.lineRoom, y: k.y - sa.top - sa.lineRoom, x1: k.x - sa.left + k.width + sa.lineRoom, y1: k.y - sa.top + k.height + sa.lineRoom })).sort((a, b) => a.y - b.y);
        for (let i = 0; i < blocks.length; i++) if (x < blocks[i].x1 && x + wide > blocks[i].x && y < blocks[i].y1 && y + tall > blocks[i].y && blocks[i].y1 + tall <= sa.partH) y = blocks[i].y1;
        return y;
    }

    // One press. With nothing marked yet, which only the side buttons ask for: the bottom half is the bad one
    function flip() {
        sa.trying = null;
        const n = Object.assign({}, sa.saved, { enabled: !sa.saved.enabled });
        if (n.enabled && n.dead_zones.length === 0 && !sa._some(n.insets)) n.dead_zones = [{ x: 0, y: Math.round(sa.panelH / 2), width: sa.panelW, height: sa.panelH - Math.round(sa.panelH / 2) }];
        sa.keep(n);
    }
    function _some(insets) { return insets.top > 0 || insets.bottom > 0 || insets.left > 0 || insets.right > 0; }
    function keep(area) {
        area = Object.assign({}, area, { applied_by: undefined, line_choice: undefined, output: sa.screenName || "DSI-1", marked_on: area.marked_on || { width: sa.panelW, height: sa.panelH } });
        sa.saved = area;
        const root = Object.assign({}, sa._root, { version: 2 }), all = Array.isArray(root.displays) ? root.displays.slice() : [], at = sa._mine(all);
        const kept = Object.assign({ mask_oled_black: true }, at >= 0 ? all[at] : {}, area);
        if (at >= 0) all[at] = kept; else all.push(kept);
        root.displays = all;
        // The margins that follow from it, for programs that know nothing else
        const i = sa.onPanel(area).insets, margins = Object.assign({}, root.monitors && typeof root.monitors === "object" ? root.monitors : {});
        if (sa._some(i)) margins[area.output] = { top: i.top, bottom: i.bottom, left: i.left, right: i.right, blackout_mask: kept.mask_oled_black };
        else delete margins[area.output];
        root.monitors = margins;
        sa._root = root;
        primary.setText(JSON.stringify(root) + "\n");
        nudge.reload();
    }
    function _number(v) { return typeof v === "number" && v >= 0 && v < 100000 ? Math.round(v) : 0; }
    function _entry(e) {
        const i = e.insets && typeof e.insets === "object" ? e.insets : {};
        return {
            output: String(e.output || ""),
            enabled: e.enabled !== false,
            insets: { top: sa._number(i.top), bottom: sa._number(i.bottom), left: sa._number(i.left), right: sa._number(i.right) },
            dead_zones: (Array.isArray(e.dead_zones) ? e.dead_zones : []).filter(z => z && typeof z === "object")
                .map(z => ({ x: sa._number(z.x), y: sa._number(z.y), width: sa._number(z.width !== undefined ? z.width : z.w), height: sa._number(z.height !== undefined ? z.height : z.h) })).filter(z => z.width > 0 && z.height > 0),
            choice: (e.choice || e.line_choice) === "beside" ? "beside" : "clear",
            touch_works: e.touch_works === true,
            applied_by: e.applied_by === "system" ? "system" : "shell",
            mask_oled_black: e.mask_oled_black !== false,
            marked_on: e.marked_on && sa._number(e.marked_on.width) > 0 && sa._number(e.marked_on.height) > 0 ? { width: sa._number(e.marked_on.width), height: sa._number(e.marked_on.height) } : null
        };
    }
    readonly property string screenName: Quickshell.screens.length ? String(Quickshell.screens[0].name || "") : ""
    // The phone's own entry. It has one screen, so an entry under another name is still about that one: a name that
    // doesn't match must not show things on the broken part
    function _mine(all) {
        const named = all.findIndex(d => d && d.output === sa.screenName);
        return named >= 0 ? named : all.findIndex(d => d && typeof d === "object");
    }
    function _applyPhone(parsed) {
        const all = Array.isArray(parsed.displays) ? parsed.displays : [], e = all[sa._mine(all)] || null;
        sa._root = parsed;
        if (!e) return;
        sa.saved = sa._entry(e);
    }

    function _applyRaw(raw) {
        try {
            const parsed = JSON.parse(raw);
            if (Theme.phone && parsed && typeof parsed === "object" && !Array.isArray(parsed)) sa._applyPhone(parsed);
            if (!Theme.phone && parsed && typeof parsed === "object") {
                const found = {}, listed = Array.isArray(parsed.displays) ? parsed.displays : [];
                let ends = 0;
                for (let i = 0; i < listed.length; i++) {
                    const e = listed[i];
                    if (!e || typeof e.output !== "string") continue;
                    // Tried out for some seconds (osmund-screen-damage): it counts now, and not a moment longer, even if
                    // nobody takes it out of the file. An entry that is only there for that has nothing kept yet
                    const t = e.trying && typeof e.trying === "object" && Number(e.trying.until) * 1000 > Date.now() ? e.trying : null;
                    if (t) { found[e.output] = Object.assign(sa._entry(t), { output: e.output, applied_by: e.applied_by === "system" ? "system" : "shell" }); ends = ends === 0 ? Number(t.until) * 1000 : Math.min(ends, Number(t.until) * 1000); }
                    else if (e.only_trying !== true) found[e.output] = sa._entry(e);
                }
                if (ends > 0) { trial.interval = Math.max(50, ends - Date.now() + 50); trial.restart(); } else trial.stop();
                sa.displays = found;
                sa.revision += 1;
            }
            if (parsed && typeof parsed === "object") {
                sa.monitors = parsed.monitors && typeof parsed.monitors === "object" ? parsed.monitors : {};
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

    Timer { id: trial; onTriggered: if (sa._hasPrimary) sa._applyRaw(primary.text()) }
    // The shell writes files when it next looks at one. This makes it look now
    // A path whose changes our engine doesn't follow: on /dev/null it would wake for every program that throws words away
    FileView { id: nudge; path: Theme.phone ? "/proc/self/comm" : ""; printErrors: false }
    FileView {
        id: primary
        path: (Quickshell.env("XDG_CONFIG_HOME") || (Quickshell.env("HOME") + "/.config")) + "/osmund/display-safe-areas.json"
        printErrors: false
        watchChanges: true
        onFileChanged: reload()
        onLoaded: { sa._hasPrimary = true; sa._applyRaw(text()); }
    }
}
