#!/usr/bin/env node
// SPDX-License-Identifier: MIT
// The phone's everyday apps in the real session, pressed by a real finger, with the real programs behind them, in a
// compositor nobody sees. Never touches a phone, the desktop, the network or anybody's files.
//   test-phone-everyday.mjs <osmund-shell> <osmund-everyday> [osmund-files] [flea]
//   SWAY=path  PICTURES=folder  ONLY=calculator,notes  STYLES=osmund,ios,android
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { execFileSync } from "node:child_process";
import { Phone, sleep, which } from "./lib/phone-rig.mjs";

const [shell, everyday, files, flea] = process.argv.slice(2).map(f => path.resolve(f));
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

const PROBE = `    IpcHandler { target: "w"
        function add(id: string): string { return String(home.grid.addWidget(id)); }
        function open(id: string, what: string): string { root.openEveryday(id, what); return root.panel; }
        function page(n: int): string { home.grid.page = n; return String(home.grid.page); }
    }
`;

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
    [dir + "Shopping.md"]: "Shopping\n- [ ] Milk\n- [x] Eggs\n- [ ] Bread\n", [dir + "Garden.md"]: "Garden\nPlant the roses in March. A longer line, which goes on to the next one and shows how words are broken.\n- spade\n- gloves\n",
    [dir + "Long.md"]: "Long\n" + Array.from({ length: 1500 }, (_, i) => i % 7 === 0 ? `- [ ] thing ${i}` : `Line ${i}` + (i % 11 === 0 ? ", which is so long that it has to go on to the next line of this narrow page, and then on to another one" : "")).join("\n") + "\n" } });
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
    // A very long one is there to its end, and can be written in there
    await p.tap("row-Long.md");
    await p.sees("note-line-5");
    for (let i = 0; i < 400 && !p.nodes().some(n => n.name === "Line 1499"); i++) for (let k = 0; k < 6; k++) await p.finger.swipe(240, 900, 240, 200);
    await p.says("Line 1499");
    await sleep(900);
    p.shot("long");
    const end = p.nodes().find(n => n.name === "Line 1499");
    await p.finger.tap(end.x + 200, end.y + 17);
    await p.type("\nthe end");
    await p.until(() => file("Long.md").endsWith("Line 1499\nthe end\n"), "written at the end");
    assert.equal(file("Long.md").split("\n").length, 1503);
    p.shot("long-end");
    await p.tap("note-back");
    await p.sees("row-Long.md");
    // Found by a word inside
    await p.tap("entry-Search notes");
    await p.type("roses");
    await p.gone("row-Shopping.md");
    p.shot("found");
    assert.equal(fs.statSync(path.join(p.dir, dir, "Shopping.md")).mode & 0o077, 0, "for its owner only");
  } finally { p.stop(); }
};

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
    await p.until(() => { try { return clock().reminders.some(r => /^choir/i.test(r.label)); } catch { return false; } }, "the clock knows");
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

apps.photos = async style => {
  if (!files || !flea) { console.log("SKIP: Photos needs osmund-files and flea"); return; }
  // Five thousand of them over three years, two that are large, and a video as the phone's camera makes them
  const many = 5000, src = fs.mkdtempSync("/tmp/odmg-src-");
  const ff = (...a) => execFileSync("ffmpeg", ["-v", "error", "-y", ...a]);
  ff("-f", "lavfi", "-i", "testsrc2=s=320x240:r=50", "-frames:v", "60", src + "/s%03d.jpg");
  ff("-f", "lavfi", "-i", "gradients=s=4000x3000:c0=0x3a5bd9:c1=0xf2c063:x0=0:y0=0:x1=4000:y1=3000", "-frames:v", "1", src + "/wide.jpg");
  ff("-f", "lavfi", "-i", "gradients=s=3000x4000:c0=0x2e5e4e:c1=0xd8e8c5:x0=0:y0=0:x1=3000:y1=4000", "-frames:v", "1", src + "/tall.jpg");
  ff("-f", "lavfi", "-i", "testsrc=s=640x480:r=15", "-frames:v", "30", "-c:v", "mjpeg", src + "/film.avi");
  const p = await phone(style, "photos", { probe: PROBE, env: { OSMUND_FILES_HELPER: files, OSMUND_FLEA: flea } });
  const at = path.join(p.dir, "Pictures/OSmund"), two = n => String(n).padStart(2, "0");
  try {
    fs.mkdirSync(at, { recursive: true });
    for (let i = 0; i < many; i++) { const d = new Date(Date.UTC(2026, 11, 20) - i * 5.2 * 36e5); fs.copyFileSync(`${src}/s${String(i % 60 + 1).padStart(3, "0")}.jpg`, `${at}/IMG_${d.getUTCFullYear()}${two(d.getUTCMonth() + 1)}${two(d.getUTCDate())}_${two(d.getUTCHours())}${two(d.getUTCMinutes())}${two(i % 60)}.jpg`); }
    const count = fs.readdirSync(at).length;
    fs.copyFileSync(src + "/wide.jpg", at + "/IMG_20270101_090000.jpg");
    fs.copyFileSync(src + "/tall.jpg", at + "/IMG_20270101_080000.jpg");
    fs.copyFileSync(src + "/film.avi", at + "/VID_20270101_070000.avi");
    const t = Date.now();
    p.call("go", "photos");
    await p.says("1 January 2027, 09:00");
    console.log(`     ${style}: ${count + 3} pictures listed in ${Date.now() - t} ms`);
    const kept = () => { try { return fs.readdirSync(p.dir + "/.cache/osmund/files").length; } catch { return 0; } };
    await p.until(() => kept() >= 30, "small pictures are made", 20000);
    await sleep(900);
    assert.ok(kept() < 60, "only for what is on the screen: " + kept());
    p.shot("months");
    // A long way down, and only what it stops at is decoded
    for (let i = 0; i < 6; i++) await p.finger.swipe(200, 850, 200, 250);
    const before = kept();
    await p.until(() => kept() > before + 20, "where it stopped is made", 20000);
    await sleep(1500);
    assert.ok(kept() < 160, "not what was passed by: " + kept());
    p.shot("further");
    for (let i = 0; i < 9; i++) await p.finger.swipe(200, 250, 200, 900);
    await p.says("1 January 2027, 09:00");
    await sleep(900);
    await p.tap("photo-0");
    await p.sees("view-crop");
    await sleep(1500);
    p.shot("one");
    // Two taps, the second one held and slid down: bigger by as much as the finger says
    await p.finger.tap(240, 500);
    p.finger.button(true); for (let k = 1; k <= 8; k++) { await sleep(20); p.finger.move(240, 500 + k * 22); } p.finger.button(false);
    await sleep(1500);
    p.shot("bigger");
    await p.sees("file-view");
    await p.finger.tap(240, 500); await sleep(60); await p.finger.tap(240, 500);
    await sleep(500);
    await p.finger.swipe(400, 500, 80, 510);
    await p.says("1 January 2027, 08:00");
    // Turned and cut, into a copy
    await sleep(1200);
    await p.tap("view-crop");
    await p.sees("edit-turn");
    await p.tap("edit-turn");
    const f = await p.sees("crop-finger");
    await p.finger.swipe(f.x + f.w / 2 - 60, f.y + f.h / 2 - 60, f.x + f.w / 2 - 60, f.y + f.h / 2 - 60);
    await sleep(2500);
    p.shot("turned");
    await p.tap("edit-save");
    await p.until(() => fs.existsSync(at + "/IMG_20270101_080000 edited.jpg"), "a copy", 20000);
    const size = execFileSync("ffprobe", ["-v", "error", "-show_entries", "stream=width,height", "-of", "csv=p=0", at + "/IMG_20270101_080000 edited.jpg"]).toString().trim();
    assert.equal(size, "4000,3000");
    // Two picked and deleted, and back
    await p.sees("photo-1");
    await sleep(800);
    const n = p.node("photo-0");
    p.finger.move(n.x + 50, n.y + 50); await sleep(60); p.finger.button(true); await sleep(900); p.finger.button(false);
    await p.tap("photo-1");
    await p.says("2 selected");
    p.shot("picked");
    await p.tap("photos-delete");
    await p.until(() => !fs.existsSync(at + "/IMG_20270101_090000.jpg"), "gone");
    await p.tap("toast-undo");
    await p.until(() => fs.existsSync(at + "/IMG_20270101_090000.jpg"), "back");
    // As the camera opens it: a page and a path
    p.call("go", "");
    p.target("w")("open", "photos", at + "/IMG_20270101_080000.jpg");
    await p.sees("view-crop");
    await p.says("1 January 2027, 08:00");
  } finally { p.stop(); fs.rmSync(src, { recursive: true, force: true }); }
};

apps.weather = async style => {
  // A curl that only writes down that it was asked
  const p = await phone(style, "weather", { files: { "bin/curl": "#!/bin/sh\necho asked >> @DIR@/curl\nexit 1\n" }, env: { OSMUND_WEATHER_SOURCE: "@DIR@/none.json" } });
  try {
    p.call("go", "weather");
    await p.tap("entry-Town or village");
    await p.type("whitby");
    await p.sees("row-found-1");
    p.shot("finding");
    const at = p.nodes().find(n => n.id.startsWith("row-found") && /North Yorkshire/.test(n.name));
    await p.finger.tap(at.x + 200, at.y + 30);
    await p.says("This weather is made up");
    await p.sees("day-3");
    await sleep(500);
    p.shot("weather");
    const h = await p.sees("hours-finger");
    await p.finger.swipe(h.x + 380, h.y + 70, h.x + 60, h.y + 70);
    await sleep(600);
    p.shot("later");
    await p.tap("weather-places");
    await p.sees("row-place-0");
    const kept = JSON.parse(fs.readFileSync(p.dir + "/.local/share/osmund/weather.json", "utf8"));
    assert.deepEqual(kept.places.map(x => x.name), ["Whitby"]);
    assert.ok(!fs.existsSync(p.dir + "/curl"), "nobody was asked");
  } finally { p.stop(); }
};

// Half a screen: every page has its buttons in the good half, with the keyboard up too
apps.half = async style => {
  const day = ymd(0), p = await phone(style, "pages", { safe: HALF, env: files && flea ? { OSMUND_FILES_HELPER: files, OSMUND_FLEA: flea } : {}, files: {
    ".local/share/osmund/weather.json": JSON.stringify({ places: [{ id: "53.80,-1.55", name: "Leeds" }] }),
    "Documents/Notes/Shopping.md": "Shopping\n- [ ] Milk\n- [x] Eggs\n",
    "Documents/Calendar/Bins.ics": ics([`UID:3\r\nSUMMARY:Bins\r\nDTSTART;VALUE=DATE:${day}`]) } });
  // What scrolls can be lower; what is fixed can't
  const inside = (what, ids) => { for (const id of ids) { const n = p.node(id); assert.ok(n, `${what}: no ${id}`); assert.ok(n.y >= 0 && n.y + n.h <= 520 && n.x >= 0 && n.x + n.w <= 480, `${what}: ${id} at ${n.x},${n.y} ${n.w}x${n.h}`); assert.ok(id.startsWith("key-") || n.w >= 44 && n.h >= 44, `${what}: ${id} is small`); } };
  try {
    p.call("go", "notes"); await p.sees("row-Shopping.md"); inside("notes", ["note-new", "entry-Search notes"]); p.shot("notes");
    await p.tap("row-Shopping.md"); await p.sees("note-line-2"); await p.tap("note-line-1"); await p.sees("key-space"); await sleep(600); inside("writing", ["note-back", "note-tick", "note-more", "key-enter"]); p.shot("writing");
    p.call("go", "calendar"); await p.says("Bins"); inside("calendar", ["event-new", "show-week", "dates-menu"]); p.shot("calendar");
    { const n = p.node(`day-${new Date().getDate()}-${new Date().getMonth() + 1}`); await p.finger.tap(n.x + n.w / 2, n.y + n.h / 2); }
    await sleep(700); { const n = await p.sees("row-event-0"); assert.ok(n.y + n.h <= 410, "the day's events show: " + n.y); } p.shot("day");
    await p.tap("show-week"); await sleep(900); p.shot("week");
    await p.tap("event-new"); await p.sees("key-space"); await sleep(500); inside("new event", ["event-cancel", "event-save", "key-enter"]); p.shot("event");
    p.call("go", "weather"); await p.says("made up"); await sleep(500); inside("weather", ["weather-again"]); p.shot("weather");
    p.call("go", "photos"); await p.sees("phone-photos"); await sleep(900); p.shot("photos");
  } finally { p.stop(); }
};

const only = (process.env.ONLY || Object.keys(apps).join()).split(","), styles = (process.env.STYLES || "osmund,ios,android").split(",");
let bad = 0;
await Promise.all(only.flatMap(app => styles.map(async style => {
  try { await apps[app](style); console.log(`ok   ${app}, ${style}`); } catch (e) { bad += 1; console.log(`FAIL ${app}, ${style}: ${e.stack}`); }
})));
process.exit(bad ? 1 : 0);
