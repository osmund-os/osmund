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
  // The phone's own keyboard. Each key is looked up once
  const keys = {};
  p.type = async text => {
    await p.sees("key-space");
    for (const c of text) {
      const id = "key-" + (c === " " ? "space" : c === "\n" ? "enter" : c === "\b" ? "erase" : c);
      const n = keys[id] || (keys[id] = p.node(id));
      assert.ok(n, "no " + id);
      await p.finger.tap(n.x + n.w / 2, n.y + n.h / 2);
      await sleep(90);
    }
  };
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

apps.notes = async style => {
  const dir = "Documents/Notes/", p = await phone(style, "notes", { files: {
    [dir + "Shopping.md"]: "Shopping\n- [ ] Milk\n- [x] Eggs\n- [ ] Bread\n", [dir + "Garden.md"]: "Garden\nPlant the roses in March. A longer line, which goes on to the next one and shows how words are broken.\n- spade\n- gloves\n" } });
  const file = n => fs.readFileSync(path.join(p.dir, dir, n), "utf8"), all = () => fs.readdirSync(path.join(p.dir, dir)).sort();
  try {
    p.call("go", "notes");
    await p.sees("row-Garden.md");
    p.shot("list");
    await p.tap("row-Shopping.md");
    await p.tap("note-box-1");
    await p.until(() => file("Shopping.md").includes("- [x] Milk"), "a tick is in the file");
    p.shot("ticks");
    // Writing: a new line after the last, with its own box
    await p.tap("note-line-3");
    await p.type("\ntea");
    await p.until(() => file("Shopping.md").endsWith("- [ ] Bread\n- [ ] tea\n"), "the line is in the file");
    p.shot("writing");
    // Enter on an empty box ends the list, and Delete at its start goes back up
    await p.type("\n\nx\b\b");
    await p.until(() => p.node("entry-") && !p.node("note-line-5"), "back on the line before");
    // A tick while writing
    await p.tap("note-tick");
    await p.until(() => file("Shopping.md").endsWith("- [ ] Bread\ntea\n"), "no longer a box");
    await p.tap("note-back");
    await p.sees("row-Shopping.md");
    // A new one is named after its first line
    await p.tap("note-new");
    await p.type("party\nballoons");
    p.shot("new");
    await p.tap("note-back");
    await p.until(() => all().some(n => /^party\.md$/i.test(n)), "its file has its name: " + all());
    // Held: pinned, then deleted, then back
    const hold = async id => { const n = await p.sees(id); p.finger.move(n.x + 150, n.y + 30); await sleep(60); p.finger.button(true); await sleep(900); p.finger.button(false); };
    await hold("row-Garden.md");
    await p.tap("sheet-pin");
    await p.sees("row-Pinned");
    p.shot("pinned");
    await hold("row-Garden.md");
    await p.tap("sheet-delete");
    await p.tap("toast-undo");
    await p.sees("row-Garden.md");
    // Found by a word inside
    await p.tap("entry-Search notes");
    await p.type("roses");
    await p.gone("row-Shopping.md");
    p.shot("found");
    assert.equal(fs.statSync(path.join(p.dir, dir, "Shopping.md")).mode & 0o077, 0, "for its owner only");
  } finally { p.stop(); }
};

const PROBE = `    IpcHandler { target: "w"
        function add(id: string): string { return String(home.grid.addWidget(id)); }
        function page(n: int): string { home.grid.page = n; return String(home.grid.page); }
    }
`;
const ics = lines => `BEGIN:VCALENDAR\r\nVERSION:2.0\r\n${lines.map(l => `BEGIN:VEVENT\r\n${l}\r\nEND:VEVENT\r\n`).join("")}END:VCALENDAR\r\n`;
const ymd = (d, t) => { const x = new Date(Date.now() + d * 864e5); return `${x.getFullYear()}${String(x.getMonth() + 1).padStart(2, "0")}${String(x.getDate()).padStart(2, "0")}${t ? "T" + t + "00" : ""}`; };
apps.calendar = async style => {
  const dir = "Documents/Calendar/", p = await phone(style, "calendar", { probe: PROBE, files: {
    [dir + "Dentist.ics"]: ics([`UID:1\r\nSUMMARY:Dentist\r\nLOCATION:12 High Street\r\nDTSTART;TZID=Europe/London:${ymd(0, "2330")}\r\nDTEND;TZID=Europe/London:${ymd(0, "2350")}`]),
    [dir + "Swimming.ics"]: ics([`UID:2\r\nSUMMARY:Swimming lesson\r\nDTSTART;TZID=Europe/London:${ymd(-7, "1600")}\r\nDTEND;TZID=Europe/London:${ymd(-7, "1730")}\r\nRRULE:FREQ=WEEKLY`]),
    [dir + "Bins.ics"]: ics([`UID:3\r\nSUMMARY:Bins\r\nDTSTART;TZID=Europe/London:${ymd(0, "1630")}\r\nDTEND;TZID=Europe/London:${ymd(0, "1700")}`]),
    [dir + "Away.ics"]: ics([`UID:4\r\nSUMMARY:Visitors\r\nDTSTART;VALUE=DATE:${ymd(-1)}\r\nDTEND;VALUE=DATE:${ymd(3)}`]) } });
  const all = () => fs.readdirSync(path.join(p.dir, dir)).sort(), file = n => fs.readFileSync(path.join(p.dir, dir, n), "utf8");
  const clock = () => JSON.parse(fs.readFileSync(p.dir + "/.local/share/osmund/clock.json", "utf8"));
  const w = p.target("w");
  try {
    for (const id of ["calendar", "date", "today", "notes"]) w("add", id);
    w("page", "1");
    await sleep(1500);
    p.shot("home");
    p.call("go", "calendar");
    await p.says("Dentist");
    p.shot("month");
    await p.tap("show-week");
    await p.sees("week-event-Dentist");
    await sleep(300);
    p.shot("week");
    await p.tap("show-list");
    await p.says("Today, ");
    p.shot("list");
    // A new one, every week, with a reminder
    await p.tap("event-new");
    await p.type("choir");
    await p.tap("key-enter");
    p.shot("new");
    await p.tap("pick-minute");
    await p.sees("wheel-hours");
    p.shot("time");
    await p.tap("pick-day");
    await p.sees("month-after");
    await p.tap("month-after");
    const next = new Date(new Date().getFullYear(), new Date().getMonth() + 1, 10);
    await p.sees("day-10-" + (next.getMonth() + 1));
    const cell = p.node("day-10-" + (next.getMonth() + 1));
    await p.finger.tap(cell.x + cell.w / 2, cell.y + cell.h / 2);
    await p.tap("event-every");
    await p.tap("sheet-every-week");
    await p.tap("event-remind");
    await p.tap("sheet-m30");
    await p.tap("sheet-done");
    p.shot("filled");
    await p.tap("event-save");
    await p.until(() => all().some(n => /^choir/i.test(n)), "its file is there: " + all());
    const mine = file(all().find(n => /^choir/i.test(n)));
    assert.match(mine, /RRULE:FREQ=WEEKLY\r\n/);
    assert.match(mine, /TRIGGER:-PT30M\r\n/);
    assert.ok(mine.includes("DTSTART;TZID=") || /DTSTART:\d+T\d+Z/.test(mine), mine);
    assert.ok(clock().reminders.some(r => r.label.startsWith("choir") || r.label.startsWith("Choir")), "the clock knows");
    // Only this one goes, and comes back
    await p.tap("show-month");
    await p.says("hoir");
    await p.tap("row-event-0");
    await p.sees("event-delete");
    p.shot("event");
    await p.tap("event-delete");
    await p.tap("sheet-one");
    await p.sees("toast-undo");
    assert.match(file(all().find(n => /^choir/i.test(n))), /EXDATE/);
    await p.tap("toast-undo");
    await p.until(() => !file(all().find(n => /^choir/i.test(n))).includes("EXDATE"), "it is back");
  } finally { p.stop(); }
};

const only = (process.env.ONLY || Object.keys(apps).join()).split(","), styles = (process.env.STYLES || "osmund,ios,android").split(",");
let bad = 0;
await Promise.all(only.flatMap(app => styles.map(async style => {
  try { await apps[app](style); console.log(`ok   ${app}, ${style}`); } catch (e) { bad += 1; console.log(`FAIL ${app}, ${style}: ${e.stack}`); }
})));
process.exit(bad ? 1 : 0);
