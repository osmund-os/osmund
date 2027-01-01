#!/usr/bin/env node
// SPDX-License-Identifier: MIT
// The Bluetooth page in the phone's real session, with the real osmund-bluetooth and a pretend BlueZ on a bus of its
// own, in a compositor nobody sees. No real radio, no sound, nothing of the running desktop.
//   test-phone-bluetooth.mjs <osmund-shell> <osmund-bluetooth> [osmund | ios | android]
//   SWAY=path  PICTURES=folder  HALF=1 (only the lower half of the screen is used)
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { Phone, REPO, sleep, which } from "./lib/phone-rig.mjs";

const shell = process.argv[2] || which("osmund-shell"), bin = process.argv[3] && path.resolve(process.argv[3]), sway = process.env.SWAY || which("sway");
if (!shell || !bin || !sway) { console.log("SKIP: needs osmund-shell, osmund-bluetooth and sway"); process.exit(); }
const half = !!process.env.HALF;
const probe = `    IpcHandler { target: "b"
        function now(): string { return JSON.stringify({ panel: root.panel, page: bluePanel.chosen, ask: root.blue.ask, near: root.blue.near.map(d => d.name), devices: root.blue.devices, on: root.blue.on, searching: root.blue.searching, open: root.blue.page, trouble: bluePanel.trouble, naming: bluePanel.naming, name: root.blue.name, keys: root.keysShown, locked: root.locked, outputs: root.blue.outputs }); }
        function back(): void { root.goBack(); }
        function lock(on: bool): void { root.locked = on; }
        function type(what: string): void { codeBox_().type(what); }
        function codeBox_(): var { return bluePanel.boxes()[0]; }
        function app(wanted: bool): void { root.panel = ""; root.openApps = [{ id: 1, app: "foot", title: "x", front: true }]; root.keysWanted = wanted; }
        function slide(y: int): void { bluePanel.slide(y); }
    }
`;
const bus = `<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-BUS Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>session</type><listen>unix:path=@DIR@/bus</listen><auth>EXTERNAL</auth><policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>`;
const node = (id, props) => ({ id, type: "PipeWire:Interface:Node", info: { props: { "media.class": "Audio/Sink", ...props } } });
const sinks = JSON.stringify([{ id: 30, props: { "metadata.name": "default" }, metadata: [{ key: "default.audio.sink", value: { name: "bluez_output.1" } }] },
  node(41, { "node.name": "alsa_output.x", "osmund.phone-speakers": "true" }), node(42, { "node.name": "bluez_output.1", "node.description": "x", "api.bluez5.address": "02:00:00:00:00:01" })]);

async function run(style) {
  const up = [], did = [];
  const name = half ? style + "-half" : style;
  const p = await Phone.start(shell, sway, { style, probe, ready: /home/,
    safe: half ? JSON.stringify({ displays: [{ id: "*", enabled: true, choice: "beside", dead_zones: [{ x: 0, y: 0, width: 480, height: 520 }] }] }) : undefined,
    files: { "bus.conf": bus, "sinks": sinks, "bin/pw-dump": "#!/bin/sh\ncat @DIR@/sinks\n", "bin/rfkill": "#!/bin/sh\nexit 0\n", "lib/volume": "#!/bin/sh\necho '{\"media\":60,\"ringer\":70,\"call\":100,\"alarm\":80,\"silent\":false}'\n",
      "lib/bluetooth": `#!/bin/sh\nwhile [ ! -S @DIR@/bus ]; do sleep 0.1; done\nexec ${bin} "$@"\n`, ".config/osmund/look": style === "ios" ? "light\n" : "dark\n" },
    env: { DBUS_SYSTEM_BUS_ADDRESS: "unix:path=@DIR@/bus", OSMUND_HELPERS: "@DIR@/lib", OSMUND_INPUT_SYS: "@DIR@/none", OSMUND_BLUETOOTH_HELPER: "@DIR@/lib/bluetooth" },
    change: dir => {
      const f = path.join(dir, "core/ui/quickshell/panels/PhoneBluetooth.qml"), t = fs.readFileSync(f, "utf8");
      fs.writeFileSync(f, t.replace("    id: blu\n", "    id: blu\n    function boxes() { return [codeBox, nameBox]; }\n    function slide(y) { scroller.contentY = Math.max(0, Math.min(y, scroller.contentHeight - scroller.height)); }\n"));
    } });
  // The bus gets nothing of any session but its own folder, not even the compositor nobody sees
  const { WAYLAND_DISPLAY: _, ...alone } = p.env;
  assert.ok(alone.XDG_RUNTIME_DIR.startsWith("/tmp/"), "never in a real session");
  const own = (cmd, args, stdio) => { const c = spawn(cmd, args, { env: alone, stdio }); up.push(c); return c; };
  const t = p.target("b"), now = () => { for (let k = 0; ; k++) { const said = t("now"); if (said || k > 5) return JSON.parse(said); } };
  const until = async (test, what) => { let n; await p.until(() => test(n = now()), `${name}: ${what}: ${JSON.stringify(now())} ${JSON.stringify(did.slice(-4))}`, 12000); return n; };
  const picture = async what => { if (process.env.PICTURES) { await sleep(600); await p.until(() => p.picture(`${process.env.PICTURES}/${name}-${what}.png`), "a picture", 15000); } };
  const find = id => p.tree().nodes.find(n => n.id === id);
  const press = async id => { await p.until(() => find(id), `${name}: ${id} is there`); const n = find(id); assert.ok(n.h >= 48 && n.w >= 48, `${id} is big enough: ${n.w}x${n.h}`); if (half) assert.ok(n.y >= 520 && n.y + n.h <= 1040, `${id} is on the good half: ${n.y}`); await p.finger.tap(Math.round(n.x + n.w / 2), Math.round(n.y + n.h / 2)); await sleep(150); };
  try {
    own("dbus-daemon", ["--nofork", `--config-file=${p.dir}/bus.conf`], "ignore");
    await p.until(() => fs.existsSync(p.dir + "/bus"), "a bus");
    const radio = own("python3", [REPO + "/os/mobile/tests/lib/pretend_bluez.py"], ["pipe", "pipe", "ignore"]);
    let rest = "";
    radio.stdout.on("data", d => { rest += d; const l = rest.split("\n"); rest = l.pop(); for (const x of l) did.push(JSON.parse(x)); });
    const say = q => radio.stdin.write(JSON.stringify(q) + "\n");
    const heard = (test, what) => p.until(() => did.some(test), `${name}: ${what}: ${JSON.stringify(did.slice(-6))}`);
    await until(n => n.on, "Bluetooth is there");
    p.tools();
    say({ do: "add", id: "01", name: "Headphones", class: 0x240404, paired: true, trusted: true });
    say({ do: "add", id: "02", name: "Keyboard", class: 0x2540, pair: "show" });
    say({ do: "add", id: "03", name: "Car", class: 0x340408, pair: "confirm" });
    say({ do: "add", id: "04", name: "Watch\u202e <b>one</b>", class: 0x704 });
    say({ do: "add", id: "05", name: "Old speaker", class: 0x240414, pair: "pin" });
    say({ do: "set", id: "01", Connected: true });
    say({ do: "battery", id: "01", percent: 80 });
    say({ do: "stream", id: "01", on: false });
    await until(n => n.devices.length === 1 && n.outputs.length === 2, "headphones");
    assert.ok(!now().open && !did.some(d => d.search), "nothing is looked for yet");

    // ---- The pull-down's switch: held, it opens the page. A tap is on or off
    p.call("go", "shade");
    const key = style === "ios" ? "round-bluetooth" : "tile-bluetooth";
    await p.until(() => find(key), "the switch");
    await picture("pull-down");
    const s = find(key);
    p.finger.move(Math.round(s.x + s.w / 2), Math.round(s.y + s.h / 2));
    await sleep(60);
    p.finger.button(true);
    await p.until(() => p.call("at") === "bluetooth", `${name}: held, it opens the page`);
    p.finger.button(false);
    let n = await until(n => n.panel === "bluetooth" && n.open && n.searching && n.near.length === 4, "the page");
    assert.equal(n.on, true, "holding doesn't switch it off");
    assert.deepEqual(n.near, ["Keyboard", "Car", "Watch <b>one</b>", "Old speaker"]);
    await heard(d => d.set === "Discoverable" && d.to === true, "to be found");
    await picture("page");
    await press("device-dev_02_00_00_00_00_01");
    await until(n => n.page !== "", "its buttons");
    await picture("device");
    await press("device-forget");
    await picture("forget");
    await press("confirm-no");
    t("back");
    await until(n => n.page === "" && n.panel === "bluetooth", "Back closes what was open");

    // ---- A number to compare
    const near = id => `near-dev_02_00_00_00_00_${id}`;
    const pair = async id => { for (const y of [0, 200, 400, 600]) { t("slide", y); await sleep(120); const f = find(near(id)); if (f && f.y > (half ? 570 : 60) && f.y + f.h < 980) break; } await press(near(id)); await until(n => n.ask && n.ask.kind === "pair", "first a question"); };
    await pair("03");
    await picture("ask");
    assert.ok(!did.some(d => d.pair), "nothing yet");
    await press("pair-yes");
    n = await until(n => n.ask && n.ask.kind === "confirm", "the number");
    assert.equal(n.ask.code, "042917");
    await picture("number");
    await press("pair-yes");
    await until(n => n.ask === null && n.devices.some(d => d.name === "Car" && d.connected), "the car");
    // ---- A code to type on the keyboard. Back is a no
    await pair("02");
    await press("pair-yes");
    await until(n => n.ask && n.ask.kind === "show" && n.ask.typed === 3, "a code to type");
    await picture("show");
    t("back");
    await until(n => n.ask === null && n.panel === "bluetooth", "Back is a no");
    await heard(d => d.cancelled === "02", "given up");
    // ---- A code to type here
    await pair("05");
    await press("pair-yes");
    await until(n => n.ask && n.ask.kind === "pin", "a code to type here");
    t("type", "0000");
    await picture("code");
    await press("pair-yes");
    await heard(d => d.agreed === "05" && d.code === "0000", "the code");
    await until(n => n.ask === null, "done");
    // ---- Someone else begins
    say({ do: "ask", id: "04", what: "RequestAuthorization" });
    await until(n => n.ask && n.ask.theirs, "they want to");
    await picture("theirs");
    // ---- Locking says no, and closes everything
    t("lock", "true");
    await heard(d => d.asked === "04" && d.yes === false, "locked is no");
    await until(n => n.ask === null && !n.open, "closed");
    await p.until(() => did.filter(d => d.set === "Discoverable").pop().to === false && did.filter(d => "search" in d).pop().search === false, "not to be found");
    say({ do: "ask", id: "04", what: "RequestConfirmation", code: 5 });
    await p.until(() => did.filter(d => d.asked === "04").length === 2, "asked again");
    assert.ok(!did.some(d => d.asked === "04" && d.yes), "nothing pairs while it is locked");
    assert.equal(now().ask, null);
    t("lock", "false");

    // ---- The name, from Settings, and Back to it
    p.call("go", "settings");
    await picture("settings");
    await press("settings-row-bluetooth");
    await until(n => n.panel === "bluetooth" && n.open, "from Settings");
    t("slide", "2000");
    await sleep(300);
    await press("bluetooth-name");
    await until(n => n.naming, "a box");
    await picture("name");
    t("back");
    t("back");
    await until(n => n.panel === "settings" && !n.open, "Back to Settings");

    // ---- A real keyboard: ours stays away from apps
    t("app", "true");
    await until(n => n.keys, "our keyboard");
    say({ do: "add", id: "06", name: "Keys", class: 0x2540, paired: true, connected: true });
    await until(n => !n.keys, "away while a real one is there");
    say({ do: "set", id: "06", Connected: false });
    await until(n => n.keys, "and back");
    // The screen goes dark with the page open
    p.call("go", "bluetooth");
    await until(n => n.open, "open once more");
    p.write("buttons.json", { seq: 9, screen_off: true, event: "power" });
    await until(n => !n.open, "a dark screen looks for nothing");
    assert.ok(!/Error|TypeError|not defined|Cannot/.test(p.log("shell.log")), p.log("shell.log"));
    console.log(`OK: Bluetooth page, ${name}`);
  } finally {
    for (const c of up) c.kill("SIGKILL");
    p.stop();
  }
}

const only = process.argv[4];
if (only) await run(only);
else {
  const codes = await Promise.all(["osmund", "ios", "android"].map(s => new Promise(done => spawn(process.execPath, [new URL(import.meta.url).pathname, shell, bin, s], { stdio: "inherit" }).on("exit", done))));
  process.exit(codes.some(c => c) ? 1 : 0);
}
