#!/usr/bin/env node
// SPDX-License-Identifier: MIT
// First-time setup from the first page to the last, with a stand-in for the helper that makes changes, in a compositor
// nobody sees. Then the same page on a phone that is set up: nothing of it may show.
//   test-phone-setup.mjs <osmund-shell>     SWAY=path  PICTURES=folder
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { Phone, REPO, sleep, which } from "./lib/phone-rig.mjs";

const shell = process.argv[2] || which("osmund-shell"), sway = process.env.SWAY || which("sway");
if (!shell || !sway) { console.log("SKIP: needs osmund-shell and sway"); process.exit(); }
const probe = `    IpcHandler { target: "t"
        function at(): string { return root.done ? "done" : root.page ? root.page.at : ""; }
        function say(): string { return root.page ? root.page.heading + " | " + root.page.message + " | " + root.page.busy + " | " + root.page.simText : ""; }
        function type(t: string): void { root.page.typed(t); }
        function pin(t: string): void { root.page.pin = t; }
        function back(): void { root.page.back(); }
    }
`;
const helper = `#!/bin/sh
what=$1; body=$(cat); echo "$what $body" >> @DIR@/setup-asked
case $what in
  wifi-list) echo '{"ok":true,"networks":[{"ssid":"Home","signal":80,"secure":true},{"ssid":"Cafe","signal":30,"secure":false}]}' ;;
  sim) echo '{"ok":true,"state":"ready","operator":"Lebara"}' ;;
  create) case $body in *1111*) echo '{"ok":false,"error":"That PIN is too easy to guess"}' ;; *) echo '{"ok":true,"user":"sam","fingerprint":false}' ;; esac ;;
  *) echo '{"ok":true}' ;;
esac
`;
const files = { "bin/sudo": '#!/bin/sh\nshift\nexec "$@"\n', "lib/setup-helper": helper, "setup-done": "1\n" };
const env = (dir, done) => ({ OSMUND_MENU_FILE: REPO + "/os/linux/overlay/usr/share/obuntu/menu/obuntu-menu.json", OSMUND_SETUP_HELPER: dir + "lib/setup-helper", OSMUND_SETUP_DONE: done });
const start = done => Phone.start(shell, sway, { entry: "phone-setup.qml", probe, files, env: env("@DIR@/", done), ready: /welcome|done/ });
let shots = 0;
const p = await start("@DIR@/not-there");
try {
  p.tools();
  const at = async (where, what) => { await p.until(() => p.call("at") === where, `${what || where}, at ${p.call("at")}: ${p.call("say")}`, 15000); await sleep(400); if (process.env.PICTURES) p.picture(`${process.env.PICTURES}/setup-${String(shots++).padStart(2, "0")}-${where}.png`); };
  const press = async id => { const n = p.tree().nodes.find(n => n.id === id); assert.ok(n, `${id} is on ${p.call("at")}`); assert.ok(n.h >= 48, `${id} is big enough: ${n.h}`); p.press(id); await sleep(300); };
  const next = async where => { await press("setup-next"); await at(where); };
  await at("welcome");
  await next("language"); await press("lang-cy_GB.UTF-8");
  await next("screen"); await press("screen-bottom"); await sleep(600);
  const low = p.tree().nodes.find(n => n.id === "setup-next");
  assert.ok(low.y + low.h <= 520, "a broken bottom half: the buttons move to the good half");
  await press("screen-none"); await sleep(600);
  await next("sim"); await p.until(() => p.call("say").includes("It works: Lebara"), "the SIM is named");
  await next("wifi"); await p.until(() => p.tree().nodes.some(n => n.id === "wifi-0"), "networks"); await press("wifi-0"); p.call("type", "secret-pass"); await press("setup-next");
  await at("name"); await press("setup-next"); assert.match(p.call("say"), /Enter a name/);
  p.call("type", "Sam Hill"); await next("pin");
  p.call("pin", "12"); await press("setup-next"); assert.match(p.call("say"), /at least 4/);
  p.call("pin", "1111"); await press("setup-next"); p.call("pin", "1111"); await press("setup-next");
  await p.until(() => p.call("say").includes("too easy"), "a PIN the phone refuses is asked for again");
  p.call("pin", "4826"); await press("setup-next"); p.call("pin", "4827"); await press("setup-next"); assert.match(p.call("say"), /didn't match/);
  p.call("pin", "4826"); await press("setup-next"); p.call("pin", "4826"); await press("setup-next");
  await at("look"); await press("style-android"); await press("look-light");
  await next("privacy"); await press("privacy-location"); await press("privacy-microphone");
  await next("ai");
  await next("apps"); await press("app-zen"); await press("app-brave"); await press("app-zen");
  p.call("back"); await at("ai", "Back"); await press("ai-on"); await next("apps");
  await next("review");
  for (const [id, v] of [["language", "Cymraeg (Welsh)"], ["wi-fi", "Home"], ["look", "Android, light"], ["privacy", "Location on, camera on, microphone off"], ["apps", "Brave"]]) assert.equal(p.tree().nodes.find(n => n.id === "review-" + id).name.split(", ").slice(1).join(", "), v, id);
  const asked = () => fs.readFileSync(path.join(p.dir, "setup-asked"), "utf8").trim().split("\n").map(l => [l.split(" ")[0], JSON.parse(l.slice(l.indexOf(" ") + 1) || "{}")]);
  assert.ok(!asked().some(a => a[0] === "finish"), "nothing ends before Finish is pressed");
  await press("setup-next"); await p.until(() => asked().some(a => a[0] === "finish"), "finish");
  const said = Object.fromEntries(asked());
  assert.deepEqual(said["wifi-connect"], { ssid: "Home", password: "secret-pass" });
  assert.deepEqual([said.create.name, said.create.pin, said.create.locale], ["Sam Hill", "4826", "cy_GB.UTF-8"]);
  const { screen, ...rest } = said.finish;
  assert.deepEqual(rest, { theme: "light", style: "android", privacy: { location: true, camera: true, microphone: false }, ai: true, apps: ["brave"] });
  assert.deepEqual([screen.enabled, screen.dead_zones], [false, []]);
  console.log("OK: setup, from the first page to the last");
} finally { p.stop(); }
const q = await start("@DIR@/setup-done");
try {
  await sleep(1000);
  q.tools();
  assert.equal(q.call("at"), "done");
  assert.ok(!q.tree().nodes.some(n => n.press), "a phone that is set up has nothing to press here");
  assert.ok(!fs.existsSync(path.join(q.dir, "setup-asked")), "and nothing was asked");
  console.log("OK: never on a phone that is set up");
} finally { q.stop(); }
