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
const LISTS = ["menu", "settings", "apps", "assistant", "about", "clock", "files", "tailscale", "notes", "calendar", "photos", "weather"];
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

// A busy machine takes longer to get there. What counts is where it ends up, and that it stays wrong fails all the same
async function settled(test, ms = 8000) {
  for (const end = Date.now() + ms; ; await sleep(250)) try { return await test(); } catch (e) { if (Date.now() > end) throw e; }
}

async function places(shell, sway, style, name) {
  const area = AREAS[name];
  const p = await Phone.start(shell, sway, { style, safe: file(area.zones) });
  const picture = what => { if (process.env.PICTURES) p.picture(`${process.env.PICTURES}/${style}-${name}-${what}.png`); };
  const look = async (what, wait = 350, ...ids) => {
    await sleep(wait);
    const nodes = await settled(() => { const n = check(p, what, area); must(n, area, ...ids); return n; });
    picture(what);
    return nodes;
  };
  // The assistant is told where our own windows lie over an app: each of these is where one really is
  const covered = what => {
    const told = JSON.parse(p.call("covers")).filter(r => !area.zones.some(z => r.join() === z.join()));
    const { surfaces } = p.tree();
    assert.ok(told.length > 0 && told.some(([x, y, w, h]) => surfaces.some(s => s.w > 40 && s.h > 40 && s.h < 900 && Math.abs(s.y - y) < 3 && Math.abs(s.h - h) < 3 && s.x >= x - 1 && s.x + s.w <= x + w + 1)),
      `${what}: told ${JSON.stringify(told)}, there are ${JSON.stringify(surfaces)}`);
  };
  try {
    p.tools();
    await look("home");
    for (const panel of ["menu", "shade", "settings", "apps", "recents", "dialer", "messages", "contacts", "clock", "files", "about", "assistant", "tailscale", "camera", "calculator", "notes", "calendar", "photos", "weather"]) { p.call("go", panel); await look(panel); }
    p.call("go", "");
    for (const l of ["power", "volume", "volumes", "hud", "assist", "sign"]) { p.call("look", l); await look(l); if (["volume", "hud"].includes(l)) covered(l); p.call("look", "none"); }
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
    p.ringing(); await look("ringing", 350, "call-answer", "call-decline", "call-silence");
    p.talking(); await look("call", 350, "call-end", "call-mute", "call-keypad");
    p.press("call-keypad"); await look("call-keypad", 350, "call-end", "key-5", "key-#");
    p.telephone(null);
    await sleep(2200);
    // An app gets the good part and no more, and less with the keyboard open
    await p.openApp();
    const app = await settled(async () => { const [a] = await p.apps(); assert.ok(inside(a, area.good) && a.h > area.good[3] - 150, "the app: " + JSON.stringify(a)); return a; });
    p.call("look", "keys");
    await look("keyboard", 600);
    covered("keyboard");
    await settled(() => assert.equal(p.call("keysCut"), "0", "every row of keys is there"));
    await settled(async () => { const [less] = await p.apps(); assert.ok(inside(less, area.good) && less.h < app.h && less.h > 120, `the app over the keyboard: ${JSON.stringify(less)}, before ${app.h}`); });
    p.talking(); await look("call-over-keyboard", 350, "call-end");
    p.telephone(null);
    await sleep(2200);
    p.call("look", "none");
    p.call("look", "lock");
    await look("locked");
    p.call("look", "pin"); await look("pin", 350, "pin-key-1", "pin-key-OK", "pin-key-Del");
    p.ringing(); await look("locked-ringing", 350, "call-answer", "call-decline");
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

// Only what is marked is lost: a patch in the middle is black and takes no tap, and the rest of the screen is in use.
// What has to be reached, a call or the PIN, still keeps to the good part
const show = async (p, how, id) => { await how(); await p.until(() => p.tree().nodes.some(n => n.id === id), id + " shows"); await sleep(400); };
// And one right where the buttons are: then they all go elsewhere
async function patchBelow(shell, sway) {
  const at = [180, 760, 120, 120], calm = { good: [0, 0, 480, 760] };
  const p = await Phone.start(shell, sway, { style: "osmund", safe: file([at]) });
  const moved = what => assert.equal(p.call("good"), calm.good.join(","), what + " goes elsewhere");
  try {
    p.tools();
    await p.openApp();
    await sleep(500);
    await settled(() => assert.equal(p.call("good"), "0,0,480,1040", "an app has the whole screen"));
    p.call("look", "keys"); await sleep(700); moved("the keyboard"); p.call("look", "none");
    await show(p, () => p.ringing(), "call-answer"); must(p.tree().nodes, calm, "call-answer", "call-decline");
    await show(p, () => p.talking(), "call-end"); must(p.tree().nodes, calm, "call-end", "call-mute", "call-keypad");
    p.telephone(null);
    await sleep(2200);
    await show(p, () => { p.call("look", "lock"); p.call("look", "pin"); }, "pin-key-5"); must(p.tree().nodes, calm, "pin-key-1", "pin-key-5", "pin-key-OK");
  } finally { p.stop(); }
}
async function patched(shell, sway, style) {
  const at = [180, 400, 120, 120], calm = { good: [0, 520, 480, 520] }, whole = "0,0,480,1040";
  const p = await Phone.start(shell, sway, { style, safe: file([at]) });
  const over = n => n.x < at[0] + at[2] && n.x + n.w > at[0] && n.y < at[1] + at[3] && n.y + n.h > at[1];
  const look = async (what, wait = 400) => { await sleep(wait); if (process.env.PICTURES) p.picture(`${process.env.PICTURES}/${style}-patch-${what}.png`); return p.tree().nodes; };
  try {
    p.tools();
    // Home has the whole screen too, and none of its tiles lies on the patch
    await settled(() => {
      assert.equal(p.call("good"), whole, "home has the whole screen");
      const tiles = p.tree().nodes.filter(n => /^home-(app|widget|folder|dock|search)/.test(n.id) && n.x >= 0 && n.x < 480);
      assert.ok(tiles.length >= 6, "home shows its tiles: " + tiles.length);
      if (style === "osmund") assert.ok(tiles.some(n => n.id === "home-widget-bigclock"), "the clock is on the first page");
      assert.deepEqual(tiles.filter(over).map(n => `${n.id} ${n.x},${n.y} ${n.w}x${n.h}`), [], "home");
    });
    if (process.env.PICTURES) p.picture(`${process.env.PICTURES}/${style}-patch-home.png`);
    for (const panel of ["settings", "apps", "recents", "messages", "contacts", "clock", "files", "about", "tailscale"]) {
      p.call("go", panel);
      const nodes = await look(panel);
      assert.equal(p.call("good"), whole, panel + " has the whole screen");
      assert.ok(nodes.some(n => n.id === "dead-patch-patch" && n.x === at[0] && n.y === at[1] && n.w === at[2] && n.h === at[3]), panel + ": the patch is there");
      // Lists scroll; anything that stays put has to be clear of it
      if (!LISTS.includes(panel) && panel !== "messages" && panel !== "contacts" && panel !== "recents") assert.deepEqual(nodes.filter(n => n.press && !n.big && !n.id.startsWith("dead-") && over(n)).map(n => n.id + " " + n.name), [], panel);
    }
    for (const panel of ["shade", "dialer", "camera", "assistant"]) { p.call("go", panel); await look(panel); assert.equal(p.call("good"), calm.good.join(","), panel + " has a button everywhere"); }
    p.call("go", "settings");
    await look("settings-again");
    assert.equal(p.lit(at), 0, "the patch is black");
    const was = p.call("at");
    await p.finger.tap(240, 460);
    await sleep(200);
    assert.equal(p.call("at"), was, "a tap on it does nothing");
    p.call("go", "");
    await p.openApp();
    await sleep(500);
    await settled(() => assert.equal(p.call("good"), whole, "an app has the whole screen"));
    const [app] = await p.apps();
    assert.ok(app.h > 850, "the app: " + JSON.stringify(app));
    // Nowhere near their buttons, so nothing is given up
    const clear = { good: [0, 0, 480, 1040], line: [at[1], at[1] + at[3]] };
    const keepsAll = what => assert.equal(p.call("good"), whole, what + " keeps the whole screen");
    await show(p, () => p.ringing(), "call-answer"); must(await look("ringing"), clear, "call-answer", "call-decline"); keepsAll("a ringing call");
    await show(p, () => p.talking(), "call-end"); must(await look("call"), clear, "call-end", "call-mute", "call-keypad"); keepsAll("a call");
    p.telephone(null);
    await sleep(2200);
    p.call("look", "keys"); await look("keyboard", 700); keepsAll("the keyboard");
    p.call("look", "none");
    await show(p, () => { p.call("look", "lock"); p.call("look", "pin"); }, "pin-key-5"); await look("pin");
    must(p.tree().nodes, calm, "pin-key-1", "pin-key-5", "pin-key-OK");
  } finally { p.stop(); }
}

// A small dead spot right where a button is: on a call, the PIN pad, the emergency page and an alarm it goes elsewhere.
// First to see where the button is, then again with the spot there. No number is ever pressed, and the telephone is a
// stand-in anyway
const BUTTONS = {
  "call-decline": p => p.ringing(),
  "call-answer": p => p.ringing(),
  "call-end": p => p.talking(),
  "pin-key-5": p => { p.call("look", "lock"); p.call("look", "pin"); },
  "lock-emergency": p => BUTTONS["pin-key-5"](p),
  "emergency-999": async p => { await show(p, () => BUTTONS["lock-emergency"](p), "lock-emergency"); p.press("lock-emergency"); },
  "emergency-112": p => BUTTONS["emergency-999"](p),
  "slide-stop": p => p.write("clock.json", { offset: 0, city: "", alarms: [], next: null, timers: [], stopwatch: {}, cities: [], sounds: [], missed: [], rings: [{ kind: "alarm", id: 1, label: "", time: "07:00", snooze: 10, quiet: false }] }),
};
async function underButton(shell, sway, id) {
  const find = async zones => {
    const p = await Phone.start(shell, sway, { style: "osmund", safe: file(zones) });
    try {
      p.tools();
      await show(p, () => BUTTONS[id](p), id);
      if (process.env.PICTURES) p.picture(`${process.env.PICTURES}/spot-${id}-${zones.length}.png`);
      assert.equal(/"999"|"112"/.test(p.asked()), false, "nothing was dialled");
      return p.tree().nodes.find(n => n.id === id);
    } finally { p.stop(); }
  };
  const was = await find([]), [x, y, w, h] = [Math.round(was.x + was.w / 2) - 20, Math.round(was.y + was.h / 2) - 20, 40, 40];
  const n = await find([[x, y, w, h]]);
  assert.ok(n.x >= x + w || n.x + n.w <= x || n.y >= y + h || n.y + n.h <= y, `${id} at ${n.x},${n.y} ${n.w}x${n.h} is clear of the spot at ${x},${y}`);
}

// A shape as a finger paints it, of many pieces: black in its own form, and no tap goes through anywhere on it
async function shape(shell, sway) {
  const steps = Array.from({ length: 14 }, (_, i) => [150 + 6 * i, 420 + 10 * i, 90, 10]);
  const p = await Phone.start(shell, sway, { safe: file(steps) });
  try {
    p.tools();
    p.call("go", "settings");
    const covers = await settled(() => {
      const c = p.tree().nodes.filter(n => n.id === "dead-zone-patch");
      assert.ok(c.length > 0 && c.length <= 8, "a few pieces take the taps: " + c.length);
      for (const [x, y, w, h] of steps) for (const [px, py] of [[x + 1, y + 1], [x + w - 2, y + h - 2], [x + w / 2, y + h / 2]])
        assert.ok(c.some(n => px >= n.x && px < n.x + n.w && py >= n.y && py < n.y + n.h), `${px},${py} takes no tap`);
      return c;
    });
    assert.ok(covers.every(n => n.w <= 110), "and no more than about its own width: " + covers.map(n => n.w));
    for (const s of steps) assert.equal(p.lit(s), 0, "black where it was painted");
    const was = p.call("at");
    for (const [x, y, w, h] of [steps[0], steps[6], steps[13]]) { await p.finger.tap(x + w / 2, y + h / 2); await sleep(120); assert.equal(p.call("at"), was, "a tap on it does nothing"); }
  } finally { p.stop(); }
}

// One dead pixel, an upright line and a fine stroke: put down with a finger, then to the point with the buttons
async function fine(shell, sway) {
  const p = await Phone.start(shell, sway, {});
  const press = async id => { const n = await settled(() => { const n = p.tree().nodes.find(n => n.id === id); assert.ok(n, id + " is there"); return n; }); await p.finger.tap(n.x + n.w / 2, n.y + n.h / 2); await sleep(120); };
  const zones = want => settled(() => assert.equal(p.call("zones"), want));
  const picture = what => { if (process.env.PICTURES) p.picture(`${process.env.PICTURES}/fine-${what}.png`); };
  try {
    p.tools();
    p.call("mark");
    await settled(() => assert.ok(p.tree().nodes.some(n => n.id === "tool-point")));
    await press("tool-point");
    await p.finger.tap(200, 700);
    await zones("196 696 8 8");
    await press("damage-line-right"); await press("damage-line-up"); await press("damage-line-up");
    await zones("197 694 8 8");
    for (let i = 0; i < 3; i++) await press("damage-line-thicker");
    await zones("200 697 2 2");
    picture("point");
    // Everything else stays: that is the point of it
    await press("damage-try");
    await p.until(() => p.call("asking") === "true", "it is tried");
    assert.equal(p.call("good"), "0,0,480,1040", "one dead pixel costs nothing");
    await settled(() => assert.ok(p.tree().nodes.some(n => n.id === "dead-patch-spot" && n.x === 200 && n.y === 697 && n.w === 2 && n.h === 2), "only that pixel is black"));
    await press("damage-no");
    p.call("mark");
    await settled(() => assert.ok(p.tree().nodes.some(n => n.id === "tool-line")));
    await press("tool-line");
    await press("direction-true");
    await p.finger.tap(300, 800);
    await press("damage-line-left");
    await zones("295 0 8 1040");
    picture("upright");
    await press("damage-undo"); await press("damage-undo");
    await zones("");
    await press("tool-brush");
    await press("size-4");
    await p.finger.swipe(100, 800, 220, 800);
    await settled(() => { const [x, y, w, h] = p.call("zones").split(" ").map(Number); assert.ok(y >= 796 && h <= 6 && w >= 116, "a fine stroke: " + p.call("zones")); });
    await press("damage-find");
    await sleep(900);
    picture("find");
    await press("damage-clear");
    await zones("");
  } finally { p.stop(); }
}

// osmund-wm makes the screen only the good part, here the lower half. Nothing may be taken off it again, and a patch in it
// stays where it is on the glass
async function cut(shell, sway) {
  const good = { x: 0, y: 520, width: 480, height: 520 };
  const p = await Phone.start(shell, sway, {
    high: 520, safe: file([[0, 0, 480, 520], [200, 760, 60, 60]]), env: { HYPRLAND_INSTANCE_SIGNATURE: "osmund_wm_1" },
    files: {
      "cut": JSON.stringify({ "HEADLESS-1": { goodPart: good, panel: { width: 480, height: 1040 } } }) + "\n",
      "bin/osmund-mobile": '#!/bin/sh\n[ "$2" = cut ] && exec tail -n +1 -f @DIR@/cut\necho "$@" >> @DIR@/wm-asked\n',
    },
  });
  const saved = () => JSON.parse(fs.readFileSync(p.safeFile, "utf8"));
  try {
    p.tools();
    await settled(() => assert.equal(p.call("good"), "0,0,480,520", "all of what is left is in use"));
    await settled(() => {
      const { surfaces, nodes } = p.tree();
      assert.ok(nodes.some(n => n.id === "dead-patch-patch" && n.x === 200 && n.y === 240 && n.w === 60 && n.h === 60), "the patch is where it is on the glass: " + JSON.stringify(nodes.filter(n => n.id.startsWith("dead-"))));
      assert.deepEqual(nodes.filter(n => n.id.startsWith("dead-zone-") && n.h > 100).map(n => n.id), [], "nothing black where the screen is good");
      assert.ok(surfaces.every(s => inside(s, [0, 0, 480, 520])), "every window is on the screen");
    });
    if (process.env.PICTURES) p.picture(`${process.env.PICTURES}/cut-home.png`);
    // A call has no part without the patch here. Nothing may swallow a tap on its buttons then
    p.call("go", "settings");
    await settled(() => assert.ok(p.tree().nodes.some(n => n.id === "dead-zone-patch"), "settings: the patch takes taps"));
    p.ringing();
    await settled(() => { const { nodes } = p.tree(); assert.ok(nodes.some(n => n.id === "call-answer")); assert.ok(!nodes.some(n => n.id === "dead-zone-patch"), "a call: it lets them through"); });
    if (process.env.PICTURES) p.picture(`${process.env.PICTURES}/cut-ringing.png`);
    p.telephone(null);
    await settled(() => assert.ok(!p.tree().nodes.some(n => n.id === "call-answer"), "the call is over"));
    // Off and on again: the file keeps talking about the whole panel
    p.call("flip"); p.call("flip");
    await settled(() => { assert.equal(saved().displays[0].enabled, true); assert.deepEqual([saved().monitors["HEADLESS-1"].top, saved().displays[0].marked_on.height], [520, 1040]); });
    // Switched off with the blind shortcut: osmund-wm gives the whole panel, and the shell may not cut it again
    fs.appendFileSync(p.dir + "/cut", JSON.stringify({ "HEADLESS-1": { goodPart: { x: 0, y: 0, width: 480, height: 1040 }, panel: { width: 480, height: 1040 } } }) + "\n");
    await settled(() => assert.equal(p.call("good"), "0,0,480,1040", "the compositor says all of it"));
    p.call("mark");
    await settled(() => assert.ok(fs.readFileSync(p.dir + "/wm-asked", "utf8").includes("safe-area whole HEADLESS-1"), "marking asks for the whole panel"));
  } finally { p.stop(); }
}

async function marking(shell, sway) {
  const p = await Phone.start(shell, sway, {});
  const press = async id => { const n = await settled(() => { const n = p.tree().nodes.find(n => n.id === id); assert.ok(n, id + " is there"); return n; }); await p.finger.tap(n.x + n.w / 2, n.y + n.h / 2); await sleep(150); };
  const kept = () => { try { return JSON.parse(fs.readFileSync(p.safeFile, "utf8")).displays[0]; } catch { return null; } };
  const good = () => p.call("good");
  const picture = what => { if (process.env.PICTURES) p.picture(`${process.env.PICTURES}/marking-${what}.png`); };
  const buttons = (name, extra = {}) => p.write("buttons.json", { seq: Date.now(), screen_off: false, event: "answer", name, ...extra });
  try {
    p.tools();
    // ---- Painting with a finger: the bottom third
    p.call("mark");
    await settled(() => assert.ok(p.tree().nodes.some(n => n.id === "damage-try"), "the page is there"));
    await sleep(400);
    picture("start");
    for (let y = 725; y < 1040; y += 45) await p.finger.swipe(5, y, 475, y);
    await sleep(200);
    picture("painted");
    await press("damage-try");
    await settled(() => assert.equal(good(), "0,0,480,700", "what was painted is tried"));
    assert.equal(kept(), null, "and not kept yet");
    picture("ask");
    await settled(() => assert.ok(JSON.parse(fs.readFileSync(p.dir + "/ask.json", "utf8")).until > Date.now(), "the side buttons are asked for"));
    await press("damage-yes");
    await p.until(() => kept() && kept().enabled === true, "the file has it");
    await settled(() => assert.equal(good(), "0,0,480,700"));
    await settled(() => assert.equal(JSON.parse(fs.readFileSync(p.dir + "/ask.json", "utf8")).until, 0, "the power button has its own job back"));
    // ---- Controls go where the good part is, and Undo and Clear work
    p.call("mark");
    await sleep(300);
    await press("damage-clear");
    await press("damage-top");
    picture("top-half");
    await settled(() => assert.ok(p.tree().nodes.find(n => n.id === "damage-try").y >= 520, "the controls moved to the lower half"));
    await press("damage-undo");
    await settled(() => assert.ok(p.tree().nodes.find(n => n.id === "damage-try").y < 200, "and back"));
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
    await settled(() => assert.equal(good(), "0,0,480,700"));
    await settled(() => assert.equal(kept().dead_zones.length, 1));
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
    await settled(() => assert.deepEqual(kept().dead_zones, [{ x: 0, y: 635, width: 480, height: 8 }]));
    // ---- Too little left is not even tried
    p.call("mark");
    await sleep(300);
    await press("tool-brush");
    await press("damage-clear");
    await press("damage-top");
    for (const y of [935, 985, 1030]) await p.finger.swipe(5, y, 475, y);
    await sleep(200);
    picture("too-little");
    await settled(() => assert.equal(p.call("usable"), "false"));
    buttons("up");
    await sleep(300);
    await settled(() => assert.equal(p.call("asking"), "false"));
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
    await settled(() => assert.equal(good(), "0,520,480,520"));
    await sleep(13000 - (Date.now() - from));
    assert.equal(good(), "0,520,480,520", "still there after 13 seconds");
    await p.until(() => p.call("asking") === "false", "it ends", 5000);
    assert.ok(Date.now() - from < 17000, "it took " + (Date.now() - from) + " ms");
    await settled(() => assert.equal(good(), "0,0,480,1040"));
    assert.equal(kept().dead_zones[0].y, 635, "the file never knew");
    // ---- One press, even while locked, with the side button; and the area is remembered
    p.call("look", "lock");
    fs.writeFileSync(p.safeFile, file([[0, 520, 480, 520]], { enabled: false }));
    await p.until(() => p.call("saved") === "1 false", "the file is read again");
    const half = () => p.write("buttons.json", { seq: Date.now(), screen_off: false, event: "action", name: "half" });
    half();
    await p.until(() => good() === "0,0,480,520", "the button turns it on");
    await settled(() => assert.equal(p.call("at"), "locked"));
    await p.until(() => kept().enabled === true, "and it is kept");
    await sleep(30);
    half();
    await p.until(() => good() === "0,0,480,1040", "and off");
    await p.until(() => kept().enabled === false, "that too");
    await settled(() => assert.equal(kept().dead_zones.length, 1, "the area is remembered"));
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
        await settled(() => assert.equal(p.call("good"), "0,0,480,1040", text));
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
  await (style === "below" ? patchBelow(shell, sway) : style === "button" ? underButton(shell, sway, name) : name === "patch" ? patched(shell, sway, style) : style === "shape" ? shape(shell, sway) : style === "fine" ? fine(shell, sway) : style === "marking" ? marking(shell, sway) : style === "broken" ? broken(shell, sway) : style === "cut" ? cut(shell, sway) : places(shell, sway, style, name));
  console.log("OK: " + process.env.PART);
} else {
  const parts = ["marking/", "fine/", "shape/", "broken/", "cut/", "below/", ...Object.keys(BUTTONS).map(id => "button/" + id), ...STYLES.flatMap(s => [...Object.keys(AREAS), "patch"].map(a => s + "/" + a))].filter(p => !process.env.ONLY || p.startsWith(process.env.ONLY));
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
