#!/usr/bin/env node
// SPDX-License-Identifier: MIT
// The phone's menu is the desktop's menu: same file, sections, names and order. Each entry opens something that is
// there, each one left out is written down with why, and a search answers in the right order.
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../../..");
const read = f => fs.readFileSync(path.join(repo, f), "utf8");
const load = (f, names) => new Function(read(f).replace(".pragma library", "") + `\nreturn { ${names} };`)();
const Menu = load("core/ui/quickshell/panels/PhoneMenu.js", "act, shape, actions, score, sum, found, first, size, PAGES, OPENS, DOES, SECTIONS");
const Spot = load("core/ui/quickshell/overlays/SpotlightHelpers.js", "convertUnit, worldTime, detectUrl");
const data = JSON.parse(read("os/linux/overlay/usr/share/obuntu/menu/obuntu-menu.json"));
const all = { ai: true, install: true, appsettings: true, tasks: true };
const tree = Menu.shape(data.menus, all), today = Menu.shape(data.menus, {});

// ---- The same sections, names and order
const labels = m => m.items.map(i => i.label);
assert.deepEqual(today.root.rows.map(r => r.label), labels(data.menus.root).filter(l => today.root.rows.some(r => r.label === l)));
assert.deepEqual(today.root.rows.map(r => r.label), ["Apps", "Connect", "Look & feel", "AI & voice", "Capture", "Devices", "Privacy & security", "System", "Help"]);
for (const [id, m] of Object.entries(tree)) {
  assert.ok(m.rows.length > 0 && m.title, id);
  const order = data.menus[id].items.map(i => i.id), own = m.rows.map(r => order.indexOf(r.id)).filter(n => n >= 0);
  assert.deepEqual(own, [...own].sort((a, b) => a - b), `${id} keeps the desktop's order`);
  for (const r of m.rows) assert.ok(r.go ? tree[r.go] : r.act, `${id}/${r.id} leads somewhere`);
}
assert.ok(!JSON.stringify(today).includes('"ai_threads"') && JSON.stringify(tree).includes('"ai_threads"'), "pages still being built show once they are there");

// ---- Every entry for a phone opens something real
const session = read("core/ui/quickshell/phone-session.qml"), settings = read("core/ui/quickshell/panels/PhoneSettings.qml");
const glyphs = read("core/ui/quickshell/controls/Glyph.qml"), goods = read("os/mobile/rootfs-overlay/usr/share/osmund/mobile/get-apps").split("\n").filter(l => /^[a-z0-9]/.test(l)).map(l => l.split("|"));
const acts = Menu.actions(tree), gets = new Set(), left = [];
for (const [menu, m] of Object.entries(data.menus)) for (const it of [...m.items, ...(m.phone_items || [])]) {
  if (it.phone === undefined) { if (!it.submenu) left.push(it.id); continue; }
  const a = Menu.act(it.phone);
  assert.ok(a, `${menu}/${it.id}: ${it.phone} means nothing to a phone`);
  assert.ok((it.phone_label || it.label).length <= 52, it.id);
  if (!/^install\.mac|^remove\.mac/.test(menu)) assert.ok(acts.some(x => x.id === it.id), `${menu}/${it.id} can be reached`);
  if (a.kind === "page") assert.ok(settings.includes(`settings.page === "${a.to}"`), `Settings has ${a.to}`);
  if (a.kind === "get") gets.add(a.to);
  if (!it.phone_needs) if ((a.kind === "open" && !["apps", "shade", "clock", "about", "assistant", "camera", "tailscale"].includes(a.to)) || a.kind === "do") assert.ok(session.includes(`"${a.to}"`), `the session knows ${it.phone}`);
}
for (const name of [...Object.values(Menu.PAGES), ...Object.values(Menu.OPENS), ...Object.values(Menu.DOES), ...Object.values(Menu.SECTIONS), "rows", "download", "globe", "file", "folder", "copy"]) assert.ok(new RegExp(`^ +"?${name}"?: "M`, "m").test(glyphs), `there is a picture called ${name}`);
assert.deepEqual([...gets].sort(), goods.map(g => g[0]).sort(), "what the menu installs is what get-apps knows");
for (const g of goods) { assert.equal(g.length, 6, g.join("|")); assert.ok(["apt", "flatpak", "cli", "web", "own"].includes(g[1]), g[0]); assert.ok(g[1] !== "web" || g[2].startsWith("https://"), g[0]); }
const clis = read("os/mobile/rootfs-overlay/usr/lib/osmund/ai-clis");
for (const g of goods.filter(g => g[1] === "cli")) assert.ok(clis.includes(`    "${g[2]}": {`), `ai-clis knows ${g[2]}`);

// ---- What was left out is written down, with why
const doc = read("os/mobile/docs/MENU.md"), known = new Set([...doc.slice(doc.indexOf("## Left out")).matchAll(/`([a-z0-9_]+)`/g)].map(m => m[1]));
assert.deepEqual(left.filter(id => !known.has(id)), [], "entries left out and not in MENU.md");
assert.deepEqual([...known].filter(id => !left.includes(id)), [], "MENU.md says these are left out, and they aren't");

// ---- Sums
for (const [t, v] of Object.entries({ "2+2": "4", "= 240 * 1.2": "288", "2^3^2": "512", "-2^2": "-4", "(1+2)*3": "9", "50%": "0.5", "200*15%": "30", "7%4": "3", "0.1+0.2": "0.3", "1,000+1": "1001", "6÷4×2": "3", "10/4": "2.5", "-3+5": "2", "2*-3": "-6" })) assert.equal(Menu.sum(t), v, t);
for (const t of ["", "5", "1/0", "2+", "((", ")(", "1..2+1", "2+2)", "a+b", "+", "--", "07700 900123", "07700-", "(".repeat(100) + "1+1", "1.2.3", "%", "alert(1)"]) assert.equal(Menu.sum(t), "", t);

// ---- A search, in order
const from = { apps: [{ id: "signal", name: "Signal", more: "Messages" }, { id: "firefox", name: "Firefox", more: "Web browser" }, { id: "camera", name: "Camera", more: "" }], contacts: [], files: [], actions: Menu.actions(today), spot: Spot,
  settings: [{ id: "wifi", title: "Wi-Fi & Hotspot", sub: "Home", icon: "wifi" }, { id: "display", title: "Display & Style", sub: "Dark", icon: "sun" }, { id: "sounds", title: "Sounds", sub: "Ringer", icon: "sound" }, { id: "about", title: "About This Phone", sub: "", icon: "info" }] };
const ask = (q, more = {}) => Menu.found(q, { ...from, ...more }), heads = rows => rows.filter(r => r.head).map(r => r.head), named = (rows, kind) => rows.filter(r => r.kind === kind).map(r => r.title);
assert.deepEqual(heads(ask("s", { contacts: [{ id: 1, name: "Sam" }], files: [{ name: "song.mp3", path: "/h/song.mp3" }] })), ["Apps", "Contacts", "Settings", "Menu", "Files", "Web"]);
assert.deepEqual(heads(ask("5 km in miles")).slice(-2), ["Answer", "Web"]);
assert.deepEqual(ask("2+2").filter(r => !r.head).map(r => r.kind), ["answer", "web", "ask"]);
assert.equal(Menu.first(ask("camera")).title, "Camera");
assert.ok(named(ask("camera"), "act").includes("Camera, microphone & location switches"));
assert.deepEqual(named(ask("wi-fi"), "act").filter(t => t.startsWith("Wi-Fi & ")), [], "a page is there once, as its setting");
assert.ok(named(ask("brave"), "act").includes("Brave"), "an app that isn't here can be installed");
assert.ok(!named(ask("firefox"), "act").includes("Firefox") && named(ask("install firefox"), "act").includes("Firefox"), "one that is here only when asked for");
assert.ok(!named(ask("app"), "act").includes("Remove an app") && named(ask("remove app"), "act").includes("Remove an app"));
assert.ok(ask("install").some(r => r.kind === "act" && r.act.kind === "get"));
assert.ok(named(ask("dark"), "act").length + named(ask("dark"), "set").length > 0);
assert.ok(named(ask("broken screen"), "act").includes("Damaged screen"));
assert.equal(ask("osmund.uk").find(r => r.kind === "url").url, "https://osmund.uk");
// Odd input
for (const q of ["", "   ", "\u0000\n", "(", "[a-z", "\\", "*", "$(reboot)", "; rm", "<b>x", "'\"`", "😀", "א", "x".repeat(5000), "/", "=", "?", "constructor", "__proto__"]) {
  const r = ask(q);
  assert.ok(q.trim().replace(/\u0000/g, "") === "" ? r.length === 0 : r.at(-1).kind === "ask", JSON.stringify(q.slice(0, 20)));
  assert.ok(r.every(x => x.head || (x.key && typeof x.title === "string")));
  assert.equal(new Set(r.filter(x => x.key).map(x => x.key)).size, r.filter(x => x.key).length);
}
for (const bad of [undefined, null, {}, { root: {} }, { root: { items: [null, {}, { label: "x", submenu: "root" }, { label: "y", phone: "do:format" }, { label: "z", phone: "web:javascript:x" }] } }]) assert.deepEqual(Menu.shape(bad, all), {});
assert.deepEqual([Menu.size(0), Menu.size(5e6), Menu.size(1.26e9)], ["1 kB", "5 MB", "1.3 GB"]);
console.log(`phone menu: ok (${acts.length} entries, ${left.length} left out)`);
