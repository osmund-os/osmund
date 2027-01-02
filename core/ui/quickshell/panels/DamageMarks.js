.pragma library

// What is marked as broken on a screen, while it is being marked. No drawing here, so it can be tested alone.
//
// { w, h, rows, lines, points }: painted cells as one row of "0" and "1" each; thin lines { upright, at, thick }, right
// across the screen; and small squares { x, y, size }. Every function gives back a new one and leaves the one it got alone.

// Fine enough for a few pixels, and still quick to go through on a large screen
var CELL = 2;
var MOST_LINE = 40;
var MOST_POINT = 48;
var THICKS = [1, 2, 4, 8, 12, 16, 20];
var SIZES = [2, 4, 8, 16, 32];

function row(across, from, to) { return "0".repeat(from) + "1".repeat(to - from) + "0".repeat(across - to); }
function copyOf(m, change) {
    const out = { w: m.w, h: m.h, rows: m.rows, lines: m.lines, points: m.points };
    for (const k in change) out[k] = change[k];
    return out;
}
function blank(w, h) {
    const rows = [], empty = row(Math.ceil(w / CELL), 0, 0);
    for (let i = 0; i < Math.ceil(h / CELL); i++) rows.push(empty);
    return { w: w, h: h, rows: rows, lines: [], points: [] };
}
function isEmpty(m) { return m.lines.length === 0 && m.points.length === 0 && !m.rows.some(r => r.indexOf("1") >= 0); }

// Paints a rectangle into `rows`, or takes it away. Outwards to whole cells, so nothing broken is left out
function put(rows, across, x, y, wide, tall, on) {
    const a = Math.max(0, Math.floor(x / CELL)), b = Math.min(across, Math.ceil((x + wide) / CELL));
    const from = Math.max(0, Math.floor(y / CELL)), to = Math.min(rows.length, Math.ceil((y + tall) / CELL));
    if (b <= a || to <= from) return;
    const part = (on ? "1" : "0").repeat(b - a);
    for (let i = from; i < to; i++) if (rows[i].slice(a, b) !== part) rows[i] = rows[i].slice(0, a) + part + rows[i].slice(b);
}
function paint(m, x, y, wide, tall, on) {
    const rows = m.rows.slice();
    put(rows, Math.ceil(m.w / CELL), x, y, wide, tall, on);
    return copyOf(m, { rows: rows });
}
// A brush `size` wide drawn from one place to another
function stroke(m, x0, y0, x1, y1, size, on) {
    const rows = m.rows.slice(), across = Math.ceil(m.w / CELL), far = Math.max(Math.abs(x1 - x0), Math.abs(y1 - y0)), steps = Math.max(1, Math.ceil(far / Math.max(1, size / 2)));
    for (let k = 0; k <= steps; k++) put(rows, across, x0 + (x1 - x0) * k / steps - size / 2, y0 + (y1 - y0) * k / steps - size / 2, size, size, on);
    return copyOf(m, { rows: rows });
}

// Painted cells as rectangles: rows that are the same become one
function boxes(m) {
    const out = [];
    let from = 0;
    for (let r = 1; r <= m.rows.length; r++) {
        if (r < m.rows.length && m.rows[r] === m.rows[from]) continue;
        let a = m.rows[from].indexOf("1");
        while (a >= 0) {
            let b = m.rows[from].indexOf("0", a);
            if (b < 0) b = m.rows[from].length;
            out.push({ x: a * CELL, y: from * CELL, width: Math.min(m.w, b * CELL) - a * CELL, height: Math.min(m.h, r * CELL) - from * CELL });
            a = m.rows[from].indexOf("1", b);
        }
        from = r;
    }
    return out;
}
function lineBox(m, l) { return l.upright ? { x: l.at, y: 0, width: l.thick, height: m.h } : { x: 0, y: l.at, width: m.w, height: l.thick }; }
function pointBox(p) { return { x: p.x, y: p.y, width: p.size, height: p.size }; }
function zones(m) { return boxes(m).concat(m.lines.map(l => lineBox(m, l)), m.points.map(pointBox)); }

// What was kept before, to go on from there
function read(kept, w, h) {
    let m = blank(w, h);
    const lines = [], points = [];
    for (let i = 0; i < kept.length; i++) {
        const z = kept[i];
        if (z.x === 0 && z.width >= w && z.height <= MOST_LINE) lines.push({ upright: false, at: z.y, thick: z.height });
        else if (z.y === 0 && z.height >= h && z.width <= MOST_LINE) lines.push({ upright: true, at: z.x, thick: z.width });
        else if (z.width === z.height && SIZES.indexOf(z.width) >= 0) points.push({ x: z.x, y: z.y, size: z.width });
        else m = paint(m, z.x, z.y, z.width, z.height, true);
    }
    return copyOf(m, { lines: lines, points: points });
}

// ---- Lines and points: put down roughly, then moved one point at a time. The one put down or touched last is the one
// the buttons mean, so it is always the last in its list
function within(v, least, most) { return Math.max(least, Math.min(most, Math.round(v))); }
function last(list, change) { return list.slice(0, -1).concat([change(list[list.length - 1])]); }
function toEnd(list, i) { return list.filter((l, k) => k !== i).concat([list[i]]); }

function lineNear(m, x, y, far) {
    let best = -1, least = far;
    for (let i = 0; i < m.lines.length; i++) { const l = m.lines[i], d = Math.abs(l.at + l.thick / 2 - (l.upright ? x : y)); if (d < least) { least = d; best = i; } }
    return best;
}
function pointNear(m, x, y, far) {
    let best = -1, least = far;
    for (let i = 0; i < m.points.length; i++) { const p = m.points[i], d = Math.max(Math.abs(p.x + p.size / 2 - x), Math.abs(p.y + p.size / 2 - y)); if (d < least) { least = d; best = i; } }
    return best;
}
// Touching a line or point takes hold of it; anywhere else puts down a new one
function touchLine(m, x, y, upright, far) {
    const i = lineNear(m, x, y, far);
    return copyOf(m, { lines: i >= 0 ? toEnd(m.lines, i) : m.lines.concat([{ upright: upright, at: within((upright ? x : y) - 4, 0, (upright ? m.w : m.h) - 8), thick: 8 }]) });
}
function touchPoint(m, x, y, far) {
    const i = pointNear(m, x, y, far);
    return copyOf(m, { points: i >= 0 ? toEnd(m.points, i) : m.points.concat([{ x: within(x - 4, 0, m.w - 8), y: within(y - 4, 0, m.h - 8), size: 8 }]) });
}
function moveLine(m, dx, dy) { return m.lines.length === 0 ? m : copyOf(m, { lines: last(m.lines, l => ({ upright: l.upright, thick: l.thick, at: within(l.at + (l.upright ? dx : dy), 0, (l.upright ? m.w : m.h) - l.thick) })) }); }
function movePoint(m, dx, dy) { return m.points.length === 0 ? m : copyOf(m, { points: last(m.points, p => ({ size: p.size, x: within(p.x + dx, 0, m.w - p.size), y: within(p.y + dy, 0, m.h - p.size) })) }); }
function next(list, now) { for (let i = 0; i < list.length; i++) if (list[i] > now) return list[i]; return list[0]; }
// The next size, and after the largest the smallest again. It grows round its middle
function sizeLine(m) { return m.lines.length === 0 ? m : copyOf(m, { lines: last(m.lines, l => { const t = next(THICKS, l.thick); return { upright: l.upright, thick: t, at: within(l.at + (l.thick - t) / 2, 0, (l.upright ? m.w : m.h) - t) }; }) }); }
function sizePoint(m) { return m.points.length === 0 ? m : copyOf(m, { points: last(m.points, p => { const s = next(SIZES, p.size); return { size: s, x: within(p.x + (p.size - s) / 2, 0, m.w - s), y: within(p.y + (p.size - s) / 2, 0, m.h - s) }; }) }); }
// Takes away what is under the eraser: paint, and any line or point it touches
function erase(m, x, y, size, far) {
    const l = lineNear(m, x, y, far), p = pointNear(m, x, y, far), less = paint(m, x - size / 2, y - size / 2, size, size, false);
    return copyOf(less, { lines: l >= 0 ? m.lines.filter((v, i) => i !== l) : m.lines, points: p >= 0 ? m.points.filter((v, i) => i !== p) : m.points });
}
