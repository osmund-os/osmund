.pragma library

// The OSmund menu on a phone, from the same file as Super+Space: which entries are shown, what they do, and what a
// search finds, in which order. Nothing here draws or runs anything. Tested by os/mobile/tests/test-phone-menu.mjs.

const PAGES = { wifi: "wifi", display: "sun", sounds: "sound", keyboard: "keyboard", buttons: "power", links: "pin", privacy: "shield", developer: "terminal", updates: "download", backup: "drive" };
const OPENS = { apps: "apps", shade: "flip", tailscale: "net", bluetooth: "bluetooth", share: "share", downloads: "android", appsettings: "android", remove: "trash", clock: "clock", about: "info", assistant: "mic", ai: "chat", camera: "camera", damage: "half" };
const DOES = { ask: "chat", talk: "mic", screenshot: "screen", lock: "lock", reboot: "restart", poweroff: "power" };
const SECTIONS = { apps: "apps", connect: "wifi", look: "image", ai: "mic", capture: "screen", devices: "phone", privacy: "shield", system: "settings", help: "info", apps_get: "download", apps_remove: "trash", apps_android: "android",
    apps_games: "play", get_browser: "globe", get_apps: "apps", get_editor: "edit", get_ai: "chat", get_dev: "terminal", get_game: "play", dev_lang: "words", dev_lang2: "words", dev_cli: "terminal", dev_kb: "keyboard", sys_updates: "download", sys_power: "power", priv_tel: "eye", priv_signin: "lock" };

// "page:wifi" -> { kind: "page", to: "wifi" }, or null for what this phone doesn't know
function act(text) {
    const t = String(text || ""), at = t.indexOf(":");
    if (at < 1) return null;
    const kind = t.slice(0, at), to = t.slice(at + 1);
    if (kind === "page") return PAGES[to] ? { kind: kind, to: to } : null;
    if (kind === "open") return OPENS[to] ? { kind: kind, to: to } : null;
    if (kind === "do") return DOES[to] ? { kind: kind, to: to } : null;
    if (kind === "get") return /^[a-z0-9][a-z0-9-]*$/.test(to) ? { kind: kind, to: to } : null;
    if (kind === "web") return /^https?:\/\/[^\s"'\\]+$/.test(to) ? { kind: kind, to: to } : null;
    return null;
}
function glyph(a) { return a.kind === "page" ? PAGES[a.to] : a.kind === "open" ? OPENS[a.to] : a.kind === "do" ? DOES[a.to] : a.kind === "get" ? "download" : "globe"; }

// The sections a phone has: { root: { title, rows: [...] }, ... }. A row has `go` (a section) or `act`.
// A section with nothing for a phone isn't there, and one with a single entry is that entry.
function shape(menus, has) {
    const out = {};
    const build = (id, depth) => {
        if (out[id] !== undefined) return out[id];
        const m = menus ? menus[id] : null;
        if (!m || depth > 8) return null;
        out[id] = null;
        const rows = [];
        for (const it of (m.items || []).concat(m.phone_items || [])) {
            if (!it || !it.label || (it.phone_needs && !(has && has[it.phone_needs]))) continue;
            const a = act(it.phone), label = it.phone_label || it.label, words = (it.keywords ? String(it.keywords) : "") + (it.phone_label ? " " + it.label : "");
            if (a) { rows.push({ id: it.id, label: label, words: words, act: a, icon: glyph(a), menu: id }); continue; }
            if (it.phone || !it.submenu) continue;
            const sub = build(it.submenu, depth + 1);
            if (!sub) continue;
            if (sub.rows.length === 1) rows.push(sub.rows[0]);
            else rows.push({ id: it.id, label: label, words: words, go: it.submenu, icon: SECTIONS[it.id] || "rows", menu: id });
        }
        if (rows.length === 0) return null;
        out[id] = { title: id === "root" ? "Menu" : m.title, rows: rows };
        return out[id];
    };
    build("root", 0);
    for (const id of Object.keys(out)) if (!out[id] || (id !== "root" && out[id].rows.length === 1)) delete out[id];
    return out;
}

// Every entry once, with the way to it: "Apps › Get apps › Browsers"
function actions(tree) {
    const out = [], seen = {};
    const walk = (id, trail) => {
        const m = tree[id];
        if (!m || trail.length > 8) return;
        for (const r of m.rows) {
            if (r.go) walk(r.go, trail.concat([r.label]));
            else if (!seen[r.id]) { seen[r.id] = true; out.push(Object.assign({ path: trail.join(" › ") }, r)); }
        }
    };
    walk("root", []);
    return out;
}

function wordsOf(text) { return String(text || "").toLowerCase().replace(/[\s\-_.\/()&,:]+/g, " ").trim().split(" "); }
// (A class that says "not these" needs its +: our engine stops on half a letter such as é otherwise.)
// How well a name fits what was typed, from 100 down; 0 is not at all. The same steps as the desktop's menu
function score(text, q, fuzzy) {
    if (!text || !q) return 0;
    const t = String(text).toLowerCase(), flat = t.replace(/[^a-z0-9]+/g, ""), qf = q.replace(/[^a-z0-9]+/g, "");
    if (t === q || (qf !== "" && flat === qf)) return 100;
    if (t.startsWith(q) || (qf.length > 1 && flat.startsWith(qf))) return 80;
    const words = wordsOf(t);
    if (words.some(w => w.startsWith(q))) return 60;
    if (q.length >= 4 && words.some(w => w.length >= 3 && q.startsWith(w) && q.length - w.length <= 2)) return 50;
    if (q.length > 1 && (t.indexOf(q) >= 0 || (qf.length > 2 && flat.indexOf(qf) >= 0))) return 40;
    if (!fuzzy || qf.length < 2) return 0;
    if (words.map(w => w.charAt(0)).join("").startsWith(qf)) return 30;
    // Letters in order, as "dsc" for Discord. In a long name that is chance
    if (flat.length > qf.length * 3) return 0;
    let at = 0;
    for (let i = 0; i < flat.length && at < qf.length; i++) if (flat.charAt(i) === qf.charAt(at)) at++;
    return at === qf.length ? 22 : 0;
}
// Several words that are each somewhere count too
function fit(name, more, q) {
    let s = Math.max(score(name, q, true), score(more, q, false) * 0.7);
    if (s === 0 && q.indexOf(" ") > 0) {
        const all = name + " " + more;
        if (wordsOf(q).every(w => score(all, w, false) >= 40)) s = 45;
    }
    return s;
}
// The best first. Loose matches, letters here and there, only when nothing fits well: a phone has no room for guesses
function best(list, most, of) {
    const all = list.map((x, i) => ({ x: x, s: of(x), i: i })).filter(r => r.s > 0).sort((a, b) => b.s - a.s || a.i - b.i);
    const least = all.length > 0 && all[0].s >= 60 ? 25 : 0;
    return all.filter(r => r.s > least).slice(0, most).map(r => r.x);
}

// A sum, worked out here: + - * / % ^ and brackets. "" when it isn't one
function sum(text) {
    const t = String(text || "").replace(/^=/, "").replace(/\s+/g, "").replace(/×/g, "*").replace(/÷/g, "/").replace(/,/g, "");
    if (t.length > 120 || !/^[0-9+\-*\/().%^]+$/.test(t) || !/[0-9)%][+\-*\/%^]+[0-9(.\-]/.test(t) && !/[0-9]%$/.test(t)) return "";
    let at = 0, bad = false, deep = 0;
    const next = () => t.charAt(at);
    function number() {
        if (next() === "-") { at++; return -power(); }
        if (next() === "+") { at++; return power(); }
        if (next() === "(") {
            if (++deep > 30) { bad = true; return 0; }
            at++;
            const v = plus();
            if (next() === ")") at++; else bad = true;
            deep--;
            return v;
        }
        const from = at;
        while (at < t.length && "0123456789.".indexOf(t.charAt(at)) >= 0) at++;
        const n = Number(t.slice(from, at));
        if (from === at || isNaN(n)) bad = true;
        return n;
    }
    function part() { let v = number(); while (!bad && next() === "%" && (at + 1 === t.length || "+-*/)^".indexOf(t.charAt(at + 1)) >= 0)) { at++; v = v / 100; } return v; }
    function power() { const v = part(); if (!bad && next() === "^") { at++; return Math.pow(v, power()); } return v; }
    function times() {
        let v = power();
        while (!bad && "*/%".indexOf(next()) >= 0 && next() !== "") { const op = next(); at++; const w = power(); v = op === "*" ? v * w : op === "/" ? v / w : v % w; }
        return v;
    }
    function plus() {
        let v = times();
        while (!bad && (next() === "+" || next() === "-")) { const op = next(); at++; const w = times(); v = op === "+" ? v + w : v - w; }
        return v;
    }
    const v = plus();
    if (bad || at < t.length || typeof v !== "number" || !isFinite(v)) return "";
    return Math.abs(v) >= 1e15 ? String(v) : String(Number(v.toFixed(8)));
}

const INSTALL = ["install", "get", "download", "store"], REMOVE = ["remove", "uninstall", "delete"];
// Everything a search finds, in this order: apps, contacts, settings, menu entries, files, sums and units, the web.
// from: { apps, contacts, settings, actions, files, spot }   spot: SpotlightHelpers.js, the desktop's units and times
function found(typed, from) {
    const q = String(typed || "").replace(/[\u0000-\u001f]/g, " ").trim().slice(0, 200), ql = q.toLowerCase(), rows = [];
    if (q === "") return rows;
    const add = (head, list) => { if (list.length > 0) { rows.push({ head: head }); for (const r of list) rows.push(r); } };
    const apps = best(from.apps || [], 6, a => fit(a.name, a.more || "", ql));
    add("Apps", apps.map(a => ({ key: "app-" + a.id, kind: "app", title: a.name, sub: a.more || "", app: a.app })));
    add("Contacts", (from.contacts || []).slice(0, 4).map(c => ({ key: "person-" + c.id, kind: "person", title: c.name, sub: c.sub || "", letter: c.letter || "", id: c.id })));
    const settings = best(from.settings || [], 5, s => fit(s.title, s.sub, ql));
    add("Settings", settings.map(s => ({ key: "set-" + s.id, kind: "set", title: s.title, sub: s.sub, glyph: s.icon, id: s.id })));
    // As on the desktop: things to install are found when asked for, or when no app here has that name; removing only when asked for
    const words = wordsOf(ql), installing = words.some(w => INSTALL.indexOf(w) >= 0), removing = words.some(w => REMOVE.indexOf(w) >= 0);
    const bare = words.filter(w => INSTALL.indexOf(w) < 0).join(" ");
    const here = id => settings.some(s => s.id === id);
    const actions = best(from.actions || [], 8, a => {
        if (a.act.kind === "open" && a.act.to === "remove" && !removing) return 0;
        // The same page is there already, as a setting
        if ((a.act.kind === "page" || a.act.kind === "open") && here(a.act.to)) return 0;
        if (a.act.kind !== "get") return Math.max(fit(a.label, a.words, ql), score(a.path, ql, false) * 0.4);
        if (installing) return bare === "" ? 30 : Math.max(fit(a.label, a.words, bare), score(a.path, bare, false) * 0.4);
        return apps.length === 0 && ql.length > 1 && score(a.label, ql, false) >= 60 ? 60 : 0;
    });
    add("Menu", actions.map(a => ({ key: "do-" + a.id, kind: "act", title: a.label, sub: a.path, glyph: a.icon, act: a.act })));
    add("Files", (from.files || []).slice(0, 5).map((f, i) => ({ key: "file-" + i, kind: "file", title: f.name, sub: f.where || "", glyph: f.folder ? "folder" : "file", path: f.path, folder: f.folder === true })));
    const spot = from.spot, made = sum(q);
    let answer = made !== "" ? { value: made, sub: q.replace(/^=/, "").trim() } : null;
    if (!answer && spot) { const u = spot.convertUnit(q); if (u) answer = { value: u.value, sub: u.summary }; }
    if (!answer && spot) { const w = spot.worldTime(q); if (w) answer = { value: w.value, sub: w.summary }; }
    if (answer) add("Answer", [{ key: "answer", kind: "answer", title: answer.value, sub: answer.sub + ". Tap to copy", glyph: "copy", value: answer.value }]);
    const url = spot ? spot.detectUrl(q) : null;
    const web = [];
    if (url) web.push({ key: "url", kind: "url", title: "Open " + url.display, sub: url.url, glyph: "globe", url: url.url });
    web.push({ key: "web", kind: "web", title: "Search the web", sub: q, glyph: "search", words: q });
    add("Web", web);
    rows.push({ key: "ask", kind: "ask", title: "Ask the assistant", sub: q, glyph: "mic", words: q });
    return rows;
}
function first(rows) { return rows.find(r => !r.head) || null; }

// 12 MB, 1.3 GB
function size(bytes) {
    const b = Number(bytes) || 0;
    return b >= 1e9 ? (b / 1e9).toFixed(1) + " GB" : b >= 1e6 ? Math.round(b / 1e6) + " MB" : Math.max(1, Math.round(b / 1e3)) + " kB";
}
