#!/usr/bin/env node
// SPDX-License-Identifier: MIT
// Notifications on the phone, from a real app on a real (private) bus to the card, the pull-down, the lock screen and
// back. With a real finger, in a compositor nobody sees. No sound: the player is a stand-in that writes down its name.
//   test-phone-notify.mjs <osmund-shell> <osmund-notify>     SWAY=path  PICTURES=folder  ONLY=osmund,ios,android,half,rules
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { Phone, sleep, which } from "./lib/phone-rig.mjs";

const [shell, notify] = process.argv.slice(2, 4).map(p => path.resolve(p)), sway = process.env.SWAY || which("sway");
if (!shell || !notify || !sway) { console.log("needs osmund-shell, osmund-notify and sway: skipped"); process.exit(0); }
const only = (process.env.ONLY || "osmund,ios,android,half,rules").split(",");
const pictures = process.env.PICTURES;

const PROBE = `    IpcHandler { target: "n"
        function see(): string { return JSON.stringify({ up: noteWin.up, card: root.noteShown ? root.note.title : "", room: root.noteRoom, panel: root.panel, page: settingsPanel.page, face: shadePanel.face, locked: root.locked, hud: root.hudText, many: root.noteMany, pin: lockPanel.pinOpen, dots: root.noteDots, quiet: root.noteQuiet, loaded: noter.loaded, top: noteWin.margins.top, tall: noteCard.height, app: root.appInFront }); }
        function texts(json: string): string { link.threads = JSON.parse(json); link.textsKnown = true; link.unread = link.threads.reduce((n, t) => n + t.unread, 0); link.textsChanged(); return "ok"; }
        function missed(json: string): string { link.callsKnown = true; link.recents = JSON.parse(json); link.missed = link.recents.length; return "ok"; }
        function stay(ms: string): string { root.noteStay = Number(ms); return "ok"; }
        function unlock(): string { lockPanel.open(); return "ok"; }
        function shade(left: string): string { root.openShade(left === "left"); return "ok"; }
        function ring(how: string): string { root.ringing = how === "on"; return "ok"; }
        function open(app: string): string { root.openApp(app); return "ok"; }
    }
`;

const thread = (name, id, text, unread = 1, number = "+447700900123") => ({ key: number, number, name, unread, last: { id, text, at: Math.floor(Date.now() / 1000), out: false }, messages: [] });

async function start(style, opts = {}) {
  const dir = fs.mkdtempSync("/tmp/onb-");
  const address = `unix:path=${dir}/bus`;
  // No service files and nothing of this desktop's environment: an app on the usual session bus would start portals,
  // and those look for the screen of whoever runs the test
  fs.writeFileSync(dir + "/bus.conf", `<busconfig><type>session</type><listen>unix:path=${dir}/bus</listen><policy context="default"><allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/></policy></busconfig>`);
  const bus = spawn("dbus-daemon", [`--config-file=${dir}/bus.conf`, "--nofork", "--nopidfile"], { stdio: "ignore", env: { PATH: "/usr/bin:/bin", HOME: dir, XDG_RUNTIME_DIR: dir } });
  for (let n = 0; !fs.existsSync(dir + "/bus"); n++) { if (n > 100) throw new Error("no bus"); await sleep(30); }
  const p = await Phone.start(shell, sway, {
    style, probe: PROBE, ...opts,
    env: { DBUS_SESSION_BUS_ADDRESS: address, OSMUND_NOTIFY_PLAYER: "@DIR@/bin/player", OSMUND_NOTIFY_HELPER: "@DIR@/lib/notify", ...opts.env },
    files: { "lib/notify": `#!/bin/sh\nexec ${notify} "$@"\n`, "bin/player": "#!/bin/sh\necho played >> @DIR@/played\n", ".local/share/applications/mail.desktop": "[Desktop Entry]\nType=Application\nName=Mail\nExec=node test-phone-notify\n", ...opts.files },
  });
  const n = p.target("n");
  p.see = () => JSON.parse(n("see") || "{}");
  p.n = n;
  p.send = (...a) => spawnSync(notify, ["send", "-p", ...a], { env: p.env, encoding: "utf8", timeout: 5000 }).stdout.trim();
  p.later = (...a) => { const c = spawn(notify, ["send", ...a], { env: p.env, stdio: ["ignore", "pipe", "ignore"] }), r = { out: "", ended: false }; c.stdout.on("data", d => r.out += d); c.on("exit", () => r.ended = true); p.up.push(c); return r; };
  p.ask = q => JSON.parse(spawnSync(notify, ["ask"], { env: p.env, encoding: "utf8", input: JSON.stringify(q), timeout: 5000 }).stdout);
  p.played = () => { try { return fs.readFileSync(p.dir + "/played", "utf8").split("\n").length - 1; } catch { return 0; } };
  // A busy machine draws late
  p.shot = async what => { if (pictures) await sleep(900); if (pictures) p.picture(`${pictures}/${opts.name || style}-${what}.png`); };
  p.over = () => { p.stop(); bus.kill("SIGKILL"); if (!process.env.KEEP) fs.rmSync(dir, { recursive: true, force: true }); };
  p.node = id => p.tree().nodes.find(x => x.id === id);
  p.tapOn = async id => { await p.until(() => p.node(id), id + " is there"); const b = p.node(id); await p.finger.tap(b.x + b.w / 2, b.y + b.h / 2); };
  await p.until(() => p.see().loaded, "the service is up");
  p.tools();
  // Cards stay until the test has looked, however busy the machine is
  n("stay", "60000");
  return p;
}
// Once it has slid all the way in
const card = (p, title) => p.until(() => { const s = p.see(); return s.card === title && s.up === 1; }, "the card " + title);

// What each style looks like, and what a finger does
async function look(style, opts = {}) {
  const p = await start(style, opts), half = !!opts.safe;
  try {
    const good = p.call("good").split(",").map(Number);
    const inside = (b, what) => assert.ok(b && b.x >= good[0] && b.y >= good[1] && b.x + b.w <= good[0] + good[2] && b.y + b.h <= good[1] + good[3], `${what} is in the good part: ${JSON.stringify(b)}`);
    p.n("texts", "[]");
    await sleep(300);
    p.n("texts", JSON.stringify([thread("Sam Example", 1, "Are you still coming for dinner at seven? I can pick you up from the station if that is easier.", 2)]));
    await card(p, "Sam Example");
    await sleep(350);
    await p.shot("card");
    assert.equal(p.played(), 0, "a text has a sound of its own, so this one is quiet");
    // Up: the card goes, the list keeps it
    let y = p.see().top + 30;
    await p.finger.swipe(240, y, 240, Math.max(1, y - 60));
    await p.until(() => p.see().card === "", "swiped up");
    assert.equal(p.see().many, 1);
    await sleep(350);
    await p.shot("home");
    // From a real program, with buttons. It hears which one was pressed
    const mail = p.later("-a", "mail", "-u", "critical", "-A", "archive=Archive", "-A", "reply=Reply", "-A", "default=Open", "Order 1 <b>shipped</b>", "It comes on Monday &amp; needs a signature");
    await card(p, "Order 1 shipped");
    await sleep(350);
    await p.shot("card-buttons");
    await p.until(() => p.node("note-action-reply"), "its buttons");
    const b = p.node("note-action-reply");
    inside(b, "a button");
    assert.ok(b.h >= 48 && b.w >= 48);
    assert.equal(p.played(), 1);
    await p.finger.tap(b.x + b.w / 2, b.y + b.h / 2);
    await p.until(() => mail.out === "reply\n" && mail.ended, "the program hears it, and that it is over");
    await p.until(() => p.see().card === "" && p.see().many === 1, "and the card goes");
    // Sideways: gone for good
    const other = p.later("-a", "mail", "-w", "Lunch?", "At one");
    await card(p, "Lunch?");
    await sleep(300);
    y = p.see().top + 30;
    await p.finger.swipe(140, y, 400, y + 4);
    await p.until(() => other.ended && p.see().many === 1, "swiped sideways");
    // The list
    p.send("-a", "mail", "Lunch?", "At one");
    for (const n of [1, 2, 3, 4]) p.send("-a", "Backup", `Step ${n} of 4 is done`, n === 4 ? "Everything is copied" : "");
    p.n("missed", JSON.stringify([{ id: 9, key: "a", kind: "missed", name: "Alex Example", number: "1", count: 1, started: Math.floor(Date.now() / 1000) - 400, ended: Math.floor(Date.now() / 1000) - 390 }]));
    await p.until(() => p.see().many === 7, "all of them");
    p.n("shade", "right");
    await sleep(700);
    await p.shot("switches");
    if (half || style === "ios") { await p.until(() => p.see().face === (style === "ios" ? "switches" : "notes"), "the page"); if (style === "ios") await p.tapOn("round-notifications"); }
    await sleep(600);
    await p.shot("list");
    await p.until(() => p.node("notes-clear"), "the list");
    if (half || style === "ios") assert.deepEqual(p.tree().nodes.filter(n => /^tile-|^round-(torch|sun|look)$/.test(n.id)).map(n => n.id), [], "the switches are not behind it");
    for (const id of ["round-quiet", "notes-clear", "round-note-settings"]) inside(p.node(id), id);
    if (half || style === "ios") { await p.tapOn("round-switches"); await p.until(() => p.see().face === "switches", "to the switches"); await sleep(400); await p.shot("switches-page");
      let bell; await p.until(() => (bell = p.tree().nodes.find(n => /^(round|tile)-notifications$/.test(n.id))), "the way back to the list"); inside(bell, "the way back"); await p.finger.tap(bell.x + 20, bell.y + 20); await p.until(() => p.see().face === "notes", "and back"); await sleep(300); }
    await p.tapOn("notes-clear");
    await p.until(() => p.see().many === 0, "clear all");
    await sleep(300);
    await p.shot("list-empty");
    p.call("go", "");
    // The lock screen: how many and from whom, no more. Then everything, without codes
    p.n("texts", JSON.stringify([thread("Bank", 2, "482913 is your one-time code. Never share it", 1, "Bank"), thread("Sam Example", 3, "Dinner at seven?")]));
    p.send("-a", "mail", "Lunch?", "At one");
    await p.until(() => p.see().many === 3, "three again");
    p.call("look", "lock");
    await sleep(600);
    await p.shot("lock-names");
    const words = () => p.tree().nodes.map(n => n.name).join("\n");
    await p.until(() => words().includes("2 messages") && words().includes("1 notification"), "app and number");
    assert.ok(!/Sam|Dinner|Lunch|482913|Bank/.test(words()), words());
    for (const n of p.tree().nodes.filter(n => n.id.startsWith("lock-note-"))) inside(n, "a line on the lock screen");
    p.ask({ cmd: "set", name: "lock", value: "all" });
    await p.until(() => words().includes("Dinner at seven?"), "everything");
    await sleep(300);
    await p.shot("lock-all");
    assert.ok(!/482913/.test(words()) && (half || words().includes("Unlock to see it")), "but no code");
    p.ask({ cmd: "set", name: "lock", value: "none" });
    await p.until(() => !/message|Dinner/.test(words()), "nothing");
    p.ask({ cmd: "set", name: "lock", value: "all" });
    // A tap there asks for the PIN, and opens it after that
    await p.until(() => p.tree().nodes.some(n => n.name.startsWith("Sam Example")), "back");
    const l = p.tree().nodes.find(n => n.name.startsWith("Sam Example"));
    await p.finger.tap(l.x + 100, l.y + 20);
    await p.until(() => p.see().pin && p.see().locked && p.see().panel === "", "the PIN first");
    p.n("unlock");
    await p.until(() => p.see().panel === "messages", "then the message");
    p.call("page", "notifications");
    await sleep(600);
    await p.shot("settings");
    // With the keyboard up over an app
    p.call("go", "");
    await p.openApp();
    p.call("look", "keys");
    await sleep(700);
    p.send("-a", "mail", "-u", "critical", "Over the keyboard", "This one has a good deal to say, so that it needs more than one line to do it in, if there is room for that");
    await card(p, "Over the keyboard");
    await sleep(350);
    await p.shot("keyboard");
    const s = p.see(), keys = p.tree().surfaces.filter(s => s.w > 300 && s.h > 150 && s.h < 500).sort((a, b) => b.y - a.y)[0];
    assert.ok(s.top >= good[1] && (!keys || s.top + s.tall <= keys.y), `the card is above the keys: ${JSON.stringify([s, keys])}`);
  } finally { p.over(); }
}

// Where a card may not be, and what the phone's own parts send
async function rules(which) {
  const p = await start("osmund", { files: {
    "bin/notify-send": `#!/bin/sh\nexec ${notify} send "$@"\n`,
    "lib/inbox": "#!/bin/sh\nwhile [ ! -e @DIR@/file-came ]; do sleep 0.1; done\necho 2\nexec sleep 600\n",
    "lib/phone-apps": "#!/bin/sh\necho \"$*\" >> @DIR@/apps-asked\n" } });
  const never = async what => { await sleep(900); assert.equal(p.see().card, "", what); assert.ok(!p.tree().nodes.some(n => n.id.startsWith("card-")), what + ": nothing drawn either"); };
  const title = () => p.ask({ cmd: "status" }).groups.flatMap(g => g.notes.map(n => n.title));
  let k = 0;
  const mail = t => p.send("-a", "Tool " + k++, t);
  try {
    if (which === "where") {
    // An incoming call, one that goes on, an alarm, the assistant, a question, the lock screen
    for (const [what, on, off] of [
      ["a call that rings", () => p.ringing(), () => p.telephone(null)],
      ["a call", () => p.talking(), () => p.telephone(null)],
      ["an alarm", () => p.n("ring", "on"), () => p.n("ring", "off")],
      ["the assistant", () => p.call("look", "assist"), () => p.call("look", "none")],
      ["the assistant at work", () => p.call("look", "using"), () => p.call("look", "none")],
      ["a question", () => p.call("look", "power"), () => p.call("look", "none")],
    ]) {
      on();
      await p.until(() => !p.see().room, what);
      mail("During " + what);
      await p.until(() => title().includes("During " + what), "it is in the list");
      await never(what);
      off();
      // After a short wait it still comes; here it has to go before the next
      await card(p, "During " + what);
      p.ask({ cmd: "clear" });
      await p.until(() => p.see().card === "" && p.see().many === 0, "and goes when it is cleared");
      console.log("ok   no card over " + what);
    }
    // One that is up gets out of the way of a call
    mail("Before"); await card(p, "Before");
    p.ringing(); await p.until(() => p.see().card === "", "the call wins"); await never("a call over a card");
    p.telephone(null); await card(p, "Before"); p.ask({ cmd: "clear" });
    p.call("look", "lock"); mail("Locked"); await never("the lock screen");
    p.n("unlock"); await never("what was on the lock screen is no news after it");
    // A dark screen: nothing is drawn
    p.write("buttons.json", { seq: 5, screen_off: true, event: "power" });
    await p.until(() => p.see().locked, "dark"); mail("Dark"); await never("a dark screen");
    assert.equal(p.lit([0, 0, 480, 1040]), 0, "and it is black");
    p.write("buttons.json", { seq: 6, screen_off: false, event: "power" }); await sleep(300); p.n("unlock");
    p.ask({ cmd: "clear" });
    return;
    }
    // It leaves by itself, and stays in the list
    p.n("stay", "700"); mail("Short"); await p.until(() => title().includes("Short"), "there"); await p.until(() => p.see().card === "", "gone by itself"); assert.ok(title().includes("Short"));
    p.n("stay", "60000"); p.ask({ cmd: "clear" });
    // Files from another device: one card, not two
    fs.writeFileSync(p.dir + "/file-came", "");
    await card(p, "2 files have arrived");
    assert.equal(p.see().hud, "", "not said twice");
    assert.equal(p.see().dots.files, -1);
    p.n("open", "files"); await p.until(() => p.see().many === 0, "Files has been looked at");
    p.call("go", "");
    console.log("ok   files");
    // Somebody writes while their messages are open: no card
    p.n("texts", "[]"); await sleep(400);
    p.n("open", "messages"); p.n("texts", JSON.stringify([thread("Sam Example", 9, "Hi")])); await p.until(() => p.see().many === 1, "listed"); await never("the page it is about is open");
    p.n("texts", JSON.stringify([thread("Sam Example", 9, "Hi", 0)])); await p.until(() => p.see().many === 0, "and it goes when it is read");
    p.call("go", "");
    // A tap opens the app it is from, in front, and tells it
    p.write("apps.json", { apps: [{ id: process.pid, app: "x", title: "X", front: false, frozen: true }] });
    await sleep(300);
    const open = p.later("-a", "mail", "-A", "default=Open", "Tap me", "");
    await card(p, "Tap me");
    await p.finger.tap(240, p.see().top + 50);
    await p.until(() => open.out === "default\n" && open.ended, "the app hears it");
    assert.ok(fs.readFileSync(p.dir + "/apps-asked", "utf8").includes("show " + process.pid), "and is in front");
    // A program in a real terminal rings its bell while the terminal is out of sight, as Claude Code does when it waits
    p.ask({ cmd: "clear" });
    p.call("look", "lock");
    const ring = (...a) => { const c = spawn("foot", ["-o", "bell.notify=yes", "-o", "font=monospace:size=10", ...a, "sh", "-c", "sleep 2; printf '\\a'; sleep 60"], { env: p.env, stdio: "ignore" }); p.up.push(c); };
    ring("-T", "Claude");
    await p.until(() => title().includes("Claude Code"), "the bell", 20000);
    assert.equal(p.ask({ cmd: "status" }).groups[0].key, "claude-code");
    p.n("unlock"); p.ask({ cmd: "clear" });
    console.log("ok   a terminal's bell");
    // The dot at home
    p.send("-a", "mail", "Dot"); await p.until(() => p.see().dots.mail === -1, "a dot");
    console.log("ok   a tap opens the app");
    // The service stops: the shell starts another, and the list is as it was. The shell stops: it ends
    const pids = () => spawnSync("pgrep", ["-f", notify + " watch"], { encoding: "utf8" }).stdout.split("\n").filter(Boolean).filter(q => { try { return fs.readFileSync(`/proc/${q}/environ`, "utf8").includes(p.dir); } catch { return false; } });
    const was = pids();
    assert.equal(was.length, 1);
    process.kill(Number(was[0]), "SIGKILL");
    await p.until(() => pids().length === 1 && pids()[0] !== was[0] && p.ask({ cmd: "look" }).ok, "another one", 15000);
    assert.deepEqual(title(), ["Dot"]);
    p.up[1].kill("SIGKILL");
    await p.until(() => pids().length === 0, "it ends with the shell");
  } finally { p.over(); }
}

const half = { safe: JSON.stringify({ schema_version: "1.0.0", displays: [{ output: "DSI-1", enabled: true, insets: {}, dead_zones: [{ x: 0, y: 520, width: 480, height: 520 }] }] }) };
const all = { "rules-where": () => rules("where"), "rules-what": () => rules("what"), osmund: () => look("osmund"), ios: () => look("ios"), android: () => look("android"), "half-osmund": () => look("osmund", { ...half, name: "half-osmund" }), "half-ios": () => look("ios", { ...half, name: "half-ios" }), "half-android": () => look("android", { ...half, name: "half-android" }) };
const jobs = Object.entries(all).filter(([n]) => only.some(o => n === o || n.startsWith(o + "-")));
if (pictures) fs.mkdirSync(pictures, { recursive: true });
let bad = 0;
// Two at once: each is a whole phone
const work = async () => { for (let j; (j = jobs.shift());) { try { await j[1](); console.log("ok   " + j[0]); } catch (e) { bad = 1; console.log("FAIL " + j[0] + "\n" + e.stack); } } };
await Promise.all([work(), work(), work()]);
console.log(bad ? "FAILED" : "OK: notifications");
process.exit(bad);
