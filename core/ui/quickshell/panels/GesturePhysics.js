// OSmund Mobile Touch Gesture Physics & Adaptive LTPO VRR Controller
// Pure ES/QML-compatible helper — unit-tested directly with Node.js (`os/mobile/tests/test-gesture-physics.mjs`).

const EDGE_THRESHOLD_DP = 24;
const SWIPE_COMMIT_DP = 56;
const QUICK_FLING_VELOCITY_DP_S = 650;
const HOLD_OVERVIEW_MS = 280;
const MIN_HEALTHY_WIDTH_DP = 320;
const MIN_HEALTHY_HEIGHT_DP = 400;
// Smaller than this each way is a spot; lower than LINE_DP right across the screen is a line. Anything else is a patch.
const SPOT_DP = 48;
const LINE_DP = 40;
// A finger on a button still works with this much of it dead
const SPECK_DP = 10;
// More marks than this are merged, outwards, so that all of them stay covered
const MAX_ZONES = 256;

/**
 * Computes the largest unobstructed healthy viewport rectangle from a shared
 * `~/.config/osmund/display-safe-areas.json` DisplaySafeArea object
 * (`{ enabled, insets: { top, bottom, left, right }, dead_zones: [{ x, y, width, height, mask_black }] }`).
 * Guarantees at least 320x400dp usable area so broken-screen masks can never brick touch control.
 * What is broken but stays inside the rectangle comes back in `kept`, for the layout to keep clear of (roundDeadZones).
 * Tested with core/crates/osmund-core/tests/screen-damage-cases.json.
 */
// `least` is the smallest part worth using, { width, height }: a phone's when it is not given
function computeHealthyViewport(screenWidthDp, screenHeightDp, safeArea, least) {
    const leastW = least ? least.width : MIN_HEALTHY_WIDTH_DP, leastH = least ? least.height : MIN_HEALTHY_HEIGHT_DP;
    const w = Math.max(leastW, Number(screenWidthDp || 480));
    const h = Math.max(leastH, Number(screenHeightDp || 1040));

    if (!safeArea || safeArea.enabled === false) {
        return {
            x: 0,
            y: 0,
            width: w,
            height: h,
            insets: { top: 0, bottom: 0, left: 0, right: 0 },
            clamped: false,
            kept: [],
        };
    }

    const rawInsets = safeArea.insets || safeArea;
    let left = Math.max(0, Math.round(Number(rawInsets.left || 0)));
    let rightInset = Math.max(0, Math.round(Number(rawInsets.right || 0)));
    let top = Math.max(0, Math.round(Number(rawInsets.top || 0)));
    let bottomInset = Math.max(0, Math.round(Number(rawInsets.bottom || 0)));
    let clamped = false;

    const maxH = Math.max(0, w - leastW);
    if (left + rightInset > maxH) {
        clamped = true;
        const sum = Math.max(1, left + rightInset);
        left = Math.floor((left * maxH) / sum);
        rightInset = maxH - left;
    }

    const maxV = Math.max(0, h - leastH);
    if (top + bottomInset > maxV) {
        clamped = true;
        const sum = Math.max(1, top + bottomInset);
        top = Math.floor((top * maxV) / sum);
        bottomInset = maxV - top;
    }

    let rx0 = left;
    let ry0 = top;
    let rx1 = w - rightInset;
    let ry1 = h - bottomInset;

    const kept = [];
    if (safeArea.auto_collapse_dead_zones !== false) {
        const found = roundDeadZones({ x0: rx0, y0: ry0, x1: rx1, y1: ry1 }, w, h, safeArea, leastW, leastH);
        if (found.best) {
            rx0 = found.best.x0;
            ry0 = found.best.y0;
            rx1 = found.best.x1;
            ry1 = found.best.y1;
        } else clamped = true;
        // One for each rectangle: `piece` says which belong together, `round` is the box round all of those
        let piece = 0;
        for (let i = 0; i < found.kept.length; i++) {
            const k = found.kept[i], inside = k.zones.filter(z => z.x1 > rx0 && z.x0 < rx1 && z.y1 > ry0 && z.y0 < ry1);
            for (let j = 0; j < inside.length; j++) kept.push({ kind: k.kind, piece: piece, x: inside[j].x0, y: inside[j].y0, width: inside[j].x1 - inside[j].x0, height: inside[j].y1 - inside[j].y0, round: { x: k.x0, y: k.y0, width: k.x1 - k.x0, height: k.y1 - k.y0 } });
            if (inside.length) piece++;
        }
    }

    return {
        x: rx0,
        y: ry0,
        width: Math.max(leastW, rx1 - rx0),
        height: Math.max(leastH, ry1 - ry0),
        insets: {
            top: ry0,
            bottom: Math.max(0, h - ry1),
            left: rx0,
            right: Math.max(0, w - rx1),
        },
        clamped: clamped,
        kept: kept,
    };
}

// The same part as seen on a screen that already is only `cut` of the panel: what is left to keep clear of, and what is
// black, from the top left of the cut. Nothing is counted twice
function withinCut(part, cut) {
    const x = Math.max(part.x, cut.x), y = Math.max(part.y, cut.y);
    const x1 = Math.min(part.x + part.width, cut.x + cut.width), y1 = Math.min(part.y + part.height, cut.y + cut.height);
    const out = {}, move = r => ({ x: r.x - cut.x, y: r.y - cut.y, width: r.width, height: r.height });
    for (const k in part) out[k] = part[k];
    // Marks that changed a moment ago, and the screen not yet: all there is
    const apart = x1 <= x || y1 <= y;
    out.x = apart ? 0 : x - cut.x;
    out.y = apart ? 0 : y - cut.y;
    out.width = apart ? cut.width : x1 - x;
    out.height = apart ? cut.height : y1 - y;
    out.insets = { top: out.y, left: out.x, right: cut.width - out.x - out.width, bottom: cut.height - out.y - out.height };
    out.kept = apart ? [] : part.kept.filter(k => k.x < x1 && k.x + k.width > x && k.y < y1 && k.y + k.height > y).map(k => {
        const at = move(k), moved = {};
        for (const n in k) moved[n] = k[n];
        moved.x = at.x; moved.y = at.y; moved.round = move(k.round);
        return moved;
    });
    return out;
}

// What was marked on a screen of another size (`marked_on`), for one of w by h: after a change of scale or resolution.
// Rounded outwards, so nothing broken is uncovered. Null when the screen was turned: where the marks went isn't known.
function fittedTo(w, h, safeArea) {
    const on = safeArea.marked_on;
    if (!on || !(on.width > 0) || !(on.height > 0) || (on.width === w && on.height === h)) return safeArea;
    if (on.width !== on.height && w !== h && on.width > on.height !== w > h) return null;
    const low = (v, from, to) => Math.floor(v * to / from), high = (v, from, to) => Math.min(to, Math.ceil(v * to / from));
    const i = safeArea.insets || {}, out = {};
    for (const k in safeArea) out[k] = safeArea[k];
    out.insets = { top: high(i.top || 0, on.height, h), bottom: high(i.bottom || 0, on.height, h), left: high(i.left || 0, on.width, w), right: high(i.right || 0, on.width, w) };
    out.dead_zones = (safeArea.dead_zones || []).map(z => {
        const x = low(z.x, on.width, w), y = low(z.y, on.height, h);
        return { x: x, y: y, width: high(z.x + z.width, on.width, w) - x, height: high(z.y + z.height, on.height, h) - y };
    });
    return out;
}

// The dead zones as { x0, y0, x1, y1 }, on the screen
function deadZoneList(safeArea, w, h) {
    const out = [], from = Array.isArray(safeArea.dead_zones) ? safeArea.dead_zones : [];
    for (let i = 0; i < from.length; i++) {
        const dz = from[i];
        if (!dz) continue;
        const x = Math.max(0, Math.round(Number(dz.x || 0))), y = Math.max(0, Math.round(Number(dz.y || 0)));
        const x1 = Math.min(w, x + Math.round(Number(dz.width !== undefined ? dz.width : dz.w || 0)));
        const y1 = Math.min(h, y + Math.round(Number(dz.height !== undefined ? dz.height : dz.h || 0)));
        if (x1 > x && y1 > y) out.push({ x0: x, y0: y, x1: x1, y1: y1 });
    }
    return merged(out, w, h);
}

// At most MAX_ZONES rectangles that cover everything in `zones`. A few stay exactly as they are; many are put on a grid,
// a coarser one until they fit, and a cell with anything broken in it counts as broken. As in screen_damage.rs
function merged(zones, w, h) {
    if (zones.length <= MAX_ZONES) return zones;
    for (let cell = 8; ; cell *= 2) {
        const across = Math.ceil(w / cell), down = Math.ceil(h / cell), wide = across + 1, marks = new Array(wide * (down + 1)).fill(0);
        // Each zone is noted at its corners only, and summed up once: the time doesn't grow with their size
        for (let i = 0; i < zones.length; i++) {
            const z = zones[i], x0 = Math.floor(z.x0 / cell), y0 = Math.floor(z.y0 / cell) * wide, x1 = Math.ceil(z.x1 / cell), y1 = Math.ceil(z.y1 / cell) * wide;
            marks[y0 + x0]++; marks[y0 + x1]--; marks[y1 + x0]--; marks[y1 + x1]++;
        }
        const out = [];
        let before = "", from = 0;
        for (let y = 0; y <= down; y++) {
            for (let x = 0; x < wide; x++) marks[y * wide + x] += (x > 0 ? marks[y * wide + x - 1] : 0) + (y > 0 ? marks[(y - 1) * wide + x] : 0) - (x > 0 && y > 0 ? marks[(y - 1) * wide + x - 1] : 0);
            if (y === down) break;
            const runs = [], bottom = Math.min(h, (y + 1) * cell);
            for (let x = 0; x < across; x++) {
                const a = x;
                while (x < across && marks[y * wide + x] > 0) x++;
                if (x > a) runs.push(a, x);
            }
            const now = runs.join(" ");
            if (now !== "" && now === before) for (let i = from; i < out.length; i++) out[i].y1 = bottom;
            else {
                from = out.length;
                for (let i = 0; i < runs.length; i += 2) out.push({ x0: runs[i] * cell, y0: y * cell, x1: Math.min(w, runs[i + 1] * cell), y1: bottom });
            }
            before = now;
        }
        if (out.length <= MAX_ZONES) return out;
    }
}

// Zones that touch are one piece: { x0, y0, x1, y1, zones }
function deadPieces(zones) {
    let pieces = [];
    for (let i = 0; i < zones.length; i++) {
        const z = zones[i], one = { x0: z.x0, y0: z.y0, x1: z.x1, y1: z.y1, zones: [z] }, rest = [];
        for (let p = 0; p < pieces.length; p++) {
            const q = pieces[p];
            if (!q.zones.some(o => o.x0 <= z.x1 && o.x1 >= z.x0 && o.y0 <= z.y1 && o.y1 >= z.y0)) { rest.push(q); continue; }
            one.x0 = Math.min(one.x0, q.x0);
            one.y0 = Math.min(one.y0, q.y0);
            one.x1 = Math.max(one.x1, q.x1);
            one.y1 = Math.max(one.y1, q.y1);
            one.zones = one.zones.concat(q.zones);
        }
        rest.push(one);
        pieces = rest;
    }
    return pieces;
}

function edges(from, to, zones, a, b) {
    const all = [from, to];
    for (let i = 0; i < zones.length; i++) {
        if (zones[i][a] > from && zones[i][a] < to) all.push(zones[i][a]);
        if (zones[i][b] > from && zones[i][b] < to) all.push(zones[i][b]);
    }
    all.sort((m, n) => m - n);
    return all.filter((v, i) => i === 0 || v !== all[i - 1]);
}

// The largest rectangle in `base` with none of the zones in it, or null when none is big enough to use
function largestClear(base, zones, leastW, leastH) {
    const xs = edges(base.x0, base.x1, zones, "x0", "x1"), ys = edges(base.y0, base.y1, zones, "y0", "y1");
    const since = [];                  // for each column: where the clear run that reaches this row began
    for (let c = 0; c < xs.length - 1; c++) since.push(base.y0);
    let best = null;
    for (let r = 0; r < ys.length - 1; r++) {
        const top = ys[r], bottom = ys[r + 1];
        for (let i = 0; i < zones.length; i++) {
            const z = zones[i];
            if (z.y0 >= bottom || z.y1 <= top) continue;
            for (let c = 0; c < since.length; c++) if (z.x0 < xs[c + 1] && z.x1 > xs[c]) since[c] = bottom;
        }
        // Every rectangle that ends at this row and can't grow sideways
        const open = [];
        for (let c = 0; c <= since.length; c++) {
            const now = c < since.length ? since[c] : bottom;
            let from = xs[c];
            while (open.length > 0 && open[open.length - 1].since < now) {
                const o = open.pop(), cw = xs[c] - o.from, ch = bottom - o.since;
                from = o.from;
                if (cw >= leastW && ch >= leastH && (!best || cw * ch > best.area)) best = { x0: o.from, y0: o.since, x1: xs[c], y1: bottom, area: cw * ch };
            }
            if (now < bottom && (open.length === 0 || open[open.length - 1].since > now)) open.push({ from: from, since: now });
        }
    }
    return best;
}

// The same ground as rectangles that don't overlap, so that areas can be added up
function withoutOverlaps(zones) {
    const ys = [], out = [];
    for (let i = 0; i < zones.length; i++) ys.push(zones[i].y0, zones[i].y1);
    ys.sort((m, n) => m - n);
    for (let r = 0; r + 1 < ys.length; r++) {
        if (ys[r] === ys[r + 1]) continue;
        const row = zones.filter(z => z.y0 <= ys[r] && z.y1 >= ys[r + 1]).sort((m, n) => m.x0 - n.x0);
        let upto = 0;
        for (let i = 0; i < row.length; i++) {
            if (row[i].x1 <= upto) continue;
            out.push({ x0: Math.max(upto, row[i].x0), y0: ys[r], x1: row[i].x1, y1: ys[r + 1] });
            upto = row[i].x1;
        }
    }
    return out;
}
function overlap(a, b) { return a.x1 > b.x0 && a.x0 < b.x1 && a.y1 > b.y0 && a.y0 < b.y1; }

// Only what is marked should be lost. A piece is cut off when that gives up less than a tenth of the screen that still
// works (a strip along an edge, a dead half); the others stay inside and are kept clear of. "beside" cuts off all but
// spots. The same as screen_damage.rs in osmund-core, and tested with the same cases
function roundDeadZones(base, w, h, safeArea, leastW, leastH) {
    const zones = deadZoneList(safeArea, w, h), pieces = deadPieces(zones), beside = (safeArea.choice || safeArea.line_choice) === "beside";
    const size = a => (a.x1 - a.x0) * (a.y1 - a.y0), tenth = size(base) / 10;
    for (let i = 0; i < pieces.length; i++) {
        const p = pieces[i], pw = p.x1 - p.x0, ph = p.y1 - p.y0;
        p.kind = pw * 10 >= w * 9 && ph <= LINE_DP ? "line" : ph * 10 >= h * 9 && pw <= LINE_DP ? "upright" : pw <= SPOT_DP && ph <= SPOT_DP ? "spot" : "patch";
        // `reach` is for a page whose buttons all have to work: "patch" cuts those off too, "spot" also every spot that
        // could make a button fail
        p.cut = (beside && p.kind !== "spot") || (!!safeArea.reach && p.kind === "patch") || (safeArea.reach === "spot" && p.kind === "spot" && Math.max(pw, ph) >= SPECK_DP);
    }
    pieces.sort((m, n) => m.y0 - n.y0 || m.x0 - n.x0 || m.y1 - n.y1 || m.x1 - n.x1);
    const zonesOf = list => list.reduce((all, p) => all.concat(p.zones), []);
    let gone = zonesOf(pieces.filter(p => p.cut));
    let best = largestClear(base, gone, leastW, leastH);
    if (!best) return { best: null, kept: [] };

    const broken = withoutOverlaps(zones);
    const working = part => broken.reduce((left, z) => overlap(z, part) ? left - (Math.min(z.x1, part.x1) - Math.max(z.x0, part.x0)) * (Math.min(z.y1, part.y1) - Math.max(z.y0, part.y0)) : left, size(part));
    // Is anything left worth using? A part with no patch in it, or one that is for a quarter broken at most, with
    // nothing right across it: leave out the smallest patches until there is a part
    if (!beside && !safeArea.reach) {
        const large = pieces.filter(p => p.kind === "patch").map((p, at) => ({ zones: p.zones, size: size(p), at: at, x0: p.x0, y0: p.y0, x1: p.x1, y1: p.y1 })).sort((m, n) => n.size - m.size || m.at - n.at);
        let n = large.length, part = null;
        while (!(part = largestClear(base, zonesOf(large.slice(0, n)), leastW, leastH)) && n > 0) n--;
        const across = p => overlap(p, part) && ((Math.min(p.x1, part.x1) - Math.max(p.x0, part.x0)) * 10 >= (part.x1 - part.x0) * 9 || (Math.min(p.y1, part.y1) - Math.max(p.y0, part.y0)) * 10 >= (part.y1 - part.y0) * 9);
        if (!part || large.slice(n).some(across) || (n < large.length && (size(part) - working(part)) * 4 > size(part))) return { best: null, kept: [] };
    }
    const from = working(best), order = [];
    for (let i = 0; i < pieces.length; i++) {
        const part = pieces[i].cut ? null : largestClear(best, pieces[i].zones, leastW, leastH);
        if (part) order.push({ loss: from - working(part), at: i });
    }
    order.sort((m, n) => m.loss - n.loss || m.at - n.at);
    // A piece can become cheap once its neighbour has gone, like a spot just above a dead half: look again then
    for (let pass = 0; pass < 4; pass++) {
        const before = gone.length;
        for (let i = 0; i < order.length; i++) {
            const p = pieces[order[i].at];
            if (p.cut) continue;
            const more = gone.concat(p.zones), part = largestClear(base, more, leastW, leastH);
            if (part && from - working(part) < tenth) { best = part; gone = more; p.cut = true; }
        }
        if (gone.length === before) break;
    }
    return { best: best, kept: pieces.filter(p => !p.cut) };
}

/**
 * Returns true if logical touch coordinate (px, py) lies inside a masked edge or dead zone.
 */
function isPointInDeadZone(px, py, screenWidthDp, screenHeightDp, safeArea) {
    if (!safeArea || safeArea.enabled === false) return false;
    const hv = computeHealthyViewport(screenWidthDp, screenHeightDp, safeArea);
    if (px < hv.x || px >= hv.x + hv.width || py < hv.y || py >= hv.y + hv.height) {
        return true;
    }
    const deadZones = Array.isArray(safeArea.dead_zones) ? safeArea.dead_zones : [];
    for (let i = 0; i < deadZones.length; i++) {
        const dz = deadZones[i];
        if (!dz) continue;
        const x = Number(dz.x || 0);
        const y = Number(dz.y || 0);
        const w = Number(dz.width !== undefined ? dz.width : dz.w || 0);
        const h = Number(dz.height !== undefined ? dz.height : dz.h || 0);
        if (w > 0 && h > 0 && px >= x && px < x + w && py >= y && py < y + h) {
            return true;
        }
    }
    return false;
}

/**
 * Classifies a touch gesture from start/end coordinates (in density-independent pixels)
 * and duration (milliseconds) across any phone screen dimension.
 * When `opts.safeArea` is supplied, phantom touches inside dead zones are rejected and
 * edge gestures remap automatically to the healthy screen boundaries!
 */
function classifyGesture(opts) {
    const startX = Number(opts.startX || 0);
    const startY = Number(opts.startY || 0);
    const endX = Number(opts.endX || 0);
    const endY = Number(opts.endY || 0);
    const screenWidthDp = Math.max(240, Number(opts.screenWidthDp || 480));
    const screenHeightDp = Math.max(480, Number(opts.screenHeightDp || 1040));
    const durationMs = Math.max(1, Number(opts.durationMs || 150));

    if (opts.safeArea && isPointInDeadZone(startX, startY, screenWidthDp, screenHeightDp, opts.safeArea)) {
        return { action: "blocked-dead-zone", committed: false, velocityDpS: 0 };
    }

    const hv = opts.safeArea
        ? computeHealthyViewport(screenWidthDp, screenHeightDp, opts.safeArea)
        : { x: 0, y: 0, width: screenWidthDp, height: screenHeightDp };

    const dx = endX - startX;
    const dy = endY - startY;
    const absDx = Math.abs(dx);
    const absDy = Math.abs(dy);
    const velocityX = (absDx / durationMs) * 1000;
    const velocityY = (absDy / durationMs) * 1000;

    // 1. Healthy bottom edge upward swipe -> Home or Overview (hold)
    if (startY >= hv.y + hv.height - EDGE_THRESHOLD_DP && dy <= -SWIPE_COMMIT_DP && absDy > absDx) {
        if (durationMs >= HOLD_OVERVIEW_MS && velocityY < QUICK_FLING_VELOCITY_DP_S) {
            return { action: "overview", committed: true, velocityDpS: Math.round(velocityY) };
        }
        return { action: "home", committed: true, velocityDpS: Math.round(velocityY) };
    }

    // 2. Healthy top edge downward pull -> Left = Notifications, Right = Privacy & Quick Toggles
    if (startY <= hv.y + EDGE_THRESHOLD_DP && dy >= SWIPE_COMMIT_DP && absDy > absDx) {
        const rightHalf = startX >= hv.x + hv.width * 0.5;
        return {
            action: rightHalf ? "quick-privacy" : "notifications",
            committed: true,
            velocityDpS: Math.round(velocityY),
        };
    }

    // 3. Healthy left or right edge inward horizontal swipe -> Back navigation
    const fromLeftEdge = startX <= hv.x + EDGE_THRESHOLD_DP && dx >= SWIPE_COMMIT_DP;
    const fromRightEdge = startX >= hv.x + hv.width - EDGE_THRESHOLD_DP && dx <= -SWIPE_COMMIT_DP;
    if ((fromLeftEdge || fromRightEdge) && absDx > absDy) {
        return { action: "back", committed: true, velocityDpS: Math.round(velocityX) };
    }

    return { action: "none", committed: false, velocityDpS: Math.round(Math.max(velocityX, velocityY)) };
}

/**
 * Selects the optimal display refresh rate (Hz) for any phone panel (LTPO 1-120Hz,
 * 10-120Hz Pixel 6 Pro, 60-90Hz Fairphone 5, or fixed 60Hz PinePhone Pro).
 */
function selectRefreshRateHz(panel, state) {
    const minHz = Math.max(1, Number(panel.minHz || 60));
    const maxHz = Math.max(minHz, Number(panel.maxHz || 60));
    const supportsLtpo = Boolean(panel.vrrLtpo);

    if (state.screenOff) {
        return 0;
    }
    if (state.touchActive || Number(state.flingVelocityDpS || 0) >= 120) {
        return maxHz;
    }
    if (state.videoFps && Number(state.videoFps) > 0) {
        const fps = Number(state.videoFps);
        if (fps <= 30 && minHz <= 30 && supportsLtpo) return 30;
        if (fps <= 60 && maxHz >= 60) return 60;
        return Math.min(maxHz, Math.max(minHz, Math.round(fps)));
    }
    // Static UI / reading -> drop to minimum panel rate to maximize OLED battery life
    return supportsLtpo ? minHz : Math.min(60, maxHz);
}

/**
 * Computes convergent layout mode from logical screen dimensions (portrait vs landscape/desktop).
 */
function layoutModeForViewport(logicalWidthDp, logicalHeightDp, externalDisplayConnected) {
    if (externalDisplayConnected || (logicalWidthDp >= 900 && logicalHeightDp >= 600)) {
        return { mode: "desktop-tiling", columns: 2, showDock: true, gapPx: 8 };
    }
    if (logicalWidthDp > logicalHeightDp && logicalWidthDp >= 640) {
        return { mode: "landscape-split", columns: 2, showDock: false, gapPx: 4 };
    }
    return { mode: "portrait-monocle", columns: 1, showDock: false, gapPx: 0 };
}

if (typeof module !== "undefined" && module.exports) {
    module.exports = {
        EDGE_THRESHOLD_DP,
        SWIPE_COMMIT_DP,
        QUICK_FLING_VELOCITY_DP_S,
        HOLD_OVERVIEW_MS,
        merged,
        fittedTo,
        withinCut,
        MIN_HEALTHY_WIDTH_DP,
        MIN_HEALTHY_HEIGHT_DP,
        computeHealthyViewport,
        isPointInDeadZone,
        classifyGesture,
        selectRefreshRateHz,
        layoutModeForViewport,
    };
}
