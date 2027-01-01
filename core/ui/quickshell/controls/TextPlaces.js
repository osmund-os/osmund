.pragma library

// Where the letters of a text are, for a finger that picks some of them. No drawing here.
//
// Places in a text are counted the way the engine counts them: bytes in osmund-shell today, UTF-16 units
// when it follows JavaScript. Walking by the length of what sign() gives never stops half way, either way. Nothing outside this file should add 1 to a place.
// os/mobile/tests/test-text-places.mjs holds it to that on Node and on our own engine.

// What stands at a place, whole: the engine gives a whole emoji, Node half of one
function sign(t, i) {
    const c = t.charAt(i), n = t.charCodeAt(i);
    return n >= 0xd800 && n < 0xdc00 && c.length === 1 ? c + t.charAt(i + 1) : c;
}
// Signs that belong to the letter before: accents of their own, joiners, skin tones, keycaps
function isTail(c) {
    return c >= "\u0300" && c <= "\u036f" || c === "\u200d" || c >= "\ufe00" && c <= "\ufe0f" || c === "\u20e3" || c >= "🏻" && c <= "🏿" && c.length === "😀".length;
}
function isFlag(c) { return c >= "🇦" && c <= "🇿" && c.length === "😀".length; }

// Letters as a person sees them: { at, to, cs }. A family, a flag or an e with its accent is one
function letters(t) {
    const out = [];
    let last = null, open = false, half = false;
    let i = 0;
    while (i < t.length) {
        const c = sign(t, i);
        if (c === "") { i += 1; continue; }
        const flag = isFlag(c), joined = last !== null && c !== "\n" && last.cs[0] !== "\n" && (open || isTail(c) || flag && half);
        if (joined) { last.cs.push(c); last.to = i + c.length; }
        else { last = { at: i, to: i + c.length, cs: [c] }; out.push(last); }
        open = c === "\u200d";
        half = flag && !joined;
        i += c.length;
    }
    return out;
}

// The nearest place at or before `at` that is not inside a letter
function snap(t, at) {
    if (at >= t.length) return t.length;
    let to = 0;
    const all = letters(t);
    for (let i = 0; i < all.length && all[i].at <= at; i++) to = all[i].at;
    return to;
}
// The place one letter back
function back(t, at) {
    let to = 0;
    const all = letters(t.slice(0, at));
    if (all.length > 0) to = all[all.length - 1].at;
    return to;
}
// As much of `t` as fits in `room`, in whole letters
function fit(t, room) { return t.length <= room ? t : room <= 0 ? "" : t.slice(0, snap(t, room)); }

// Lines of a text, broken where the engine breaks them (FontEngine.break_lines): { from, to, ats, xs }.
// `em` gives how wide a letter is for its size, and is told where it is: words can have more than one face. ats and xs are every place on the line and how far along it is,
// the end too. Spaces a line was broken at belong to no line; a place among them is the end of the line before.
function lines(t, px, width, em) {
    const all = letters(t), out = [];
    let i = 0;
    for (;;) {
        const ats = [], xs = [];
        let x = 0, k = i, space = -1, broke = false;
        while (k < all.length && all[k].cs[0] !== "\n") {
            const l = all[k];
            let w = 0;
            for (let n = 0; n < l.cs.length; n++) w += em(l.cs[n], l.at) * px;
            // A line is as wide as its letters, rounded up to a whole point
            if (width > 0 && k > i && Math.floor(x + w + 0.999) > width) { broke = true; break; }
            if (k > i && (l.cs[0] === " " || l.cs[0] === "\t")) space = k;
            ats.push(l.at);
            xs.push(x);
            x += w;
            k++;
        }
        if (!broke) {
            const end = k < all.length ? all[k].at : t.length;
            ats.push(end);
            xs.push(x);
            out.push({ from: i < all.length ? all[i].at : t.length, to: end, ats: ats, xs: xs });
            if (k >= all.length) return out;
            i = k + 1;
            continue;
        }
        const cut = space > i ? space : k, n = cut - i;
        xs.push(x);
        const line = { from: all[i].at, to: all[cut].at, ats: ats.slice(0, n), xs: xs.slice(0, n + 1) };
        line.ats.push(line.to);
        out.push(line);
        i = cut;
        while (i < all.length && (all[i].cs[0] === " " || all[i].cs[0] === "\t")) i++;
        if (i >= all.length) return out;
        if (all[i].cs[0] === "\n") i++;
    }
}

// Which line a place is on, and how far along
function spot(ls, at) {
    let row = 0;
    for (let i = 1; i < ls.length && ls[i].from <= at; i++) row = i;
    const l = ls[row];
    let x = 0;
    for (let i = 0; i < l.ats.length && l.ats[i] <= at; i++) x = l.xs[i];
    return { row: row, x: x };
}
function rowNear(ls, row) { return ls[Math.max(0, Math.min(ls.length - 1, row))]; }
// The place between two letters that is nearest to x
function near(ls, row, x) {
    const l = rowNear(ls, row);
    let at = l.ats[0], far = Math.abs(x - l.xs[0]);
    for (let i = 1; i < l.ats.length; i++) {
        const d = Math.abs(x - l.xs[i]);
        if (d < far) { far = d; at = l.ats[i]; }
    }
    return at;
}
// The start of the letter that x is on, or the last one of the line
function on(ls, row, x) {
    const l = rowNear(ls, row);
    let at = l.ats[0];
    for (let i = 1; i < l.ats.length - 1; i++) if (x >= l.xs[i]) at = l.ats[i];
    return at;
}
function widthOf(ls, row) { const l = rowNear(ls, row); return l.xs[l.xs.length - 1]; }

// The stretch of each line between two places: { row, x, w }. `tight` is for a line under the words
function runs(ls, a, b, tight) {
    const out = [];
    for (let r = 0; r < ls.length; r++) {
        const l = ls[r];
        if (l.from >= b && l.from > a || l.to < a) continue;
        let from = l.xs[l.xs.length - 1], to = 0;
        for (let i = 0; i < l.ats.length; i++) {
            if (l.ats[i] >= a && l.xs[i] < from) from = l.xs[i];
            if (l.ats[i] <= b && l.xs[i] > to) to = l.xs[i];
        }
        // A break that was picked shows as a little room at the end of its line
        if (!tight && b > l.to && r + 1 < ls.length) to += 5;
        if (to > from) out.push({ row: r, x: from, w: to - from });
    }
    return out;
}

function isWord(c) { return /^[A-Za-z0-9_'’]$/.test(c) || c >= "\u00c0" && !(c >= "\u2000" && c <= "\u206f") && !(c >= "\u3000" && c <= "\u3003") && c !== "\u00d7" && c !== "\u00f7"; }
function isGap(c) { return c === " " || c === "\n" || c === "\t" || c === "\u00a0"; }

// The word at a place: { a, b }. On a space it is the word before, or the one after when there is none
function word(t, at) {
    const all = letters(t);
    if (all.length === 0) return { a: 0, b: 0 };
    let i = all.length - 1;
    for (let k = 0; k < all.length; k++) if (at < all[k].to) { i = k; break; }
    if (isGap(all[i].cs[0])) {
        let k = i;
        while (k > 0 && isGap(all[k].cs[0])) k--;
        if (isGap(all[k].cs[0])) { k = i; while (k < all.length - 1 && isGap(all[k].cs[0])) k++; }
        i = k;
    }
    let a = i, b = i;
    if (isWord(all[i].cs[0])) {
        while (a > 0 && isWord(all[a - 1].cs[0])) a--;
        while (b < all.length - 1 && isWord(all[b + 1].cs[0])) b++;
    }
    return { a: all[a].at, b: all[b].to };
}
