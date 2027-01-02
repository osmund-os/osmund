#!/usr/bin/env node
// SPDX-License-Identifier: MIT
// A dark phone is quiet: the shell hardly wakes, tells phone-apps, switches the display off only where that was asked
// for, and on again for the power button and for an alarm. And Settings, Battery asks for what was tapped.
//   test-phone-dark.mjs <osmund-shell> [sway]
import fs from "node:fs";
import path from "node:path";
import { Phone, sleep, which } from "./lib/phone-rig.mjs";

const [shell, sway = which("sway")] = process.argv.slice(2);
if (!shell || !sway) { console.log("skipped: needs osmund-shell and sway"); process.exit(0); }
const check = (ok, what) => { if (!ok) throw new Error(what); console.log("ok", what); };
const clock = (more = {}) => ({ alarms: [], offset: 0, city: "", next: null, timers: [], stopwatch: { since: null, before: 0, laps: [] }, cities: [], sounds: [], missed: [], rings: [], ...more });
const wait600 = "#!/bin/sh\nexec sleep 600\n";
const used = { ok: true, rows: [{ id: "firefox", app: true, name: "Firefox", seconds: 90, dark_seconds: 5, share: 90, choice: "normal" }, { id: "kernel", app: false, name: "Linux itself", seconds: 10, dark_seconds: 1, share: 10 }] };
const files = {
  "clock.json": JSON.stringify(clock()),
  "assistant.json": JSON.stringify({ phase: "idle", words: "", answer: "", sign: "", settings: {}, engines: [], models: [], card: null, level: 0 }),
  "lib/assistant": wait600, "lib/inbox": wait600, "lib/keyboard": wait600,
  "lib/phone-apps": "#!/bin/sh\necho \"$@\" >> @DIR@/apps\n",
  "bin/swaymsg": "#!/bin/sh\necho \"$@\" >> @DIR@/sway\n",
  "lib/battery": "#!/bin/sh\necho '{\"present\":true,\"percent\":50,\"charging\":false,\"full\":false,\"minutes\":null,\"health\":null,\"temp\":20}'\n",
  "lib/battery-use": `#!/bin/sh\nread -r q; echo "$q" >> @DIR@/battery\necho '${JSON.stringify(used)}'\n`,
};
const probe = `    IpcHandler { target: "d"
        function real(): string { root.realOff = true; return "ok"; }
        function dark(): string { return root.dark + " " + Theme.awake; }
    }
`;
const p = await Phone.start(shell, sway, { view: "home", files, probe });
try {
  const d = p.target("d"), pid = p.up[1].pid;
  const said = name => { try { return fs.readFileSync(path.join(p.dir, name), "utf8").trim().split("\n"); } catch { return []; } };
  const forget = name => fs.rmSync(path.join(p.dir, name), { force: true });
  const wakes = () => +/^voluntary_ctxt_switches:\s+(\d+)/m.exec(fs.readFileSync(`/proc/${pid}/status`, "utf8"))[1];
  let seq = 10;
  const screen = off => p.write("buttons.json", { seq: ++seq, screen_off: off, event: "power" });

  screen(true);
  await p.until(() => d("dark") === "true false", "the screen is dark and nothing blinks");
  await p.until(() => said("apps").includes("dark"), "phone-apps is told");
  await sleep(2500);
  check(!said("sway").some(l => l.includes("power")), "the display is not switched off unless that was asked for");
  const before = wakes();
  // What every script on the phone does all day must not wake the shell
  for (let n = 0; n < 50; n++) { fs.writeFileSync("/dev/null", "x"); await sleep(100); }
  const rate = (wakes() - before) / 5;
  check(rate < 6, `it hardly wakes in the dark: ${rate.toFixed(1)} times a second`);

  screen(false);
  await p.until(() => said("apps").includes("light"), "phone-apps is told that it is lit");
  check(d("dark") === "false true", "the screen is on");

  d("real");
  screen(true);
  await p.until(() => said("sway").includes("output * power off"), "asked for, the display is switched off");
  screen(false);
  await p.until(() => said("sway").at(-1) === "output * power on", "and on");
  forget("sway");
  screen(true);
  await p.until(() => d("dark") === "true false", "dark again");
  screen(false);
  await sleep(2200);
  check(!said("sway").includes("output * power off") && said("sway").at(-1) === "output * power on", "a quick second press never ends in off");
  forget("sway");
  screen(true);
  await p.until(() => said("sway").includes("output * power off"), "off once more");
  p.write("clock.json", clock({ rings: [{ kind: "alarm", id: 1, label: "", time: "07:00", at: Date.now(), quiet: false }] }));
  await p.until(() => said("sway").at(-1) === "output * power on", "an alarm lights it");
  p.write("clock.json", clock());

  await p.until(() => d("dark") === "true false", "dark after the alarm");
  screen(false);
  const asked = () => said("battery").map(l => JSON.parse(l));
  p.call("look", "none");
  p.call("page", "battery");
  await p.until(() => asked().some(a => a.cmd === "use"), "Battery asks what was used");
  await sleep(600);
  check(p.call("at") === "locked", "the phone stayed locked through all of it");
} finally { p.stop(); }

const q = await Phone.start(shell, sway, { view: "home", files });
try {
  q.call("page", "battery");
  const last = () => { try { return fs.readFileSync(path.join(q.dir, "battery"), "utf8").trim().split("\n").at(-1); } catch { return ""; } };
  await q.until(() => last() !== "", "the page asks");
  // The first app opens its choices, and the third is tapped. On a busy computer the list may come after a tap
  await q.until(async () => {
    await q.finger.tap(200, 290);
    await sleep(1000);
    await q.finger.tap(390, 345);
    await sleep(1000);
    return last().includes("choose");
  }, "a choice can be tapped", 30000);
  await q.until(() => last() === '{"cmd":"choose","app":"firefox","how":"frozen"}', "Always frozen is asked for when it is tapped");
  console.log("ok a tap chooses");
} finally { q.stop(); }
console.log("OK: a dark phone");
process.exit(0);
