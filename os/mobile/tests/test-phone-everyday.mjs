#!/usr/bin/env node
// SPDX-License-Identifier: MIT
// The phone's everyday apps in the real session, pressed by a real finger, with the real programs behind them, in a
// compositor nobody sees. Never touches a phone, the desktop, the network or anybody's files.
//   test-phone-everyday.mjs <osmund-shell> <osmund-everyday> [osmund-files] [flea]
//   SWAY=path  PICTURES=folder  ONLY=calculator,notes  STYLES=osmund,ios,android
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { Phone, sleep, which } from "./lib/phone-rig.mjs";

const [shell, everyday] = process.argv.slice(2).map(f => path.resolve(f));
const sway = process.env.SWAY || which("sway");
if (!shell || !everyday || !sway) { console.log("SKIP: the everyday apps need osmund-shell, osmund-everyday and sway"); process.exit(0); }
const HALF = JSON.stringify({ schema_version: "1.0.0", displays: [{ output: "DSI-1", enabled: true, insets: {}, dead_zones: [{ x: 0, y: 520, width: 480, height: 520 }] }] });

/** A phone with its everyday program, and a finger that finds things by name. */
async function phone(style, name, opts = {}) {
  const p = await Phone.start(shell, sway, { style, ...opts, probe: opts.probe || "", env: { ...opts.env },
    files: { "lib/everyday": `#!/bin/sh\nexec ${everyday} "$@"\n`,
      "lib/text": `#!/bin/sh\necho '{"ok":true,"acts":[],"more":[],"links":[],"choices":[]}'\n`, ...opts.files } });
  let shots = 0;
  p.shot = what => { shots += 1; if (process.env.PICTURES) p.picture(`${process.env.PICTURES}/${name}-${style}${opts.safe ? "-half" : ""}-${String(shots).padStart(2, "0")}-${what}.png`); };
  p.tools();
  // A busy machine cuts an answer short now and then
  p.nodes = () => { try { return p.tree().nodes; } catch { return []; } };
  p.node = id => p.nodes().find(n => n.id === id);
  p.sees = async (id, what = id) => { let n; await p.until(() => (n = p.node(id)), what + " is there", 20000); return n; };
  p.gone = id => p.until(() => { const all = p.nodes(); return all.length > 0 && !all.some(n => n.id === id); }, id + " is gone", 20000);
  p.says = words => p.until(() => p.nodes().some(n => String(n.name).includes(words)), "“" + words + "” is there", 20000);
  p.tap = async id => {
    const n = await p.sees(id);
    await p.finger.tap(n.x + n.w / 2, n.y + n.h / 2);
    await sleep(120);
  };
  return p;
}

const apps = {
  async calculator(style) {
    const p = await phone(style, "calculator");
    try {
      p.call("go", "calculator");
      await p.sees("calc-key-7");
      const keys = async list => { for (const k of list) await p.tap("calc-key-" + k); };
      const typed = () => (p.node("entry-") || {}).name;
      await keys(["0", ".", "1", "+", "0", ".", "2"]);
      await p.says("= 0.3");
      p.shot("sum");
      await keys(["="]);
      await p.until(() => typed() === "0.3", "the answer takes the place of the sum");
      await keys(["×", "2", "0", "0", "+", "1", "0", "%"]);
      await p.says("= 66");
      await keys(["clear", "1", "÷", "3", "="]);
      await p.until(() => typed() === "0.333333333333", "a third");
      await keys(["×", "3"]);
      await p.says("= 1");
      // A swipe over the keys
      const pad = p.node("calc-key-5");
      await p.finger.swipe(pad.x + 200, pad.y + 30, pad.x - 40, pad.y + 30);
      await p.sees("calc-key-sin(");
      await keys(["erase", "√", "π"]);
      p.shot("scientific");
      await p.finger.swipe(pad.x - 40, pad.y + 30, pad.x + 200, pad.y + 30);
      await p.sees("calc-key-clear");
      await keys(["clear", "5", "÷", "0", "="]);
      await p.says("Nothing can be divided by 0");
      await keys(["erase", "(", "2", "+"].filter(k => k !== "("));
      await p.tap("calc-history");
      await p.sees("row-1");
      p.shot("history");
      await p.tap("row-0");
      await p.gone("row-0");
      // Held, the sum can be copied; what is copied elsewhere can be pasted
      await keys(["clear", "4", "2"]);
      const e = p.node("entry-");
      p.finger.move(e.x + e.w - 40, e.y + 30); await sleep(60); p.finger.button(true); await sleep(700); p.finger.button(false);
      await p.sees("marks-copy-picked");
      p.shot("picked");
      const kept = JSON.parse(fs.readFileSync(p.dir + "/.local/share/osmund/calculator.json", "utf8"));
      assert.deepEqual(kept.sums.map(s => s.shown), ["0.333333333333", "0.3"]);
      assert.equal(fs.statSync(p.dir + "/.local/share/osmund/calculator.json").mode & 0o777, 0o600);
    } finally { p.stop(); }
    const half = await phone(style, "calculator", { safe: HALF });
    try {
      half.call("go", "calculator");
      for (const k of ["1", "2", "×", "8"]) await half.tap("calc-key-" + k);
      await half.says("= 96");
      for (const n of half.nodes()) if (n.id.startsWith("calc-")) assert.ok(n.y >= 0 && n.y + n.h <= 520 && n.h >= 48, `${n.id} ${n.y} ${n.h}`);
      half.shot("calculator");
    } finally { half.stop(); }
    // On its side both sets of keys are there
    const side = await phone(style, "calculator-side");
    try {
      await side.sway(0, "output HEADLESS-1 mode 3120x1440");
      side.call("go", "calculator");
      await side.sees("calc-key-sin(");
      assert.ok(side.node("calc-key-7"));
      await sleep(600);
      side.shot("turned");
    } finally { side.stop(); }
  },
};

const only = (process.env.ONLY || Object.keys(apps).join()).split(","), styles = (process.env.STYLES || "osmund,ios,android").split(",");
let bad = 0;
await Promise.all(only.flatMap(app => styles.map(async style => {
  try { await apps[app](style); console.log(`ok   ${app}, ${style}`); } catch (e) { bad += 1; console.log(`FAIL ${app}, ${style}: ${e.stack}`); }
})));
process.exit(bad ? 1 : 0);
