.pragma library

// Where things are on home: tiles on pages of cells. No drawing here, so every rule can be tested alone.
//
// An item: { key, kind, id, page, x, y, w, h } in cells. kind is "app", "widget" or "folder"; a folder also has
// name and apps (a list of ids). A kind, id or field this version doesn't know is kept as it is, so a newer
// layout survives an older shell. Every function gives back a new list and leaves the one it got alone.

var SCHEMA = "osmund.home-grid/v1";
var MOST_PAGES = 20;
var SIZES = [
    { id: "small", name: "Small", w: 1, h: 1 },
    { id: "wide", name: "Wide", w: 2, h: 1 },
    { id: "medium", name: "Medium", w: 2, h: 2 },
    { id: "large", name: "Large", w: 4, h: 2 }
];

function copyOf(item) {
    const out = {};
    for (const k in item) out[k] = item[k];
    return out;
}
function copyAll(items) {
    const out = [];
    for (let i = 0; i < items.length; i++) out.push(copyOf(items[i]));
    return out;
}
function indexOf(items, key) {
    for (let i = 0; i < items.length; i++) if (items[i].key === key) return i;
    return -1;
}
function find(items, key) {
    const i = indexOf(items, key);
    return i < 0 ? null : items[i];
}
function whole(v, least, most, otherwise) {
    const n = Math.floor(Number(v));
    return n >= least && n <= most ? n : otherwise;
}
function nextKey(items) {
    let most = 0;
    for (let i = 0; i < items.length; i++) {
        const n = Number(String(items[i].key).slice(1));
        if (n > most) most = n;
    }
    return "t" + (most + 1);
}

function overlaps(a, page, x, y, w, h) {
    return a.page === page && a.x < x + w && x < a.x + a.w && a.y < y + h && y < a.y + a.h;
}
// The tile over a cell, or null.
function at(items, page, x, y) {
    for (let i = 0; i < items.length; i++) if (overlaps(items[i], page, x, y, 1, 1)) return items[i];
    return null;
}
// `blocked` is a list of cells nothing may lie on, on any page: { x, y }. It comes last everywhere and can be left out.
function isBlocked(blocked, x, y, w, h) {
    for (let i = 0; blocked && i < blocked.length; i++) if (blocked[i].x >= x && blocked[i].x < x + w && blocked[i].y >= y && blocked[i].y < y + h) return true;
    return false;
}
// The cells that holes touch: { x, y, width, height } in points, from the grid's corner
function cellsUnder(holes, columns, rows, wide, high) {
    const out = [];
    for (let y = 0; y < rows; y++) for (let x = 0; x < columns; x++)
        for (let i = 0; i < holes.length; i++) {
            const o = holes[i];
            if (o.width > 0 && o.height > 0 && o.x < (x + 1) * wide && o.x + o.width > x * wide && o.y < (y + 1) * high && o.y + o.height > y * high) { out.push({ x: x, y: y }); break; }
        }
    return out;
}
function isFree(items, page, x, y, w, h, columns, rows, except, blocked) {
    if (x < 0 || y < 0 || x + w > columns || y + h > rows || isBlocked(blocked, x, y, w, h)) return false;
    for (let i = 0; i < items.length; i++)
        if (items[i].key !== except && overlaps(items[i], page, x, y, w, h)) return false;
    return true;
}
// The first place with room, reading left to right and page after page. A new page when all are full.
function freePlace(items, w, h, columns, rows, fromPage, except, blocked) {
    // With no room for it on an empty page there is none anywhere
    if (!hasRoom(w, h, columns, rows, blocked)) return null;
    for (let p = fromPage; p < MOST_PAGES; p++)
        for (let y = 0; y + h <= rows; y++)
            for (let x = 0; x + w <= columns; x++)
                if (isFree(items, p, x, y, w, h, columns, rows, except, blocked)) return { page: p, x: x, y: y };
    return null;
}
function hasRoom(w, h, columns, rows, blocked) {
    for (let y = 0; y + h <= rows; y++) for (let x = 0; x + w <= columns; x++) if (!isBlocked(blocked, x, y, w, h)) return true;
    return false;
}
// The free place nearest to where it was, on that page if there is one
function nearPlace(items, it, columns, rows, blocked) {
    let best = null, least = 1e9;
    if (it.page >= 0 && it.x >= 0 && it.y >= 0)
        for (let y = 0; y + it.h <= rows; y++) for (let x = 0; x + it.w <= columns; x++) {
            const far = Math.abs(x - it.x) + Math.abs(y - it.y);
            if (far < least && isFree(items, it.page, x, y, it.w, it.h, columns, rows, it.key, blocked)) { least = far; best = { page: it.page, x: x, y: y }; }
        }
    if (best) return best;
    // A hole took its place: rather smaller here than as large on another page
    if (it.page >= 0 && it.w * it.h > 1 && isBlocked(blocked, it.x, it.y, it.w, it.h)) {
        let size = 0;
        for (let h = it.h; h > 0; h--) for (let w = it.w; w > 0; w--) {
            if (w * h <= size) continue;
            for (let y = 0; y + h <= rows; y++) for (let x = 0; x + w <= columns; x++) {
                const far = Math.abs(x - it.x) + Math.abs(y - it.y);
                if ((w * h > size || far < least) && isFree(items, it.page, x, y, w, h, columns, rows, it.key, blocked)) { size = w * h; least = far; best = { page: it.page, x: x, y: y, w: w, h: h }; }
            }
        }
        if (size > 1) return best;
    }
    return freePlace(items, it.w, it.h, columns, rows, Math.max(0, it.page), it.key, blocked);
}
// A whole page to another place among them; the others keep their order
function movePage(items, from, to) {
    const n = pageCount(items);
    if (from === to || from < 0 || to < 0 || from >= n || to >= n) return null;
    const out = copyAll(items);
    for (let i = 0; i < out.length; i++) {
        const p = out[i].page;
        out[i].page = p === from ? to : from < to && p > from && p <= to ? p - 1 : from > to && p >= to && p < from ? p + 1 : p;
    }
    return out;
}
function onPage(items, page) {
    const out = [];
    for (let i = 0; i < items.length; i++) if (items[i].page === page) out.push(items[i]);
    return out;
}
function removePage(items, page) {
    const out = [];
    for (let i = 0; i < items.length; i++) if (items[i].page !== page) out.push(copyOf(items[i]));
    return closeGaps(out);
}
function pageCount(items) {
    let n = 1;
    for (let i = 0; i < items.length; i++) if (items[i].page + 1 > n) n = items[i].page + 1;
    return n;
}
// Pages nothing is on any more go, and the ones behind them move up.
function closeGaps(items) {
    const out = copyAll(items);
    let page = 0;
    for (let p = 0; p < MOST_PAGES; p++) {
        let used = false;
        for (let i = 0; i < out.length; i++) if (out[i].page === p) { out[i].page = page; used = true; }
        if (used) page++;
    }
    return out;
}

// Puts a tile somewhere; what is in the way finds the nearest room behind it. Null when it can't go there.
function settle(items, key, page, x, y, w, h, columns, rows, blocked) {
    if (page < 0 || page >= MOST_PAGES || x < 0 || y < 0 || x + w > columns || y + h > rows || isBlocked(blocked, x, y, w, h)) return null;
    const out = copyAll(items);
    const me = find(out, key);
    if (!me) return null;
    const moved = [];
    for (let i = 0; i < out.length; i++)
        if (out[i].key !== key && overlaps(out[i], page, x, y, w, h)) moved.push(out[i].key);
    me.page = page; me.x = x; me.y = y; me.w = w; me.h = h;
    for (let i = 0; i < moved.length; i++) {
        const other = find(out, moved[i]);
        other.page = -1;
        const place = freePlace(out, other.w, other.h, columns, rows, page, other.key, blocked);
        if (!place) return null;
        other.page = place.page; other.x = place.x; other.y = place.y;
    }
    return out;
}

// Whether dropping one tile on another puts them in a folder. Widgets don't go in folders.
function canJoin(items, key, onto) {
    const a = find(items, key), b = find(items, onto);
    return !!a && !!b && key !== onto && a.kind === "app" && (b.kind === "app" || b.kind === "folder");
}
function join(items, key, onto, name) {
    if (!canJoin(items, key, onto)) return null;
    const out = [];
    const id = find(items, key).id;
    for (let i = 0; i < items.length; i++) {
        if (items[i].key === key) continue;
        const it = copyOf(items[i]);
        if (it.key === onto) {
            const apps = it.kind === "folder" ? it.apps.slice() : [it.id];
            if (apps.indexOf(id) < 0) apps.push(id);
            if (it.kind === "app") { it.kind = "folder"; it.id = ""; it.name = name || "Folder"; }
            it.apps = apps;
        }
        out.push(it);
    }
    return closeGaps(out);
}
// Takes an app out of a folder and gives it a tile of its own. A folder with one app left becomes that app.
function takeOut(items, key, id, columns, rows, blocked) {
    const folder = find(items, key);
    const left = leaveFolder(items, key, id);
    return left === null ? null : add(left, { kind: "app", id: id, w: 1, h: 1 }, columns, rows, folder.page, blocked);
}
// The same without a tile for it. Null when it isn't in there.
function leaveFolder(items, key, id) {
    const out = copyAll(items);
    const folder = find(out, key);
    if (!folder || folder.kind !== "folder" || folder.apps.indexOf(id) < 0) return null;
    const left = [];
    for (let i = 0; i < folder.apps.length; i++) if (folder.apps[i] !== id) left.push(folder.apps[i]);
    folder.apps = left;
    if (left.length === 1) { folder.kind = "app"; folder.id = left[0]; delete folder.apps; delete folder.name; }
    return left.length ? out : remove(out, key);
}

// Smaller, until it goes on a page with these holes at all
function shrink(it, columns, rows, blocked) {
    while (!hasRoom(it.w, it.h, columns, rows, blocked) && (it.w > 1 || it.h > 1)) if (it.h >= it.w) it.h--; else it.w--;
}
function add(items, item, columns, rows, fromPage, blocked) {
    const it = copyOf(item);
    it.w = Math.min(whole(it.w, 1, 99, 1), columns);
    it.h = Math.min(whole(it.h, 1, 99, 1), rows);
    shrink(it, columns, rows, blocked);
    const place = freePlace(items, it.w, it.h, columns, rows, fromPage || 0, null, blocked);
    if (!place) return null;
    it.key = nextKey(items);
    it.page = place.page; it.x = place.x; it.y = place.y;
    const out = copyAll(items);
    out.push(it);
    return out;
}
function remove(items, key) {
    const out = [];
    for (let i = 0; i < items.length; i++) if (items[i].key !== key) out.push(copyOf(items[i]));
    return closeGaps(out);
}
// Another size, where it is if that fits on the page, otherwise moved in from the edge.
function resize(items, key, w, h, columns, rows, blocked) {
    const it = find(items, key);
    if (!it) return null;
    const wide = Math.min(w, columns), high = Math.min(h, rows);
    return settle(items, key, it.page, Math.min(it.x, columns - wide), Math.min(it.y, rows - high), wide, high, columns, rows, blocked);
}
function sizesFor(columns, rows) {
    const out = [];
    for (let i = 0; i < SIZES.length; i++) if (SIZES[i].w <= columns && SIZES[i].h <= rows) out.push(SIZES[i]);
    return out;
}
// One step with the arrow keys or the menu; past the side edge it goes to the page beside.
function step(items, key, dx, dy, columns, rows, blocked) {
    const it = find(items, key);
    if (!it) return null;
    let page = it.page, x = it.x, y = it.y;
    // Over a hole it goes on to the other side
    for (let n = 0; n < columns + rows; n++) {
        x += dx; y += dy;
        if (y < 0 || y + it.h > rows) return null;
        if (x < 0) { page--; x = columns - it.w; }
        else if (x + it.w > columns) { page++; x = 0; }
        if (page < 0 || page > pageCount(items)) return null;
        if (!isBlocked(blocked, x, y, it.w, it.h)) return settle(items, key, page, x, y, it.w, it.h, columns, rows, blocked);
    }
    return null;
}

// A list from a file with its broken entries gone. Places and sizes stay as they were arranged, whether or not they
// fit here; page -1 is no place yet. An app has one tile, so a second one goes.
function clean(list) {
    const out = [], keys = {}, apps = {};
    if (!Array.isArray(list)) return out;
    for (let i = 0; i < list.length && i < 500; i++) {
        const from = list[i];
        if (!from || typeof from !== "object" || typeof from.kind !== "string") continue;
        const it = copyOf(from);
        it.id = typeof it.id === "string" ? it.id : "";
        if (it.kind === "folder") {
            const inside = [];
            if (Array.isArray(it.apps)) for (let k = 0; k < it.apps.length; k++) if (typeof it.apps[k] === "string" && inside.indexOf(it.apps[k]) < 0) inside.push(it.apps[k]);
            if (!inside.length) continue;
            it.apps = inside;
            it.name = typeof it.name === "string" ? it.name : "Folder";
        } else if (it.kind === "app") {
            if (it.id === "" || apps["a:" + it.id]) continue;
            apps["a:" + it.id] = true;
        } else if (it.kind === "widget" && it.id === "") continue;
        it.w = whole(it.w, 1, 99, 1);
        it.h = whole(it.h, 1, 99, 1);
        it.page = whole(it.page, 0, MOST_PAGES - 1, -1);
        it.x = whole(it.x, 0, 99, -1);
        it.y = whole(it.y, 0, 99, -1);
        if (typeof it.key !== "string" || !/^t[0-9]+$/.test(it.key) || keys[it.key]) it.key = "";
        if (it.key) keys[it.key] = true;
        out.push(it);
    }
    for (let i = 0; i < out.length; i++) if (!out[i].key) out[i].key = nextKey(out);
    return out;
}
// The same list as it shows in this many cells: too large ones are cut down, what has no room here finds some.
function fit(list, columns, rows, blocked) {
    const out = [], later = [];
    for (let i = 0; i < list.length; i++) {
        const it = copyOf(list[i]);
        it.w = Math.min(it.w, columns);
        // Too tall for this page: half of it, if it shares the page, so that the apps under a clock stay with it
        if (it.h > rows) it.h = list.some(o => o !== list[i] && o.page === list[i].page) ? Math.max(1, Math.floor(rows / 2)) : rows;
        shrink(it, columns, rows, blocked);
        if (it.page >= 0 && it.x >= 0 && it.y >= 0 && isFree(out, it.page, it.x, it.y, it.w, it.h, columns, rows, null, blocked)) out.push(it);
        else later.push(it);
    }
    for (let i = 0; i < later.length; i++) {
        const it = later[i];
        const place = nearPlace(out, it, columns, rows, blocked);
        if (!place) continue;
        it.page = place.page; it.x = place.x; it.y = place.y;
        if (place.w) { it.w = place.w; it.h = place.h; }
        out.push(it);
    }
    return closeGaps(out);
}
function tidy(list, columns, rows, blocked) { return fit(clean(list), columns, rows, blocked); }

// A new tile gets its key from what shows here; one that had no room here may have that key already.
function rekey(saved, shown, after) {
    const out = copyAll(after);
    for (let i = 0; i < out.length; i++)
        if (!find(shown, out[i].key) && find(saved, out[i].key)) out[i].key = nextKey(saved.concat(out));
    return out;
}

// What to save after a change. `saved` is how it was arranged, `shown` how that looked here, `after` what it is now.
// A smaller screen shows a fitted copy; as long as nobody moved or resized a tile on it, the places of old are kept.
function carry(saved, shown, after) {
    const was = closeGaps(shown), now = closeGaps(after);
    // What had no room here isn't in `after` at all
    const unseen = saved.filter(t => !find(shown, t.key) && !find(after, t.key));
    // Pages move up when one empties. So each old page must have become one page of its own, in the same order;
    // anything else is somebody moving a tile, if only to the same cell of another page
    const page = [];
    for (let i = 0; i < now.length; i++) {
        const a = now[i], b = find(was, a.key);
        if (!b) continue;
        if (a.x !== b.x || a.y !== b.y || a.w !== b.w || a.h !== b.h || (page[b.page] !== undefined && page[b.page] !== a.page)) return after.concat(copyAll(unseen));
        page[b.page] = a.page;
    }
    let last = -1;
    for (let p = 0; p < page.length; p++) {
        if (page[p] === undefined) continue;
        if (page[p] <= last) return after.concat(copyAll(unseen));
        last = page[p];
    }
    const out = [];
    for (let i = 0; i < saved.length; i++) {
        const own = saved[i], a = find(after, own.key);
        // One there was no room for here is still in the list
        if (!a) { if (!find(shown, own.key)) out.push(copyOf(own)); continue; }
        const it = copyOf(a);
        it.page = own.page; it.x = own.x; it.y = own.y; it.w = own.w; it.h = own.h;
        out.push(it);
    }
    for (let i = 0; i < after.length; i++) if (!find(saved, after[i].key)) out.push(copyOf(after[i]));
    return out;
}

// Reads what is saved for a form ("phone" or "desktop") and screen. Null when nothing is, so the usual
// apps can be shown. A phone's "screens" are its styles: each is arranged on its own. `older` is the list the phone's home kept before there was a grid.
// "android@part" is the Android style in the good part of a broken screen: arranged on its own, and like the whole one until then.
function ownPart(part, form, screen) {
    if (part.screens && part.screens[screen]) return part.screens[screen];
    const whole = String(screen || "").split("@")[0];
    if (whole !== screen && part.screens && part.screens[whole]) return part.screens[whole];
    return form === "phone" && screen ? {} : part;
}
function readSaved(text, older, form, screen) {
    let doc = null;
    try { doc = JSON.parse(text); } catch (e) { doc = null; }
    if (doc && doc.schema === SCHEMA && doc[form]) {
        const part = doc[form];
        const own = ownPart(part, form, screen);
        if (Array.isArray(own.items)) return clean(own.items);
    }
    if (form !== "phone") return null;
    try { doc = JSON.parse(older); } catch (e) { doc = null; }
    if (doc && doc.version === 1 && Array.isArray(doc.items)) return clean(doc.items);
    return null;
}
function read(text, older, form, screen, columns, rows) {
    const saved = readSaved(text, older, form, screen);
    return saved === null ? null : fit(saved, columns, rows);
}
function setSize(own, cells, grid) {
    if (cells) own.cells = { columns: cells.columns, rows: cells.rows };
    if (grid) own.grid = { columns: grid.columns, rows: grid.rows };
    else if (grid === null) delete own.grid;
}
// { grid, cells }: the size someone chose, and the one it was arranged in. Null where the file doesn't say.
function readSize(text, form, screen) {
    const none = { grid: null, cells: null };
    let doc = null;
    try { doc = JSON.parse(text); } catch (e) { doc = null; }
    if (!doc || doc.schema !== SCHEMA || !doc[form]) return none;
    const own = ownPart(doc[form], form, screen);
    const size = v => v && typeof v === "object" && whole(v.columns, 2, 12, 0) && whole(v.rows, 1, 20, 0) ? { columns: whole(v.columns, 2, 12, 0), rows: whole(v.rows, 1, 20, 0) } : null;
    return { grid: size(own.grid), cells: size(own.cells) };
}
// Whether a name and an icon go into the cells of a grid. A little less than `gridsFor` asks, so a choice isn't lost by a few points.
function isRoomy(size, width, height) { return width / size.columns >= 68 && height / size.rows >= 80; }
// Grids worth choosing from: cells no smaller than a finger and a name need. The usual one is among them.
function gridsFor(width, height, usual) {
    const out = [];
    for (let c = 3; c <= 8; c++) for (let r = c + 1; r <= c + 2; r++) {
        const own = c === usual.columns && r === usual.rows;
        const w = width / c, h = height / r;
        if (own || (w >= 72 && h >= 84 && h / w > 0.9 && h / w < 1.7)) out.push({ columns: c, rows: r });
    }
    let has = false;
    for (let i = 0; i < out.length; i++) if (out[i].columns === usual.columns && out[i].rows === usual.rows) has = true;
    if (!has) out.push({ columns: usual.columns, rows: usual.rows });
    out.sort((a, b) => a.columns - b.columns || a.rows - b.rows);
    return out;
}
// A home arranged when there were only `low` rows at the bottom of the page: they stay there, now that there are more.
function lower(items, by) {
    const out = copyAll(items);
    for (let i = 0; i < out.length; i++) if (out[i].y >= 0) out[i].y += Math.max(0, by);
    return out;
}

// The whole file with this form's part changed and everything else as it was.
// Null when a newer version wrote the file: this one must not spoil it.
// `cells` is the grid it was arranged in, `grid` the size someone chose (null for the usual one).
function write(text, form, screen, items, dock, cells, grid) {
    let doc = null;
    try { doc = JSON.parse(text); } catch (e) { doc = null; }
    if (doc && typeof doc.schema === "string" && doc.schema !== SCHEMA && doc.schema.indexOf("osmund.home-grid/") === 0) return null;
    if (!doc || typeof doc !== "object" || doc.schema !== SCHEMA) doc = { schema: SCHEMA };
    const part = doc[form] && typeof doc[form] === "object" ? doc[form] : {};
    if (screen) {
        const screens = part.screens && typeof part.screens === "object" ? part.screens : {};
        const own = screens[screen] && typeof screens[screen] === "object" ? screens[screen] : {};
        own.items = items;
        if (dock) own.dock = dock;
        setSize(own, cells, grid);
        screens[screen] = own;
        part.screens = screens;
        // A screen nobody arranged starts like the one arranged last
        if (form === "desktop") part.items = items;
    } else { part.items = items; setSize(part, cells, grid); }
    if (dock && !screen) part.dock = dock;
    doc[form] = part;
    return JSON.stringify(doc, null, 1) + "\n";
}

// Where something of w by h can lie in `area` without touching a hole, as near to x, y as it goes. All in one and the
// same points, rectangles as { x, y, width, height }. With no such place: the highest free strip for it, and how high.
function clearSpot(w, h, x, y, holes, area) {
    const hits = (ax, ay, ah) => holes.some(o => o.width > 0 && o.height > 0 && o.x < ax + w && ax < o.x + o.width && o.y < ay + ah && ay < o.y + o.height);
    const right = Math.max(area.x, area.x + area.width - w), bottom = Math.max(area.y, area.y + area.height - h);
    const inX = v => Math.max(area.x, Math.min(right, v)), inY = v => Math.max(area.y, Math.min(bottom, v));
    const xs = [inX(x), area.x, right], ys = [inY(y), area.y, bottom];
    for (let i = 0; i < holes.length; i++) {
        xs.push(inX(holes[i].x - w), inX(holes[i].x + holes[i].width));
        ys.push(inY(holes[i].y - h), inY(holes[i].y + holes[i].height));
    }
    let best = null, least = 1e9;
    for (let i = 0; i < xs.length; i++) for (let k = 0; k < ys.length; k++) {
        const far = Math.abs(xs[i] - x) + Math.abs(ys[k] - y);
        if (far < least && !hits(xs[i], ys[k], h)) { least = far; best = { x: xs[i], y: ys[k], height: h }; }
    }
    if (best || h > area.height && !hits(inX(x), area.y, area.height)) return best || { x: inX(x), y: area.y, height: area.height };
    let most = 0;
    best = { x: inX(x), y: inY(y), height: Math.min(h, area.height) };
    for (let i = 0; i < xs.length; i++) {
        // From the top or from under a hole, down to the next one
        const tops = [area.y].concat(holes.map(o => inYLow(o, area)));
        for (let k = 0; k < tops.length; k++) {
            let end = area.y + area.height;
            if (tops[k] >= end || hits(xs[i], tops[k], 1)) continue;
            for (let n = 0; n < holes.length; n++) { const o = holes[n]; if (o.x < xs[i] + w && xs[i] < o.x + o.width && o.y >= tops[k] && o.y < end) end = o.y; }
            if (end - tops[k] > most) { most = end - tops[k]; best = { x: xs[i], y: tops[k], height: Math.min(h, most) }; }
        }
    }
    return best;
}
function inYLow(o, area) { return Math.max(area.y, o.y + o.height); }
// Room to leave at the end of what scrolls behind holes, so its last row can be pulled clear of them
function roomUnder(box, holes) {
    let most = 0;
    for (let i = 0; i < holes.length; i++) {
        const o = holes[i];
        if (o.width > 0 && o.x < box.x + box.width && box.x < o.x + o.width && o.y < box.y + box.height && box.y < o.y + o.height) most = Math.max(most, box.y + box.height - Math.max(box.y, o.y));
    }
    return most;
}

// Where an app can go without a hand: every folder, and the apps beside it on its page
function partners(items, key) {
    const out = [], me = find(items, key);
    if (!me || me.kind !== "app") return out;
    for (let i = 0; i < items.length; i++) if (items[i].kind === "folder") out.push(items[i]);
    for (let i = 0; i < items.length; i++) if (items[i].kind === "app" && items[i].key !== key && items[i].page === me.page) out.push(items[i]);
    return out;
}

// The dock: one row that is there on every page, for apps only. It is a list of ids beside the tiles.
function dockPut(dock, id, at, most) {
    const out = [];
    for (let i = 0; i < dock.length; i++) if (dock[i] !== id) out.push(dock[i]);
    if (out.length >= most) return null;
    out.splice(Math.max(0, Math.min(out.length, at)), 0, id);
    return out;
}
function dockTake(dock, id) {
    const out = [];
    for (let i = 0; i < dock.length; i++) if (dock[i] !== id) out.push(dock[i]);
    return out;
}
function readDock(text, form, screen) {
    let doc = null;
    try { doc = JSON.parse(text); } catch (e) { doc = null; }
    if (!doc || doc.schema !== SCHEMA || !doc[form]) return null;
    const part = doc[form];
    const own = ownPart(part, form, screen);
    if (!Array.isArray(own.dock)) return null;
    const out = [];
    for (let i = 0; i < own.dock.length && out.length < 12; i++) if (typeof own.dock[i] === "string" && own.dock[i] !== "" && out.indexOf(own.dock[i]) < 0) out.push(own.dock[i]);
    return out;
}

// Something is in the file, and it isn't a layout: worth keeping aside before a new one is written.
function isDamaged(text) {
    if (String(text || "").trim() === "") return false;
    let doc = null;
    try { doc = JSON.parse(text); } catch (e) { return true; }
    return !doc || typeof doc !== "object" || typeof doc.schema !== "string" || doc.schema.indexOf("osmund.home-grid/") !== 0;
}
// The old list with its first apps in the dock, where that phone showed them.
function olderDock(older, most) {
    let doc = null;
    try { doc = JSON.parse(older); } catch (e) { doc = null; }
    if (!doc || doc.version !== 1 || !Array.isArray(doc.items)) return null;
    const out = [];
    for (let i = 0; i < doc.items.length && out.length < most; i++) if (doc.items[i] && doc.items[i].kind === "app" && typeof doc.items[i].id === "string") out.push(doc.items[i].id);
    return out;
}
function without(items, ids) {
    const out = [];
    for (let i = 0; i < items.length; i++) if (items[i].kind !== "app" || ids.indexOf(items[i].id) < 0) out.push(items[i]);
    return out;
}
// A plain list without places, laid out in the last `low` rows of page after page
function lowRows(items, columns, rows, low) {
    const out = copyAll(items);
    let n = 0;
    for (let i = 0; i < out.length; i++) {
        if (out[i].page >= 0 || out[i].w > 1 || out[i].h > 1) continue;
        out[i].page = Math.floor(n / (columns * low)); out[i].x = n % columns; out[i].y = Math.max(0, rows - low) + Math.floor(n % (columns * low) / columns);
        n++;
    }
    return out;
}
// Places counted from the bottom (y: -1 is the last row) made into real ones.
function fromBottom(list, rows) {
    const out = [];
    for (let i = 0; i < list.length; i++) { const it = copyOf(list[i]); if (it.y < 0) it.y = Math.max(0, rows + it.y); out.push(it); }
    return out;
}
