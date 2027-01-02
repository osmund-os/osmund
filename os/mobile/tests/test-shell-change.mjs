#!/usr/bin/env node
// SPDX-License-Identifier: MIT
// A new shell in an open session, in a compositor nobody sees: no moment without a lock screen, no app closed, one of
// each helper, and a new shell that doesn't work is never seen.
//   test-shell-change.mjs <osmund-shell> <osmund-update>     SWAY=path  PICTURES=folder
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import { H, Phone, W, sleep, which } from "./lib/phone-rig.mjs";

const shell = process.argv[2] || which("osmund-shell"), update = process.argv[3], sway = process.env.SWAY || which("sway");
if (!shell || !sway || !update) { console.log("SKIP: needs osmund-shell, osmund-update and sway"); process.exit(); }
const probe = `    IpcHandler { target: "u"
        function unlock(): void { root.locked = false; }
        function panel(p: string): void { root.panel = p; }
    }
`;
// Long-lived helpers that say when they run
const watcher = name => `#!/bin/sh\n[ "$1" = watch ] || exit 0\necho $$ >> @DIR@/${name}-runs\nexec flock -n @DIR@/${name}.lock sleep 600\n`;
const p = await Phone.start(shell, sway, { view: "locked", keeper: update, probe, files: { "lib/clock": watcher("clock") }, env: { OSMUND_SHELL_PATIENCE: "60" } });
const began = Date.now(), step = what => process.env.VERBOSE && console.log(((Date.now() - began) / 1000).toFixed(1), what);
const change = () => new Promise(done => { let out = ""; const c = spawn(update, ["change-shell"], { env: p.env }); c.stderr.on("data", d => out += d); c.on("exit", code => done({ code, out })); });
const pids = () => spawnSync("pgrep", ["-f", `^${shell} --enable-processes -p ${p.dir}/`], { encoding: "utf8" }).stdout.trim().split("\n").filter(Boolean);
const alive = name => fs.readFileSync(`${p.dir}/${name}-runs`, "utf8").trim().split("\n").filter(n => fs.existsSync("/proc/" + n)).length;
// The app is green all over, and nothing of ours is. So green in a picture is a phone that shows an app
const W3 = W * 3, green = () => new Promise(done => {
  const c = spawn("grim", ["-t", "ppm", "-"], { env: p.env }), all = [];
  c.stdout.on("data", d => all.push(d));
  c.on("exit", () => { const b = Buffer.concat(all), at = b.length - W3 * H * 3 * 3; let n = 0; for (let y = 300; y < 2800; y += 250) for (let x = 100; x < W3; x += 200) { const o = at + (y * W3 + x) * 3; if (b[o] === 0 && b[o + 1] === 0xaa && b[o + 2] === 0) n++; } done(at > 0 ? n : -1); });
});
/** Whether the app could be seen, in one picture after another while something goes on. */
async function watched(work) {
  const seen = [];
  let on = true;
  const eyes = Promise.all([0, 1].map(async k => { await sleep(k * 30); while (on) { const at = Date.now(), n = await green(); if (n >= 0) seen.push([at, n > 0 ? 1 : 0]); } }));
  const r = await work();
  await sleep(300);
  on = false;
  await eyes;
  return { ...r, seen: seen.sort((a, b) => a[0] - b[0]).map(s => s[1]) };
}
try {
  p.run("foot", ["-o", "font=monospace:size=10", "-o", "colors-dark.background=00aa00", "-o", "colors.background=00aa00", "sh", "-c", "sleep 600"], "foot.log");
  let open;
  await p.until(async () => (open = (await p.apps())[0]), "an app opens: " + p.log("foot.log"));
  p.write("apps.json", { apps: [{ id: open.id, app: "foot", title: "Terminal", front: true }] });
  const app = (await p.apps())[0].id, old = pids();
  assert.equal(old.length, 1);
  assert.equal(p.call("at"), "locked");

  step("an app is open");
  // ---- While it is locked: never a sample without a lock screen
  let r = await watched(change);
  assert.equal(r.code, 0, r.out + p.log("shell.log"));
  assert.ok(r.seen.length > 10 && r.seen.every(n => n === 0), "the app is never seen: " + r.seen.join(""));
  assert.equal(p.call("at"), "locked");
  let now = pids();
  assert.ok(now.length === 1 && now[0] !== old[0], "another shell, and only one");
  assert.equal((await p.apps())[0].id, app, "the app is still open");
  await p.until(() => alive("clock") === 1, "one watcher for alarms: " + alive("clock"));

  step("changed while locked: " + r.seen.length + " pictures");
  // ---- In use: it locks, and is never open again after that
  p.target("u")("unlock");
  await p.until(() => p.call("at") === "home", "unlocked");
  r = await watched(change);
  assert.equal(r.code, 0, r.out);
  const first = r.seen.indexOf(0);
  assert.ok(first > 0 && r.seen.slice(first).every(n => n === 0), "once it is locked, the app is never seen again: " + r.seen.join(""));
  assert.equal(p.call("at"), "locked");
  assert.equal((await p.apps())[0].id, app);
  if (process.env.PICTURES) p.picture(process.env.PICTURES + "/after-a-change.png");

  step("changed in use: " + r.seen.join(""));
  // ---- One that doesn't work: the old one stays as it is, in use
  p.target("u")("unlock");
  const good = fs.readFileSync(p.main, "utf8");
  now = pids();
  // The one that runs must not see this: on the phone each version has its own folder
  fs.mkdirSync(p.dir + "/bad");
  fs.cpSync(p.dir + "/core", p.dir + "/bad/core", { recursive: true });
  const link = p.dir + "/root/usr/share/osmund/mobile/quickshell";
  fs.rmSync(link);
  fs.symlinkSync(p.dir + "/bad/core/ui/quickshell", link);
  fs.writeFileSync(p.dir + "/bad/core/ui/quickshell/phone-session.qml", good.replace("visible: root.locked || root.dark\n", "visible: false\n"));
  assert.notEqual(fs.readFileSync(p.dir + "/bad/core/ui/quickshell/phone-session.qml", "utf8"), good);
  r = await change();
  assert.notEqual(r.code, 0, "no lock screen");
  assert.match(r.out, /lock screen did not appear|stopped/);
  assert.deepEqual(pids(), now, "the same shell as before");
  assert.equal(p.call("at"), "home");
  fs.writeFileSync(p.dir + "/bad/core/ui/quickshell/phone-session.qml", "this is not a page {");
  r = await change();
  assert.notEqual(r.code, 0, "a page that can't be read");
  assert.deepEqual(pids(), now);

  step("bad ones refused");
  // ---- The shell ends by itself: so does its keeper, and with it the session
  const gone = new Promise(done => p.keeper.on("exit", done));
  process.kill(Number(now[0]), "SIGKILL");
  assert.equal(await Promise.race([gone, sleep(5000).then(() => "still there")]), 0);
  console.log("OK: the shell changes in an open session");
} finally {
  // Each shell is in a group of its own, so it doesn't go with the rig. Only ours: its path has this test's folder in it
  for (const pid of spawnSync("pgrep", ["-f", `enable-processes -p ${p.dir}/`], { encoding: "utf8" }).stdout.trim().split("\n").filter(Boolean)) try { process.kill(-Number(pid), "SIGKILL"); } catch {}
  p.stop();
}
