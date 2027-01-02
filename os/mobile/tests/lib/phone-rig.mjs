// SPDX-License-Identifier: MIT
// The phone's real session in a compositor nobody sees, for tests. Never touches a phone or the desktop: its
// own home, its own runtime folder, no bus, and stand-ins for every helper that could reach hardware.
import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

export const REPO = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../../../..");
export const W = 480, H = 1040;

// Whoever runs this may be at a desktop that is in use. A bus, an app or a compositor that is started with that desktop's
// folder or screen works on it: a portal once took its documents away. So a test forgets where that is, before anything
// starts, and nothing is started with an environment that still knows
const LIVE = ["WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DISPLAY", "HYPRLAND_INSTANCE_SIGNATURE", "SWAYSOCK", "I3SOCK", "DBUS_SESSION_BUS_ADDRESS", "DBUS_STARTER_ADDRESS"];
for (const k of LIVE) delete process.env[k];
const away = fs.mkdtempSync("/tmp/odmg-own-");                       // 0700
process.env.XDG_RUNTIME_DIR = away;
process.on("exit", () => fs.rmSync(away, { recursive: true, force: true }));
export function apart(env) {
  const run = env.XDG_RUNTIME_DIR ? fs.realpathSync(env.XDG_RUNTIME_DIR) : "";
  if (!run || /^\/run(\/|$)/.test(run)) throw new Error("refused: XDG_RUNTIME_DIR has to be a folder of the test's own, and is " + (run || "not set"));
  if (!env.HOME || fs.realpathSync(env.HOME) === fs.realpathSync(os.userInfo().homedir)) throw new Error("refused: HOME has to be the test's own");
  if (/\/run\/user\//.test(env.DBUS_SESSION_BUS_ADDRESS || "")) throw new Error("refused: that is the desktop's own bus");
  return env;
}
/** A bus that can start nothing: it has no service folders, so no app on it brings up a portal. */
export async function privateBus(dir) {
  const address = `unix:path=${dir}/bus`;
  fs.writeFileSync(dir + "/bus.conf", `<busconfig><type>session</type><listen>${address}</listen><policy context="default"><allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/></policy></busconfig>`);
  const bus = spawn("dbus-daemon", [`--config-file=${dir}/bus.conf`, "--nofork", "--nopidfile"], { stdio: "ignore", env: apart({ PATH: "/usr/bin:/bin", HOME: dir, XDG_RUNTIME_DIR: dir }) });
  for (let n = 0; !fs.existsSync(dir + "/bus"); n++) { if (n > 100) throw new Error("no bus"); await sleep(30); }
  return { address, stop: () => bus.kill("SIGKILL") };
}
export const sleep = ms => new Promise(r => setTimeout(r, ms));
export const which = name => (process.env.PATH || "").split(":").map(d => path.join(d, name)).find(f => fs.existsSync(f));

// What a test may ask of the session, over the shell's own socket
const PROBE = `    IpcHandler { target: "t"
        function at(): string { return (root.locked ? "locked" : root.panel === "" ? "home" : root.panel === "settings" && settingsPanel.page !== "root" ? settingsPanel.page : root.panel); }
        function go(p: string): string { root.panel = p; return "ok"; }
        function page(p: string): string { root.panel = "settings"; settingsPanel.page = p; return "ok"; }
        function look(p: string): string {
            if (p === "power") root.buttonAction("menu");
            else if (p === "volume") { root.volumeAll = false; root.volumeBar = "media"; }
            else if (p === "volumes") root.volumeAll = true;
            else if (p === "hud") { root.hudText = "Screenshot saved in Pictures"; root.hudLevel = -1; }
            else if (p === "pin") lockPanel.pinOpen = true;
            else if (p === "assist") root.assistOpen = true;
            else if (p === "sign") { root.assistOpen = false; root.assistBusy = true; root.assistSign = "Reading"; }
            else if (p === "using") { root.assistOpen = false; root.assistBusy = true; root.assistWorking = true; root.assistUsing = true; helper.sign = "Tapping \u201cShow more of these\u201d"; }
            else if (p === "yours") { look("using"); helper.yours = "You touched the screen, so I stopped"; root.assistYours = true; }
            else if (p === "keys") { root.keysCalled = true; }
            else if (p === "lock") root.locked = true;
            else if (p === "none") { root.sheet = null; root.volumeBar = ""; root.volumeAll = false; root.hudText = ""; root.assistBusy = false; root.assistUsing = false; root.assistYours = false; root.assistWorking = false; root.assistOpen = false; root.keysCalled = false; root.panel = ""; }
            return "ok";
        }
        function mark(): string { root.panel = ""; damage.start(); return "ok"; }
        function flip(): string { damage.flip(); return "ok"; }
        function presses(): string { return JSON.stringify(usingBar.presses.map(b => ({ x: DisplaySafeArea.left + b.x, y: usingWin.margins.top + b.y, w: b.width, h: b.height }))); }
        function covers(): string { return JSON.stringify(root.covers()); }
        function asking(): string { return String(damage.asking); }
        function zones(): string { return damage.zones.map(z => [z.x, z.y, z.width, z.height].join(" ")).join("; "); }
        function keysCut(): string { return String(keys.cells.filter(c => c.y + c.h > keys.height).length); }
        function usable(): string { return String(damage.usable); }
        function saved(): string { return DisplaySafeArea.saved.dead_zones.length + " " + DisplaySafeArea.saved.enabled; }
        function good(): string { return [DisplaySafeArea.left, DisplaySafeArea.top, DisplaySafeArea.partW, DisplaySafeArea.partH].join(","); }
    }
`;

const word = n => { const b = Buffer.alloc(4); b.writeUInt32LE(n >>> 0); return b; };

/** One pointer, over the Wayland wire. */
class Finger {
  static async on(file) {
    const f = new Finger(), s = f.s = net.connect(file);
    f.send(1, 1, word(2));                                           // get_registry
    f.send(1, 0, word(3));                                           // sync
    const names = {};
    let buf = Buffer.alloc(0);
    await new Promise((done, bad) => {
      s.on("error", bad);
      s.on("data", d => {
        buf = Buffer.concat([buf, d]);
        while (buf.length >= 8) {
          const obj = buf.readUInt32LE(0), size = buf.readUInt16LE(6), op = buf.readUInt16LE(4);
          if (buf.length < size) break;
          const body = buf.subarray(8, size);
          if (obj === 2 && op === 0) names[body.toString("latin1", 8, 8 + body.readUInt32LE(4) - 1)] = body.readUInt32LE(0);
          buf = buf.subarray(size);
          if (obj === 3) done();
        }
      });
    });
    s.on("error", () => {});
    const kind = Buffer.from("zwlr_virtual_pointer_manager_v1\0"), pad = Buffer.alloc((4 - kind.length % 4) % 4);
    f.send(2, 0, word(names["zwlr_virtual_pointer_manager_v1"]), word(kind.length), kind, pad, word(1), word(4));
    f.send(4, 0, word(0), word(5));                                  // create_virtual_pointer
    return f;
  }
  send(obj, op, ...parts) { const b = Buffer.concat(parts); this.s.write(Buffer.concat([word(obj), word(((b.length + 8) << 16 | op)), b])); }
  move(x, y) { this.send(5, 1, word(Date.now()), word(x), word(y), word(W), word(H)); this.send(5, 4); }
  button(down) { this.send(5, 2, word(Date.now()), word(0x110), word(down ? 1 : 0)); this.send(5, 4); }
  async swipe(x, y, toX, toY) {
    this.move(x, y);
    await sleep(50);
    this.button(true);
    for (let k = 1; k <= 6; k++) { await sleep(20); this.move(x + (toX - x) * k / 6, y + (toY - y) * k / 6); }
    this.button(false);
  }
  tap(x, y) { return this.swipe(x, y, x, y); }
}

export class Phone {
  /** opts: style, view ("home" or "locked"), safe (what is in display-safe-areas.json, as text), probe (more to ask the
   *  session), files (by name in its folder; @DIR@ is that folder), change (is given the folder, to add to its pages), env, high (of the screen, when it is not a whole phone),
   *  entry (another page than the session), keeper (osmund-update, which then starts the shell and can change it) */
  static async start(shell, sway, opts) {
    const p = new Phone(), dir = p.dir = fs.mkdtempSync("/tmp/odmg-");
    // Everything below gets this folder as its home and runtime folder, and nothing of the desktop's environment
    if (fs.realpathSync(dir).startsWith("/run/user")) throw new Error("not in a real session's folder");
    fs.chmodSync(dir, 0o700);
    if (fs.realpathSync(dir).startsWith("/run/user")) throw new Error("not where the desktop's own session lives");
    p.shell = shell;
    p.up = [];
    for (const how of ["SIGTERM", "SIGINT"]) process.once(how, () => { p.stop(); process.exit(1); });
    const qs = path.join(dir, "core/ui/quickshell");
    fs.cpSync(path.join(REPO, "core/ui/quickshell"), qs, { recursive: true });
    p.lib = path.join(dir, "lib");
    for (const f of fs.readdirSync(qs, { recursive: true })) {
      if (!f.endsWith(".qml")) continue;
      const file = path.join(qs, f);
      fs.writeFileSync(file, fs.readFileSync(file, "utf8").replaceAll("/usr/lib/osmund/", p.lib + "/").replaceAll("/run/osmund/", dir + "/"));
    }
    p.main = path.join(qs, opts.entry || "phone-session.qml");
    fs.writeFileSync(p.main, fs.readFileSync(p.main, "utf8").replace("    id: root\n", "    id: root\n" + (opts.entry ? "" : PROBE) + (opts.probe || "")));
    if (opts.change) opts.change(dir);
    const stub = (d, name, text) => { fs.mkdirSync(d, { recursive: true }); fs.writeFileSync(path.join(d, name), text, { mode: 0o755 }); };
    for (const name of ["swaymsg", "systemctl", "sudo", "pkill", "fprintd-list", "fprintd-verify", "nmcli", "tailscale", "pactl", "wpctl", "firefox", "notify-send"]) stub(dir + "/bin", name, "#!/bin/sh\nexit 1\n");
    // The telephone writes down what it was asked, and does nothing
    stub(p.lib, "telephony", `#!/bin/sh\n[ "$1" = watch ] && exec sleep 600\nread -r q; echo "$q" >> ${dir}/asked; echo '{"ok":true,"contacts":[],"threads":[],"groups":[],"country":"GB"}'\n`);
    stub(p.lib, "bluetooth", "#!/bin/sh\nexec sleep 600\n");
    stub(p.lib, "clock", "#!/bin/sh\nexec sleep 600\n");
    stub(p.lib, "notify", "#!/bin/sh\n[ \"$1\" = watch ] && exec sleep 600\necho '{\"ok\":false,\"error\":\"\"}'\n");
    fs.mkdirSync(dir + "/.config/osmund", { recursive: true });
    fs.writeFileSync(dir + "/.config/osmund/mobile-layout.json", JSON.stringify({ layout: opts.style || "osmund" }));
    if (opts.safe !== undefined) fs.writeFileSync(p.safeFile = dir + "/.config/osmund/display-safe-areas.json", opts.safe);
    p.safeFile = dir + "/.config/osmund/display-safe-areas.json";
    p.write("buttons.json", { seq: 1, screen_off: false, event: "start" });
    for (const [name, text] of Object.entries(opts.files || {})) { const f = path.join(dir, name); fs.mkdirSync(path.dirname(f), { recursive: true }); fs.writeFileSync(f, text.replaceAll("@DIR@", dir), { mode: 0o755 }); }
    p.env = { HOME: dir, USER: "nobody", PATH: `${dir}/bin:/usr/bin:/bin`, XDG_RUNTIME_DIR: dir, LANG: "en_GB.UTF-8", OSMUND_FORM: "phone",
      OSMUND_PHONE_VIEW: opts.view || "home", OSMUND_SHELL_DISPLAY: "direct", OSMUND_BRAND_DIR: REPO + "/core/brand",
      OSMUND_TELEPHONY_HELPER: p.lib + "/telephony", OSMUND_CLOCK_HELPER: p.lib + "/clock",
      WLR_BACKENDS: "headless", WLR_LIBINPUT_NO_DEVICES: "1", WLR_RENDERER: "pixman", DBUS_SESSION_BUS_ADDRESS: "unix:path=/nonexistent", ...opts.env };
    for (const k of Object.keys(p.env)) p.env[k] = p.env[k].replaceAll("@DIR@", dir);
    apart(p.env);
    fs.writeFileSync(dir + "/sway.conf", `output HEADLESS-1 mode ${W * 3}x${(opts.high || H) * 3} scale 3\noutput HEADLESS-1 bg #305030 solid_color\nxwayland disable\ndefault_border none\n`);
    p.run(sway, ["-c", dir + "/sway.conf"], "sway.log");
    const found = re => fs.readdirSync(dir).find(f => re.test(f));
    for (let n = 0; !(found(/^wayland-\d+$/) && found(/^sway-ipc/)); n++) { if (n > 100) throw new Error("no compositor: " + p.log("sway.log")); await sleep(50); }
    p.env.WAYLAND_DISPLAY = found(/^wayland-\d+$/);
    p.ipcFile = path.join(dir, found(/^sway-ipc/));
    if (opts.keeper) {
      // What the phone has under its root, as far as the keeper looks
      fs.mkdirSync(dir + "/root/usr/share/osmund/mobile", { recursive: true });
      fs.symlinkSync(qs, dir + "/root/usr/share/osmund/mobile/quickshell");
      Object.assign(p.env, { SWAYSOCK: p.ipcFile, OSMUND_UPDATE_ROOT: dir + "/root", OSMUND_SHELL: shell });
      p.keeper = p.run(opts.keeper, ["shell"], "shell.log");
    } else p.run(shell, ["--enable-processes", "-p", p.main], "shell.log");
    await p.until(() => (opts.ready || /home|locked/).test(p.call("at")), "the session starts", 40000);
    await sleep(700);                                                // the first frames
    p.finger = await Finger.on(path.join(dir, p.env.WAYLAND_DISPLAY));
    return p;
  }
  run(cmd, args, log) { const out = fs.openSync(path.join(this.dir, log), "w"), c = spawn(cmd, args, { env: this.env, stdio: ["ignore", out, out] }); this.up.push(c); return c; }
  log(name) { try { return fs.readFileSync(path.join(this.dir, name), "utf8").slice(-3000); } catch { return ""; } }
  call(...args) { return spawnSync(this.shell, ["-p", this.main, "ipc", "call", "t", ...args], { env: this.env, encoding: "utf8", timeout: 20000 }).stdout.trim(); }
  /** The functions of another IpcHandler, one a test brought along. */
  target(name) { return (...a) => spawnSync(this.shell, ["-p", this.main, "ipc", "call", name, ...a], { env: this.env, encoding: "utf8", timeout: 20000 }).stdout.trim(); }
  async until(test, what, ms = 8000) {
    for (const end = Date.now() + ms; Date.now() < end; await sleep(40)) if (await test()) return;
    throw new Error("waited in vain: " + what + "\n" + this.log("shell.log"));
  }
  write(name, value) { fs.writeFileSync(path.join(this.dir, name), JSON.stringify(value)); }
  /** One question for the compositor. */
  sway(kind, text = "") {
    return new Promise((done, bad) => {
      const s = net.connect(this.ipcFile), body = Buffer.from(text);
      let buf = Buffer.alloc(0);
      s.on("error", bad);
      s.on("data", d => {
        buf = Buffer.concat([buf, d]);
        if (buf.length >= 14 && buf.length >= 14 + buf.readUInt32LE(6)) { s.destroy(); done(JSON.parse(buf.subarray(14).toString())); }
      });
      s.write(Buffer.concat([Buffer.from("i3-ipc"), word(body.length), word(kind), body]));
    });
  }
  /** Every shell window on the glass: { name, x, y, w, h } */
  async layers() {
    const [o] = await this.sway(3);
    return o.layer_shell_surfaces.map(l => ({ name: l.namespace, layer: l.layer, x: l.extent.x, y: l.extent.y, w: l.extent.width, h: l.extent.height }));
  }
  async apps() {
    const out = [], walk = n => { if (n.pid) out.push({ name: n.app_id, id: n.id, x: n.rect.x, y: n.rect.y, w: n.rect.width, h: n.rect.height }); [...(n.nodes || []), ...(n.floating_nodes || [])].forEach(walk); };
    walk(await this.sway(4));
    return out;
  }
  async openApp() {
    this.run("foot", ["-o", "font=monospace:size=10", "sh", "-c", "echo An app; sleep 600"], "foot.log");
    let app;
    await this.until(async () => (app = (await this.apps())[0]), "an app opens");
    this.write("apps.json", { apps: [{ id: app.id, app: "foot", title: "Terminal", front: true, terminal: true }] });
  }
  picture(file) {
    for (let n = 0; n < 8; n++) if (spawnSync("grim", ["-s", "1", file], { env: this.env }).status === 0) return true;
    return false;
  }
  // ---- What is on the screen, from the shell's own tree for screen readers and tools
  ai(...args) { return spawnSync(this.shell, ["ai", ...args], { env: this.env, encoding: "utf8", timeout: 20000 }).stdout; }
  tools() { this.ai("enable"); }
  press(id) { this.ai("click", id); }
  tree() {
    // On a busy machine the shell sometimes hangs up before it has read the question
    let said = "";
    for (let n = 0; n < 5 && !said; n++) said = this.ai("tree");
    const t = JSON.parse(said), surfaces = t.surfaces.map(s => ({ ...s.rect, id: s.node_id })), nodes = [];
    const walk = n => { const r = n.rect; if (n.state && n.state.visible && r) nodes.push({ id: n.id, name: n.name, ...r, press: n.role === "button" || (n.actions || []).includes("click"), big: r.h > 200, node: n.node_id }); (n.children || []).forEach(walk); };
    walk(t.root);
    return { surfaces, nodes };
  }
  /** How many points outside `good` are not black. The one beside its edge is a mix of both in a smaller picture. */
  outside([x, y, w, h]) {
    const r = spawnSync("grim", ["-s", "1", "-t", "ppm", "-"], { env: this.env, maxBuffer: 1 << 26 }), at = r.stdout.length - W * H * 3;
    let n = 0;
    for (let py = 0; py < H; py++) for (let px = 0; px < W; px++) if (px < x - 1 || px > x + w || py < y - 1 || py > y + h) { const o = at + (py * W + px) * 3; if (r.stdout[o] + r.stdout[o + 1] + r.stdout[o + 2] > 0) n++; }
    return n;
  }
  // How many points in this part are not black
  lit([x, y, w, h]) {
    const r = spawnSync("grim", ["-s", "1", "-t", "ppm", "-"], { env: this.env, maxBuffer: 1 << 26 }), at = r.stdout.length - W * H * 3;
    let n = 0;
    for (let py = y + 1; py < y + h - 1; py++) for (let px = x + 1; px < x + w - 1; px++) { const o = at + (py * W + px) * 3; if (r.stdout[o] + r.stdout[o + 1] + r.stdout[o + 2] > 0) n++; }
    return n;
  }
  asked() { try { return fs.readFileSync(this.dir + "/asked", "utf8"); } catch { return ""; } }
  ringing(name = "Test Caller") { this.telephone({ id: 7, name, number: "+44 7700 900123", incoming: true, ringing: true, state: "incoming", answered: 0 }); }
  talking(name = "Test Caller") { this.telephone({ id: 7, name, number: "+44 7700 900123", incoming: true, ringing: false, state: "active", answered: Math.floor(Date.now() / 1000) - 65 }); }
  telephone(call) {
    this.write("telephony.json", { modem: { present: true, calls: true, texts: true, short: "LTE", text: "", signal: 70 }, call, waiting: null, unread: 0, missed: 0, rev: { calls: 1, texts: 1, contacts: 1 },
      audio: { running: true, muted: false, can_mute: true, speaker: false, can_speaker: true, recording: false, can_record: true } });
  }
  stop() {
    for (const c of this.up.reverse()) c.kill("SIGKILL");
    // What the shell had started goes too: it is known by its folder
    for (const q of fs.readdirSync("/proc").filter(q => /^\d+$/.test(q) && Number(q) !== process.pid)) try { if (fs.readFileSync(`/proc/${q}/environ`, "utf8").split("\0").includes("XDG_RUNTIME_DIR=" + this.dir)) process.kill(Number(q), "SIGKILL"); } catch {}
    if (!process.env.KEEP) fs.rmSync(this.dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  }
}
