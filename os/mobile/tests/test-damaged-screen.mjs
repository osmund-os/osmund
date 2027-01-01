#!/usr/bin/env node
// SPDX-License-Identifier: MIT
// A phone screen that is broken in part: everything the phone shows is inside the good part, in all three styles,
// during a pretend call, with the keyboard open and when locked. With a real finger, in a compositor nobody sees.
//   test-damaged-screen.mjs [osmund-shell binary]     SWAY=path  PICTURES=folder  ONLY=osmund/bottom
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import fs from "node:fs";
import { fileURLToPath } from "node:url";
import { H, Phone, W, sleep, which } from "./lib/phone-rig.mjs";

const AREAS = {
  bottom: { zones: [[0, 520, 480, 520]], good: [0, 0, 480, 520] },
  top: { zones: [[0, 0, 480, 520]], good: [0, 520, 480, 520] },
  left: { zones: [[0, 0, 80, 1040]], good: [80, 0, 400, 1040] },
  spot: { zones: [[230, 510, 20, 20]], good: [0, 0, 480, 1040] },
  line: { zones: [[0, 210, 480, 8]], good: [0, 0, 480, 1040], line: [210, 218] },
};
const file = (zones, more = {}) => JSON.stringify({ schema_version: "1.0.0", displays: [{ output: "DSI-1", enabled: true, insets: {}, dead_zones: zones.map(([x, y, width, height]) => ({ x, y, width, height })), ...more }] });
const inside = (r, [x, y, w, h]) => r.x >= x && r.y >= y && r.x + r.w <= x + w && r.y + r.h <= y + h;
const LISTS = ["settings", "apps", "assistant", "about", "clock", "files", "tailscale"];
const STYLES = ["osmund", "ios", "android"];

// Every window, and every button on it
function check(p, what, area) {
  const { surfaces, nodes } = p.tree();
  const bad = [];
  // The black windows are named by what is in them, or fill just what isn't good
  const black = r => nodes.some(n => n.id.startsWith("dead-zone-") && n.x === r.x && n.y === r.y && n.w === r.w && n.h === r.h);
  for (const s of surfaces) if (!inside(s, area.good) && !black(s)) bad.push(["window", s]);
  // Lists scroll: what is outside their window can't be seen or pressed there
  const page = surfaces.filter(s => !black(s));
  for (const n of nodes) if (n.press && !n.id.startsWith("dead-zone-") && !inside(n, area.good) && !(LISTS.includes(what) && page.some(s => n.x >= s.x && n.x + n.w <= s.x + s.w && s.h > 200 && n.y > s.y))) bad.push(["button " + n.id + " " + n.name, n]);
  if (area.line && !LISTS.includes(what)) for (const n of nodes) if (n.press && !n.big && n.y < area.line[1] && n.y + n.h > area.line[0]) bad.push(["on the line: " + n.id + " " + n.name, n]);
  assert.deepEqual(bad.map(([w, r]) => `${w} ${r.x},${r.y} ${r.w}x${r.h}`), [], what);
  return nodes;
}
const must = (nodes, area, ...ids) => {
  for (const id of ids) {
    const n = nodes.find(n => n.id === id);
    assert.ok(n, id + " is there");
    assert.ok(inside(n, area.good), id + " is in the good part");
    assert.ok(n.w >= 48 && n.h >= 48, `${id} is big enough for a finger: ${n.w}x${n.h}`);
    if (area.line) assert.ok(n.y >= area.line[1] || n.y + n.h <= area.line[0], id + " is clear of the line");
  }
};

async function places(shell, sway, style, name) {
  const area = AREAS[name];
  const p = await Phone.start(shell, sway, { style, safe: file(area.zones) });
  const picture = what => { if (process.env.PICTURES) p.picture(`${process.env.PICTURES}/${style}-${name}-${what}.png`); };
  const look = async (what, wait = 350) => { await sleep(wait); picture(what); return check(p, what, area); };
  try {
    p.tools();
    await look("home");
    for (const panel of ["shade", "settings", "apps", "recents", "dialer", "messages", "contacts", "clock", "files", "about", "assistant", "tailscale", "camera"]) { p.call("go", panel); await look(panel); }
    p.call("go", "");
    for (const l of ["power", "volume", "volumes", "hud", "assist", "sign"]) { p.call("look", l); await look(l); p.call("look", "none"); }
    // The assistant using an app: Stop and the way to take over are as tall as the bar they are in
    for (const l of ["using", "yours"]) {
      p.call("look", l);
      await look(l, 600);
      const two = JSON.parse(p.call("presses"));
      assert.equal(two.length, 2);
      for (const n of two) {
        assert.ok(inside(n, area.good) && n.w >= 60 && n.h >= 44, `${l}: ${JSON.stringify(n)}`);
        if (area.line) assert.ok(n.y >= area.line[1] || n.y + n.h <= area.line[0], "clear of the line: " + JSON.stringify(n));
      }
      p.call("look", "none");
    }
    p.ringing(); must(await look("ringing"), area, "call-answer", "call-decline", "call-silence");
    p.talking(); must(await look("call"), area, "call-end", "call-mute", "call-keypad");
    p.press("call-keypad"); must(await look("call-keypad"), area, "call-end", "key-5", "key-#");
    p.telephone(null);
    await sleep(2200);
    // An app gets the good part and no more, and less with the keyboard open
    await p.openApp();
    const [app] = await p.apps();
    assert.ok(inside(app, area.good) && app.h > 300, "the app: " + JSON.stringify(app));
    p.call("look", "keys");
    await look("keyboard", 600);
    assert.equal(p.call("keysCut"), "0", "every row of keys is there");
    const [less] = await p.apps();
    assert.ok(inside(less, area.good) && less.h < app.h && less.h > 120, "the app over the keyboard: " + JSON.stringify(less));
    p.talking(); must(await look("call-over-keyboard"), area, "call-end");
    p.telephone(null);
    await sleep(2200);
    p.call("look", "none");
    p.call("look", "lock");
    await look("locked");
    p.call("look", "pin"); must(await look("pin"), area, "pin-key-1", "pin-key-OK", "pin-key-Del");
    p.ringing(); must(await look("locked-ringing"), area, "call-answer", "call-decline");
    // Really answered by a finger where it is drawn
    const b = p.tree().nodes.find(n => n.id === "call-answer");
    await p.finger.tap(b.x + b.w / 2, b.y + b.h / 2);
    await p.until(() => p.asked().includes('"accept"'), "Answer answers");
    p.telephone(null);
    // A tap in the black part does nothing
    if (name === "bottom") { const was = p.call("at"); await p.finger.tap(240, 900); await sleep(150); assert.equal(p.call("at"), was); }
    assert.equal(p.outside(area.good), 0, "the bad part is black");
  } finally { p.stop(); }
}

async function marking(shell, sway) {
  const p = await Phone.start(shell, sway, {});
  const press = async id => { const n = p.tree().nodes.find(n => n.id === id); assert.ok(n, id + " is there"); await p.finger.tap(n.x + n.w / 2, n.y + n.h / 2); await sleep(150); };
  const kept = () => { try { return JSON.parse(fs.readFileSync(p.safeFile, "utf8")).displays[0]; } catch { return null; } };
  const good = () => p.call("good");
  const picture = what => { if (process.env.PICTURES) p.picture(`${process.env.PICTURES}/marking-${what}.png`); };
  const buttons = (name, extra = {}) => p.write("buttons.json", { seq: Date.now(), screen_off: false, event: "answer", name, ...extra });
  try {
    p.tools();
    // ---- Painting with a finger: the bottom third
    p.call("mark");
    await sleep(400);
    picture("start");
    for (let y = 725; y < 1040; y += 45) await p.finger.swipe(5, y, 475, y);
    await sleep(200);
    picture("painted");
    await press("damage-try");
    assert.equal(good(), "0,0,480,700", "what was painted is tried");
    assert.equal(kept(), null, "and not kept yet");
    picture("ask");
    assert.ok(JSON.parse(fs.readFileSync(p.dir + "/ask.json", "utf8")).until > Date.now(), "the side buttons are asked for");
    await press("damage-yes");
    await p.until(() => kept() && kept().enabled === true, "the file has it");
    assert.equal(good(), "0,0,480,700");
    assert.equal(JSON.parse(fs.readFileSync(p.dir + "/ask.json", "utf8")).until, 0, "the power button has its own job back");
    // ---- Controls go where the good part is, and Undo and Clear work
    p.call("mark");
    await sleep(300);
    await press("damage-clear");
    await press("damage-top");
    picture("top-half");
    assert.ok(p.tree().nodes.find(n => n.id === "damage-try").y >= 520, "the controls moved to the lower half");
    await press("damage-undo");
    assert.ok(p.tree().nodes.find(n => n.id === "damage-try").y < 200, "and back");
    await press("damage-colour-white");
    picture("white");
    // ---- A line, to the point; the volume button tries, the power button takes back
    await press("tool-line");
    await p.finger.tap(240, 640);
    await sleep(150);
    await press("damage-line-up");
    picture("line");
    buttons("up");
    await p.until(() => p.call("asking") === "true", "volume up tries it");
    buttons("power");
    await p.until(() => p.call("asking") === "false", "the power button takes it back");
    assert.equal(good(), "0,0,480,700");
    assert.equal(kept().dead_zones.length, 1);
    p.call("mark");
    await sleep(300);
    await press("damage-clear");
    await press("tool-line");
    await p.finger.tap(240, 640);
    await sleep(150);
    await press("damage-line-up");
    buttons("up");
    await p.until(() => p.call("asking") === "true", "volume up tries it");
    buttons("down");
    await p.until(() => p.call("asking") === "false", "either volume button keeps it");
    await p.until(() => kept().dead_zones[0].height === 8, "the file has it");
    assert.deepEqual(kept().dead_zones, [{ x: 0, y: 635, width: 480, height: 8 }]);
    // ---- Too little left is not even tried
    p.call("mark");
    await sleep(300);
    await press("tool-brush");
    await press("damage-clear");
    await press("damage-top");
    for (const y of [935, 985, 1030]) await p.finger.swipe(5, y, 475, y);
    await sleep(200);
    picture("too-little");
    assert.equal(p.call("usable"), "false");
    buttons("up");
    await sleep(300);
    assert.equal(p.call("asking"), "false");
    buttons("power");
    await sleep(200);
    // ---- Nobody says yes: after 15 seconds it is as it was
    p.call("mark");
    await sleep(300);
    await press("damage-clear");
    await press("tool-brush");
    await press("damage-onehand");
    const from = Date.now();
    await press("damage-try");
    assert.equal(good(), "0,520,480,520");
    await sleep(13000 - (Date.now() - from));
    assert.equal(good(), "0,520,480,520", "still there after 13 seconds");
    await p.until(() => p.call("asking") === "false", "it ends", 5000);
    assert.ok(Date.now() - from < 17000);
    assert.equal(good(), "0,0,480,1040");
    assert.equal(kept().dead_zones[0].y, 635, "the file never knew");
    // ---- One press, even while locked, with the side button; and the area is remembered
    p.call("look", "lock");
    fs.writeFileSync(p.safeFile, file([[0, 520, 480, 520]], { enabled: false }));
    await p.until(() => p.call("saved") === "1 false", "the file is read again");
    const half = () => p.write("buttons.json", { seq: Date.now(), screen_off: false, event: "action", name: "half" });
    half();
    await p.until(() => good() === "0,0,480,520", "the button turns it on");
    assert.equal(p.call("at"), "locked");
    await p.until(() => kept().enabled === true, "and it is kept");
    await sleep(30);
    half();
    await p.until(() => good() === "0,0,480,1040", "and off");
    await p.until(() => kept().enabled === false, "that too");
    assert.equal(kept().dead_zones.length, 1, "the area is remembered");
  } finally { p.stop(); }
}

// A file that can't be used is the whole screen, and the switch still works
async function broken(shell, sway) {
  const files = ["{", "[]", "null", '{"displays":7}', '{"displays":[null]}', '{"displays":[{"dead_zones":"x","insets":4}]}',
    '{"displays":[{"insets":{"top":-5,"left":"9","bottom":1e99},"dead_zones":[{"x":"a"},null,7]}]}', file([[0, 0, 480, 1040]]), file([[0, 0, 480, 400], [0, 640, 480, 400]])];
  await Promise.all([0, 1, 2].map(async k => {
    for (const text of files.filter((f, i) => i % 3 === k)) {
      const p = await Phone.start(shell, sway, { safe: text });
      try {
        assert.equal(p.call("good"), "0,0,480,1040", text);
        if (text === "{") { p.call("flip"); assert.equal(p.call("good"), "0,0,480,520", "nothing marked: the top half"); }
      } finally { p.stop(); }
    }
  }));
}

const shell = process.argv[2] || which("osmund-shell"), sway = process.env.SWAY || which("sway");
if (!shell || !sway || !which("grim") || !which("foot")) {
  console.log("SKIP: the damaged screen needs sway, grim, foot and osmund-shell");
} else if (process.env.PART) {
  const [style, name] = process.env.PART.split("/");
  await (style === "marking" ? marking(shell, sway) : style === "broken" ? broken(shell, sway) : places(shell, sway, style, name));
  console.log("OK: " + process.env.PART);
} else {
  const parts = ["marking/", "broken/", ...STYLES.flatMap(s => Object.keys(AREAS).map(a => s + "/" + a))].filter(p => !process.env.ONLY || p.startsWith(process.env.ONLY));
  let failed = 0;
  // Each has its own compositor and home, so a few run side by side
  const up = new Set();
  for (const how of ["SIGTERM", "SIGINT"]) process.once(how, () => { for (const c of up) c.kill("SIGTERM"); process.exit(1); });
  const one = async () => {
    for (let part; (part = parts.shift());) {
      const code = await new Promise(done => { const c = spawn(process.execPath, [fileURLToPath(import.meta.url), shell], { env: { ...process.env, SWAY: sway, PART: part }, stdio: "inherit" }); up.add(c); c.on("exit", n => { up.delete(c); done(n); }); });
      if (code !== 0) { failed++; console.log("FAIL: " + part); }
    }
  };
  await Promise.all([one(), one(), one(), one(), one(), one()]);
  process.exit(failed ? 1 : 0);
}
