// SPDX-License-Identifier: MIT
// The screens for Android apps, in the real phone session with a real finger, in a compositor nobody sees.
//   node test-phone-android.mjs [<osmund-shell> <osmund-files> <flea> [part]]
// Without the programs it checks only what the phone says and how it cleans a stranger's names.
// Never touches a phone, a desktop or your files: its own home and session folder, and stand-ins for the
// installer, the modem and every helper that could reach hardware. PICTURES=folder keeps pictures.
import assert from "node:assert";
import { execFileSync, spawn } from "node:child_process";
import { appendFileSync, chmodSync, cpSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import net from "node:net";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import zlib from "node:zlib";

const repo = resolve(dirname(fileURLToPath(import.meta.url)), "../../..");
const qml = join(repo, "core/ui/quickshell");
// PATIENCE=3 waits three times as long for what should come, on a busy computer. A finger keeps its own time: a slow tap
// would be a hold
const real = ms => new Promise(r => setTimeout(r, ms));
const PATIENCE = Number(process.env.PATIENCE) || 1;
const sleep = ms => new Promise(ok => setTimeout(ok, ms * PATIENCE));

// ---- The words, on Node and then on our own engine
const source = readFileSync(join(qml, "panels/AndroidWords.js"), "utf8");
const checks = `
function check() {
    const many = "x".repeat(300), zalgo = "a" + "\\u0301".repeat(80) + "b";
    return {
        plain: clean("  Signal \\n Beta\\t2 ", 40), rtl: clean("تطبيق الصور", 40), turned: clean("Bank\\u202egnp.apk", 40), nothing: clean("\\u200b\\u2066\\u0000", 40),
        long: clean(many, 10), emoji: clean("😀😀😀😀", 2), zalgo: clean(zalgo, 40) === "a\\u0301\\u0301b", none: clean(null, 5) + clean(undefined, 5),
        name: nameOf({ name: "\\u200b", package: "org.a.b" }), nobody: nameOf({}), letter: [letterOf("elan"), letterOf("😀x"), letterOf("")],
        html: clean("<b>Hi</b>", 40), gaps: words("x".repeat(65) + " y", 90), once: wants([{ id: "a" }, { id: "a" }, { id: "b" }]).length, picture: [pictureOf("/a/b.png"), pictureOf("http://x/a.png"), pictureOf("/a/../b.png"), pictureOf("/a/b.svg")],
        apk: ["a.APK", "b.xapk", "c.apks", "d.apkm", "e.apk.part", "apk"].map(isApk), marked: [isMarked("/a/b"), isMarked("/a/b\\ue000ff")],
        size: [size(0), size(900), size(10485760), size(734e6), size(2.1e9)], signer: [signerName({ name: "OU=x, CN=Example Ltd, O=y" }), signerName({ name: "plain" }), signerName(null)],
        finger: fingerprint({ sha256: "9F86d081884c7d65aa" }), file: [fileName("../../.ssh/x"), fileName(""), fileName("a/b.pdf")], kinds: [kindsOf(["image/*", "image/png"]), kindsOf(["image/*", "x/y"]), kindsOf([])],
        when: [when(0, 1e12), when(1e9 - 10, 1e12)], answers: answers("camera").map(a => a.id).join(), notify: answers("notifications").map(a => a.id).join(), strange: ask("<i>x").name,
        wrong: [wrong({ error: "no-space" }), wrong({ message: "a\\nb" }), wrong({ ok: false }).slice(0, 8)], missing: MISSING !== "" && NEEDED !== ""
    };
}`;
const want = {
    plain: "Signal Beta 2", rtl: "تطبيق الصور", turned: "Bankgnp.apk", nothing: "", long: "xxxxxxxxxx…", emoji: "😀😀…", zalgo: true, none: "",
    name: "org.a.b", nobody: "This app", letter: ["E", "😀", "?"], html: "<b>Hi</b>", gaps: "x".repeat(30) + " " + "x".repeat(30) + " xxxxx y", once: 2, picture: ["/a/b.png", "", "", ""],
    apk: [true, true, true, true, false, false], marked: [false, true], size: ["0 kB", "1 kB", "10 MB", "734 MB", "2.1 GB"], signer: ["Example Ltd", "plain", ""],
    finger: "9f86 d081 884c 7d65", file: ["ssh x", "New file", "a b.pdf"], kinds: [["picture", "photo"], [], []], when: ["Never used", "Just now"],
    answers: "while-using,once,no", notify: "always,once,no", strange: "<i>x", wrong: ["There isn't enough room on the phone.", "a b", "The part"], missing: true
};
assert.deepStrictEqual(JSON.parse(JSON.stringify(new Function(source.replace(".pragma library", "") + checks + "return check();")())), want);
console.log("OK: words about Android apps");

// Nothing from an app ever goes into a process list, and no page can be a way to run one
for (const f of ["PhoneAndroid", "PhoneInstall", "PhoneAppsSettings", "PhoneQuestion", "PhoneAndroidStart", "PhoneStorageChoice", "PhonePickFiles", "PhonePickPeople"]) {
    const t = readFileSync(join(qml, `panels/${f}.qml`), "utf8");
    assert(!t.includes("execDetached") && !t.includes("RichText") && !t.includes("StyledText"), f);
    assert.deepStrictEqual([...t.matchAll(/command: (.*)/g)].map(m => m[1]), f === "PhoneAndroid" ? ['[Quickshell.env("OSMUND_FILES_HELPER") || "/usr/lib/osmund/files", "arrivals"]'] : [], f);
}
const session = readFileSync(join(qml, "phone-session.qml"), "utf8");
assert.match(session, /questionShown: root\.question !== null && !root\.locked && !root\.dark && root\.callPhase === "" && !root\.ringing/);
if (process.argv.length < 5) { console.log("SKIP: the screens need osmund-shell, osmund-files, flea and sway"); process.exit(); }

// ---- A finger, over the Wayland wire
class Finger {
    static async on(path) {
        const f = new Finger(), ints = (...a) => { const b = Buffer.alloc(4 * a.length); a.forEach((v, i) => b.writeUInt32LE(v >>> 0, 4 * i)); return b; };
        f.ints = ints;
        f.s = net.connect(path);
        f.s.on("error", () => {});
        let buf = Buffer.alloc(0);
        const names = {};
        const ready = new Promise(ok => f.s.on("data", d => {
            buf = Buffer.concat([buf, d]);
            while (buf.length >= 8 && buf.length >= buf.readUInt16LE(6)) {
                const size = buf.readUInt16LE(6), obj = buf.readUInt32LE(0), b = buf.subarray(8, size);
                if (obj === 2) names[b.subarray(8, 8 + b.readUInt32LE(4) - 1).toString()] = b.readUInt32LE(0);
                buf = buf.subarray(size);
                if (obj === 3) ok();
            }
        }));
        f.send(1, 1, ints(2));
        f.send(1, 0, ints(3));
        await ready;
        const kind = Buffer.alloc(32); kind.write("zwlr_virtual_pointer_manager_v1");
        f.send(2, 0, Buffer.concat([ints(names.zwlr_virtual_pointer_manager_v1, 32), kind, ints(1, 4)]));
        f.send(4, 0, ints(0, 5));
        return f;
    }
    send(obj, op, body = Buffer.alloc(0)) { this.s.write(Buffer.concat([this.ints(obj, ((body.length + 8) << 16) | op), body])); }
    move(x, y) { this.send(5, 1, this.ints(Date.now(), Math.round(x), Math.round(y), 480, 1040)); this.send(5, 4); }
    button(down) { this.send(5, 2, this.ints(Date.now(), 0x110, down ? 1 : 0)); this.send(5, 4); }
    async tap(x, y) { this.move(x, y); await real(50); this.button(true); for (let k = 0; k < 6; k++) { await real(20); this.move(x, y); } this.button(false); }
    async hold(x, y) { this.move(x, y); this.button(true); await real(650); this.button(false); }
    async swipe(x, y, tx, ty) { this.move(x, y); this.button(true); for (let k = 1; k < 9; k++) { await real(16); this.move(x + (tx - x) * k / 8, y + (ty - y) * k / 8); } this.button(false); }
}

// A picture of one colour, as big as asked
function png(w, h, rgb) {
    const crc = b => zlib.crc32 ? zlib.crc32(b) : 0;
    const chunk = (t, d) => { const b = Buffer.concat([Buffer.from(t), d]), n = Buffer.alloc(4), c = Buffer.alloc(4); n.writeUInt32BE(d.length); c.writeUInt32BE(crc(b) >>> 0); return Buffer.concat([n, b, c]); };
    const head = Buffer.alloc(13); head.writeUInt32BE(w, 0); head.writeUInt32BE(h, 4); head[8] = 8; head[9] = 2;
    const row = Buffer.concat([Buffer.from([0]), Buffer.alloc(w * 3, Buffer.from(rgb))]), d = zlib.deflateSync(Buffer.concat(Array(h).fill(row)), { level: 1 });
    return Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), chunk("IHDR", head), chunk("IDAT", d), chunk("IEND", Buffer.alloc(0))]);
}

const PROBE = `    id: root
    IpcHandler { target: "t"
        function at(): string { return JSON.stringify({ panel: root.panel, hud: root.hudText, question: root.questionShown ? root.question.id : "", awake: questionPage.awake, step: installPanel.step, intro: installPanel.intro, wrong: installPanel.wrong,
            mode: installPanel.mode, shared: installPanel.shared.map(s => s.path.split("/").pop() + (s.folder ? "/" : "") + (s.write ? "+" : "")), name: installPanel.name, system: android.system, opening: android.opening ? android.openingWrong || "waiting" : "", note: appsSettings.note, restart: appsSettings.restart,
            pkg: appsSettings.pkg, perms: appsSettings.perms.map(p => p.id + ":" + p.state), sheet: root.sheet ? root.sheet.title : "", home: home.onHome("android.org.example.app"), known: !!home.appNamed("android.org.example.app"), locked: root.locked, call: root.callPhase, dark: root.dark }); }
        function go(p: string): void { root.panel = p; }
        function install(p: string): void { root.install(p); }
        function back(): void { root.goBack(); }
        function lock(on: bool): void { root.locked = on; }
        function launch(id: string): void { home.launch(home.appNamed(id)); }
        function menu(id: string): void { root.appMenu(id); }
        function scroll(y: int): void { appsSettings.scrollTo(y); installPanel.scrollTo(y); }
    }
`;
const PERMS = [["network", "off", ["off", "on"]], ["camera", "ask", ["no", "ask", "while-using", "always"]], ["microphone", "ask", ["no", "ask", "while-using"]], ["notifications", "ask", ["ask", "no", "on"]], ["contacts", "none", ["none", "chosen"]]];

class Phone {
    constructor(style, shell, files, flea) {
        Object.assign(this, { style, shell });
        const t = this.t = mkdtempSync("/tmp/oap"), h = this.home = join(t, "home");
        chmodSync(t, 0o700);
        this.shots = 0; this.log = []; this.mute = false; this.up = [];
        this.world = { android: { state: "on", message: "" }, jobs: [], questions: [], running: [] };
        this.apps = {}; this.next = 1;
        for (const d of ["Downloads", "Pictures/Holiday", "Documents", ".config/osmund", ".local/share/applications"]) mkdirSync(join(h, d), { recursive: true });
        writeFileSync(join(h, "Downloads/example.apk"), "PK"); writeFileSync(join(h, "Documents/cv.txt"), "x"); writeFileSync(join(h, "Documents/plan.txt"), "x");
        writeFileSync(join(t, "icon.png"), png(192, 192, [58, 91, 217]));
        writeFileSync(join(h, ".config/osmund/mobile-layout.json"), JSON.stringify({ layout: style }));
        writeFileSync(join(h, ".config/osmund/look"), style === "ios" ? "light" : "dark");
        cpSync(qml, join(t, "qs"), { recursive: true });
        for (const f of readdirSync(join(t, "qs"), { recursive: true })) if (f.endsWith(".qml")) { const p = join(t, "qs", f); writeFileSync(p, readFileSync(p, "utf8").replaceAll("/usr/lib/osmund/", "/nonexistent/").replace("stall: 20000", "stall: 1500")); }
        const main = this.main = join(t, "qs/phone-session.qml");
        writeFileSync(main, readFileSync(main, "utf8").replace("    id: root\n", PROBE));
        for (const p of ["PhoneInstall", "PhoneAppsSettings"]) { const f = join(t, `qs/panels/${p}.qml`); writeFileSync(f, readFileSync(f, "utf8").replace("    id: page\n", "    id: page\n    function scrollTo(y) { scroll.contentY = Math.max(0, Math.min(y, scroll.contentHeight - scroll.height)); }\n")); }
        mkdirSync(join(t, "bin"));
        for (const n of ["swaymsg", "systemctl", "sudo", "pkill", "tailscale", "udisksctl", "xdg-open", "firefox", "nmcli", "wl-copy", "pw-play"]) this.script(n, `#!/bin/sh\necho "${n} $*" >> ${t}/calls\nexit 1\n`);
        // The installer: every request goes to this test, which answers as the real one is meant to
        this.script("android-apps", `#!${process.execPath}\nconst s=require("net").connect("${t}/android.sock");process.stdin.pipe(s,{end:true});s.pipe(process.stdout);s.on("error",()=>process.exit(1));\n`);
        this.server = net.createServer({ allowHalfOpen: true }, s => { let b = ""; s.on("error", () => {}); s.on("data", d => b += d); s.on("end", () => { if (this.mute) return s.destroy(); const q = JSON.parse(b); this.log.push(q); s.end(JSON.stringify(this.answer(q)) + "\n"); }); }).listen(join(t, "android.sock"));
        this.env = { HOME: h, USER: "nobody", PATH: `${t}/bin:/usr/bin:/bin`, XDG_RUNTIME_DIR: t, LANG: "en_GB.UTF-8", TZ: "Europe/London", OSMUND_FORM: "phone", OSMUND_PHONE_VIEW: "home", OSMUND_SHELL_DISPLAY: "direct", OSMUND_BRAND_DIR: join(repo, "core/brand"),
            OSMUND_FILES_HELPER: files, OSMUND_FLEA: flea, OSMUND_FILES_ROOT: join(t, "root"), OSMUND_ANDROID_HELPER: join(t, "bin/android-apps"), OSMUND_INBOX_HELPER: "/bin/false" };
        for (const n of ["TELEPHONY", "CLOCK", "ASSISTANT", "CAMERA"]) this.env[`OSMUND_${n}_HELPER`] = "/bin/false";
        mkdirSync(join(t, "root"));
    }
    script(name, text) { const p = join(this.t, "bin", name); writeFileSync(p, text); chmodSync(p, 0o755); }
    async start() {
        this.write(); this.openApps([]);
        writeFileSync(join(this.t, "sway.conf"), "output HEADLESS-1 mode 1440x3120 scale 3\nxwayland disable\nfor_window [app_id=\"android.org.example.app\"] fullscreen enable\n");
        this.run("sway", ["-c", join(this.t, "sway.conf")], { ...this.env, PATH: process.env.PATH, WLR_BACKENDS: "headless", WLR_LIBINPUT_NO_DEVICES: "1", WLR_RENDERER: "pixman" });
        const name = await this.until("a compositor", () => readdirSync(this.t).find(f => /^wayland-\d+$/.test(f)));
        this.env.WAYLAND_DISPLAY = name;
        this.run(this.shell, ["--enable-processes", "-p", this.main], this.env);
        await this.until("the session", () => this.at().panel === "", 15000);
        await sleep(1200);
        this.finger = await Finger.on(join(this.t, name));
    }
    run(cmd, args, env) { const p = spawn(cmd, args, { env, stdio: "ignore" }); this.up.push(p); return p; }
    close() { for (const p of this.up.reverse()) p.kill("SIGKILL"); this.server.close(); try { this.finger?.s.destroy(); } catch {} rmSync(this.t, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 }); }
    async until(what, check, ms = 7000) { const end = Date.now() + ms * PATIENCE; let v; for (;;) { try { v = await check(); } catch (e) { v = null; } if (v) return v; if (Date.now() > end) throw new Error(`${this.style}: waited for ${what}: ${JSON.stringify(this.at())}`); await sleep(60); } }
    call(...a) { try { return execFileSync(this.shell, ["-p", this.main, "ipc", "call", "t", ...a.map(String)], { env: this.env, encoding: "utf8", timeout: 8000, stdio: ["ignore", "pipe", "ignore"] }).trim(); } catch { return ""; } }
    // A panel that was away takes a while to be drawn, and until then a finger lands on what is under it
    async go(what) { this.call("go", what); await sleep(1700); }
    at() { try { return JSON.parse(this.call("at")); } catch { return {}; } }
    async is(what, ms) { return this.until(JSON.stringify(what, (k, v) => typeof v === "function" ? String(v) : v), () => { const a = this.at(); return Object.entries(what).every(([k, v]) => typeof v === "function" ? v(a[k]) : JSON.stringify(a[k]) === JSON.stringify(v)) && a; }, ms); }
    // What the shell says is on the screen, and where
    wire(...parts) { return new Promise(ok => { const s = net.connect(readFileSync(join(this.t, "osmund-shell/default.path"), "utf8").trim()); let b = ""; s.on("error", () => ok("")); s.on("data", d => b += d); s.on("close", () => ok(b.trim())); s.write(parts.join("\t") + "\n"); }); }
    async tree() { for (let i = 0; i < 12; i++) { try { await this.wire("AI_ENABLE"); const all = JSON.parse(await this.wire("AI_TREE", "0")).root.children; await this.wire("AI_DISABLE"); return all; } catch { await sleep(40); } } return []; }
    async find(id) { return this.until(id, async () => (await this.tree()).filter(n => n.id === id && n.rect.w > 0).pop()); }
    async dump() { for (const n of await this.tree()) console.log(n.id, JSON.stringify(n.name), JSON.stringify(n.rect)); }
    async there(id) { return (await this.tree()).some(n => n.id === id && n.rect.w > 0); }
    async tap(id) { const n = await this.find(id); if (process.env.DUMP) console.log("tap", id, n.rect); await this.finger.tap(n.rect.x + n.rect.w / 2, n.rect.y + n.rect.h / 2); await sleep(200); }
    async picture(what) { if (!process.env.PICTURES) return; await sleep(450); const f = join(process.env.PICTURES, `${this.part}-${this.style}-${String(++this.shots).padStart(2, "0")}-${what}.png`); for (let i = 0; i < 8; i++) try { execFileSync("grim", ["-s", "1", f], { env: this.env, stdio: "ignore" }); return; } catch { await sleep(100); } }

    // ---- The stand-in for the installer
    swap(name, text) { writeFileSync(join(this.t, name + ".new"), text); renameSync(join(this.t, name + ".new"), join(this.t, name)); }
    write(text) { this.swap("osmund-android.json", text ?? JSON.stringify(this.world)); }
    openApps(list) { this.swap("apps.json", JSON.stringify({ apps: list.map((a, i) => ({ id: i + 1, app: a, title: "x", frozen: false, busy: "", terminal: false, claude: false, front: i === 0, shot: "" })), at: Date.now() })); }
    phoneCall(call) { this.swap("telephony.json", JSON.stringify({ modem: { present: true, calls: true, texts: true, short: "LTE", text: "", signal: 70 }, audio: { running: false }, waiting: null, unread: 0, missed: 0, rev: { calls: 1, texts: 1, contacts: 1 }, arrived: null, ended: null, call })); }
    file = { ok: true, package: "org.example.app", name: "Example", version: "1.2.3", version_code: 123, size: 10485760, signer: { sha256: "9f86d081884c7d659a2f", name: "CN=Example Ltd" }, min_android: 26, target_android: 35, fits: true, why_not: "", native: ["arm64-v8a"], needs_google: "no",
        permissions: [{ id: "network", state: "off", android: [] }, { id: "camera", state: "ask", android: [] }, { id: "files", state: "own", android: [] }], other_permissions: ["android.permission.VIBRATE"], installed: null, warnings: [] };
    put(pkg, name) {
        this.apps[pkg] = { app: { package: pkg, name, icon: join(this.t, "icon.png"), version: "1.2.3", version_code: 123, app_size: 10485760, data_size: 3145728, running: false, storage: "own", signer: this.file.signer },
            permissions: PERMS.map(([id, state, choices]) => ({ id, state, choices, asked_for: true, last_used: id === "camera" ? Math.floor(Date.now() / 1000) - 7200 : 0 })), storage: { mode: "own", shared: [] } };
        writeFileSync(join(this.home, `.local/share/applications/android.${pkg}.desktop`), `[Desktop Entry]\nType=Application\nName=${name}\nIcon=${join(this.t, "icon.png")}\nExec=false\n`);
    }
    async job(what, pkg, name, steps = [20, 60, 90], end = { state: "done" }) {
        const j = { id: "j" + this.next++, what, package: pkg, name, percent: 0, state: "working", error: "", message: "" };
        this.world.jobs = [j];
        (async () => { this.write(); for (const p of steps) { await sleep(200); if (this.frozen) return; j.percent = p; this.write(); } if (this.frozen || !end) return; await sleep(200); if (end.state === "done") { if (what === "uninstall") { delete this.apps[pkg]; rmSync(join(this.home, `.local/share/applications/android.${pkg}.desktop`), { force: true }); } else this.put(pkg, name); } Object.assign(j, end); this.write(); })();
        return { ok: true, job: j.id };
    }
    answer(q) {
        const a = this.apps[q.package], all = a && { ok: true, permissions: a.permissions }, files = a && { ok: true, storage: a.storage };
        if (q.cmd === "status") return { ok: true, android: this.world.android, apps: 1 };
        if (q.cmd === "inspect") return q.path.includes("broken") ? { ok: false, error: "bad-apk", message: "This file is damaged." } : { ...this.file, icon: this.file.icon ?? join(this.t, "icon.png") };
        if (q.cmd === "install" || q.cmd === "update") { const id = "j" + this.next; this.job(q.cmd, this.file.package, this.file.name, this.steps, this.end); return { ok: true, job: id }; }
        if (q.cmd === "list") return { ok: true, apps: Object.values(this.apps).map(x => x.app) };
        if (q.cmd === "answer") { this.world.questions = this.world.questions.filter(x => x.id !== q.id); this.write(); return { ok: true }; }
        if (!a) return { ok: false, error: "not-found", message: "That app is not installed." };
        if (q.cmd === "uninstall") { const id = "j" + this.next; this.job("uninstall", q.package, a.app.name); return { ok: true, job: id }; }
        if (q.cmd === "app") return { ok: true, ...a };
        if (q.cmd === "permission-set") { a.permissions.find(p => p.id === q.id).state = q.state; return all; }
        if (q.cmd === "storage-set") { a.storage = { ...a.storage, mode: q.mode, write: q.write === true }; return { ...files, storage: a.storage, restart: this.restart }; }
        if (q.cmd === "storage-share") { if (q.path.includes("secret")) return { ok: false, error: "refused", message: "Keys are never shared." }; a.storage = { mode: "chosen", shared: a.storage.shared.filter(s => s.path !== q.path).concat([{ path: q.path, folder: !q.path.endsWith(".txt"), write: q.write, from: "person", exists: true }]) }; return { ok: true, storage: a.storage }; }
        if (q.cmd === "storage-unshare") { a.storage = { ...a.storage, shared: a.storage.shared.filter(s => s.path !== q.path) }; return { ok: true, storage: a.storage }; }
        if (q.cmd === "stop") { this.world.running = []; this.write(); return { ok: true }; }
        return { ok: true };
    }
    ask(id, more = {}) { this.world.questions = this.world.questions.concat([{ id, kind: "permission", package: "org.example.app", name: "Example", icon: join(this.t, "icon.png"), permission: "camera", ...more }]); this.write(); }
    said(cmd) { return this.log.filter(q => q.cmd === cmd); }
}

// ================ What is tried
const parts = {
    async install(p) {
        await p.go("files");
        await p.tap("place-downloads");
        await p.until("the folder", async () => (await p.tree()).some(n => String(n.name).startsWith("example.apk")));
        const row = (await p.tree()).filter(n => String(n.name).startsWith("example.apk")).pop();
        await p.finger.tap(200, row.rect.y + 20);
        await p.is({ panel: "install", intro: true });
        await p.picture("intro");
        await p.tap("install-intro-ok");
        await p.is({ step: "ask", intro: false, name: "Example" });
        await p.picture("asks");
        assert.equal(p.said("install").length, 0, "nothing installs by itself");
        p.call("scroll", 5000); await sleep(200);
        await p.picture("files");
        await p.tap("install-internet");
        await p.tap("storage-all");
        await p.is({ mode: "all" });
        p.call("scroll", 5000);
        await p.picture("all-files");
        await p.tap("storage-chosen");
        p.call("scroll", 5000);
        await p.tap("share-add");
        await p.tap("place-documents");
        await p.until("cv.txt", async () => (await p.tree()).some(n => String(n.name).startsWith("cv.txt")));
        for (const n of ["cv.txt", "plan.txt"]) { const r = (await p.tree()).filter(x => String(x.name).startsWith(n)).pop(); await p.finger.tap(200, r.rect.y + 20); await sleep(250); }
        await p.picture("choosing");
        await p.tap("do-choose");
        await p.is({ shared: s => s.length === 2 });
        p.call("scroll", 5000); await sleep(150);
        await p.tap("share-write-0");
        await p.is({ shared: ["cv.txt+", "plan.txt"] });
        await p.tap("share-remove-1");
        await p.is({ shared: ["cv.txt+"] });
        await p.picture("chosen");
        await p.tap("install-go");
        await p.is({ step: "work" });
        await p.picture("working");
        await p.is({ step: "done" });
        await p.picture("done");
        assert.deepEqual(p.said("storage-share").map(q => [q.path.split("/").pop(), q.write]), [["cv.txt", true]]);
        assert.deepEqual(p.said("permission-set").map(q => [q.id, q.state]), [["network", "on"]]);
        await p.is({ known: true });
        await p.until("home", async () => { if (p.at().home) return true; await p.tap("install-home"); return p.at().home; });
        await p.tap("install-open");
        await p.is({ panel: "starting", opening: "waiting" });
        await p.picture("starting");
        await p.until("the start", () => p.said("start").length === 1);
        p.openApps(["android.org.example.app"]);
        await p.is({ panel: "", opening: "" });
        p.call("go", "recents");
        await sleep(300);
        assert((await p.tree()).some(n => n.name === "Example" && String(n.id).startsWith("open-app-")), "recents has its name");
        await p.picture("recents");
        p.call("go", "apps");
        await p.picture("all-apps");
    },
    async odd(p) {
        const look = async (more, check) => { const away = p.at().panel === ""; p.file = { ...base, ...more }; p.call("install", "/x/" + (more.path || "a") + ".apk"); const a = await p.is({ panel: "install", ...check }); await sleep(away ? 1700 : 300); return a; }, base = p.file;
        writeFileSync(join(p.home, ".config/osmund/android-intro"), "seen\n");
        p.call("install", "/x/a.apk"); await p.is({ intro: true }); p.call("back"); await p.is({ intro: false });
        await look({ name: "\u202e<b>تطبيق</b> " + "الصور ".repeat(60), version: "9".repeat(200), package: "org." + "long".repeat(60), signer: { sha256: "zz", name: "" }, permissions: [{ id: "<h1>x</h1>" }, ...Array.from({ length: 30 }, (_, i) => ({ id: "camera" }))], warnings: ["w".repeat(900)], needs_google: "probably" }, { step: "ask", name: n => n.length < 90 && !n.includes("\u202e") });
        await p.picture("odd-names");
        writeFileSync(join(p.t, "huge.png"), png(7000, 7000, [200, 16, 46]));
        await look({ icon: join(p.t, "huge.png"), name: "Huge" }, { step: "ask", name: "Huge" });
        await sleep(1500);
        await p.picture("huge-icon");
        await look({ icon: "http://evil/x.png", name: "Away" }, { step: "ask", name: "Away" });
        await look({ path: "broken" }, { step: "wrong", wrong: "This file is damaged." });
        await p.picture("broken");
        await look({ installed: { version: "1.2.0", version_code: 120, same_signer: false, newer: true } }, { step: "ask" });
        assert(await p.there("install-other-maker") && !(await p.there("install-go")), "another maker's file can't be installed");
        await p.picture("other-maker");
        await look({ installed: { version: "1.2.0", version_code: 120, same_signer: true, newer: true } }, { step: "ask" });
        await p.tap("install-go");
        await p.is({ step: "done" });
        assert.equal(p.said("update").length, 1); assert.equal(p.said("install").length, 0);
        await look({ fits: false, why_not: "It has only 32-bit code." }, { step: "ask" });
        assert(!(await p.there("install-go")));
    },
    async died(p) {
        const look = async (more, check) => { const away = p.at().panel === ""; p.file = { ...base, ...more }; p.call("install", "/x/" + (more.path || "a") + ".apk"); const a = await p.is({ panel: "install", ...check }); await sleep(away ? 1700 : 300); return a; }, base = p.file;
        writeFileSync(join(p.home, ".config/osmund/android-intro"), "seen\n"); p.call("install", "/x/a.apk"); await p.is({ step: "ask" }); p.call("back"); await sleep(1500);
        // The one who installs dies part way
        p.steps = [20, 40]; p.end = null;
        await look({}, { step: "ask" });
        await p.tap("install-go");
        await p.is({ step: "work" });
        await sleep(500);
        p.frozen = true; p.mute = true;
        await p.is({ step: "wrong", wrong: w => w.startsWith("The installer stopped") }, 12000);
        await p.picture("installer-died");
        p.mute = false; p.frozen = false; p.steps = undefined; p.end = { state: "failed", error: "no-space", message: "" };
        await look({}, { step: "ask" });
        await p.tap("install-go");
        await p.is({ step: "wrong", wrong: "There isn't enough room on the phone." });
        // It began afresh and forgot the job
        p.end = null; p.steps = [10];
        await look({}, { step: "ask" });
        await p.tap("install-go"); await sleep(700);
        p.world.jobs = []; p.write();
        await p.is({ step: "wrong", wrong: w => w.startsWith("The installer stopped") }, 9000);
        // A broken state file changes nothing
        p.write("{\"android\": "); await sleep(200); assert.equal(p.at().system, "on");
        // No Android on the phone
        p.world.android = { state: "missing", message: "" }; p.write();
        await look({}, { step: "ask", system: "missing" });
        assert(await p.there("install-no-android") && !(await p.there("install-go")));
        await p.picture("no-android");
        p.call("go", "appsettings"); await p.picture("no-android-settings");
        // A file that lands in Downloads is offered, and only looked at on a tap
        p.call("go", "");
        writeFileSync(join(p.home, "Downloads/new.apk.part"), "PK"); renameSync(join(p.home, "Downloads/new.apk.part"), join(p.home, "Downloads/new.apk"));
        await p.is({ hud: "new.apk has arrived. Tap to look at it", panel: "" });
        await p.finger.tap(240, 90);
        await p.is({ panel: "install", step: "ask" });
        assert(p.log.at(-1).path.endsWith("/Downloads/new.apk") || p.said("inspect").at(-1).path.endsWith("/Downloads/new.apk"));
    },
    async page(p) {
        p.put("org.example.app", "Example"); p.world.running = [{ package: "org.example.app", pid: 7 }]; p.write();
        await p.go("settings");
        await p.tap("settings-row-apps");
        await p.is({ panel: "appsettings", pkg: "", known: true });
        await sleep(300); await p.picture("apps");
        await p.tap("approw-android.org.example.app");
        await p.is({ pkg: "org.example.app", perms: x => x.length === 5 });
        await p.picture("page");
        await p.tap("storage-all");
        await p.is({ note: "Example can see all your files." });
        await p.tap("storage-write");
        await p.is({ note: n => n.includes("change and delete") });
        p.restart = true;
        await p.tap("storage-own");
        await p.is({ note: "Example sees none of your files any more.", restart: r => r !== "" });
        await p.picture("restart");
        p.restart = false;
        await p.tap("app-restart");
        await p.is({ panel: "starting" });
        p.openApps(["android.org.example.app"]); p.world.running = [{ package: "org.example.app", pid: 8 }]; p.write();
        await p.is({ panel: "" });
        p.call("menu", "android.org.example.app"); await p.is({ sheet: "Example" }); await sleep(1200); await p.picture("hold-menu");
        await p.tap("sheet-details");
        await p.is({ panel: "appsettings", pkg: "org.example.app", perms: x => x.length === 5 }); await sleep(1500);
        p.call("scroll", 420); await sleep(200);
        await p.picture("permissions");
        // Taken back while it is used
        await p.tap("perm-camera"); await p.picture("camera-choices"); await p.tap("sheet-no");
        await p.is({ perms: x => x.includes("camera:no"), note: "Example can't use the camera any more." });
        await p.tap("perm-network");
        await p.is({ perms: x => x.includes("network:on") });
        p.mute = true;
        await p.tap("perm-network");
        await p.is({ note: n => n.startsWith("The part that looks after") });
        p.mute = false;
        assert(p.at().perms.includes("network:on"), "it shows what is true, not what was tapped");
        p.call("scroll", 9000); await sleep(200);
        await p.picture("log");
        await p.tap("app-uninstall");
        await p.picture("uninstall");
        await p.tap("sheet-keep");
        await p.is({ panel: "appsettings", pkg: "", known: false });
        assert.deepEqual(p.said("uninstall").map(q => q.keep_data), [true]);
        p.call("back"); await p.is({ panel: "" });
    },
    async question(p) {
        p.put("org.example.app", "Example");
        // The app has the whole screen, and wants to hide the question
        p.openApps(["android.org.example.app"]);
        p.ask("q1"); await p.is({ question: "q1" });
        await p.finger.tap(240, 780); await sleep(100);
        await p.is({ awake: true }); await sleep(900);
        assert.equal(p.said("answer").length, 0, "a finger already tapping answers nothing");
        await p.picture("camera");
        // An incoming call takes the screen; the question waits
        p.phoneCall({ id: 9, name: "Mum", number: "07700 900123", ringing: true, incoming: true, state: "incoming", answered: false });
        await p.is({ call: "incoming", question: "" });
        await p.picture("call-over-question");
        p.ask("q2", { permission: "notifications" }); await sleep(400);
        assert.equal(p.at().question, "", "no question over a call");
        p.phoneCall(null);
        await p.is({ question: "q2", awake: true }); await sleep(900);
        await p.tap("answer-once");
        await p.is({ question: "q1", awake: true }); await sleep(900);
        p.call("lock", "true"); await p.is({ question: "", locked: true }); await p.picture("locked");
        p.call("lock", "false"); await p.is({ question: "q1", awake: true }); await sleep(900);
        await p.tap("answer-while-using");
        await p.is({ question: "" });
        await sleep(300);
        assert.deepEqual(p.said("answer").map(q => [q.id, q.choice]), [["q2", "once"], ["q1", "while-using"]]);
        // Back is a no
        p.ask("q3", { name: "\u202e" + "Very long name ".repeat(40), permission: "location" }); await p.is({ question: "q3", awake: true }); await sleep(900);
        await p.picture("long-name");
        p.call("back"); await p.is({ question: "" });
        await p.until("a no", () => p.said("answer").at(-1).choice === "no" && p.said("answer").length === 3);
        // Files: only what is chosen, and a file that is saved stays in the folder that was picked
        p.ask("q4", { kind: "pick-files", many: false, write: false, types: [], folder: true }); await p.is({ question: "q4", awake: true }); await sleep(900);
        await p.tap("place-pictures"); await sleep(400); await p.picture("pick-folder"); await p.tap("choose-here");
        await p.is({ question: "" }); await p.until("the folder", () => p.said("answer").at(-1).paths?.join() === join(p.home, "Pictures"));
        p.ask("q5", { kind: "save-file", suggested: "../../.bashrc" }); await p.is({ question: "q5", awake: true }); await sleep(900);
        await p.tap("place-documents"); await sleep(400); await p.tap("choose-here");
        await p.is({ question: "" }); await p.until("the new file", () => p.said("answer").at(-1).paths?.join() === join(p.home, "Documents/bashrc"));
        // One that runs out is simply gone
        p.ask("q6"); await p.is({ question: "q6" }); p.world.questions = []; p.write(); await p.is({ question: "" });
        // Real pixels: over a full screen app
        p.run("foot", ["-a", "android.org.example.app", "-o", "colors.background=c8102e", "sleep", "60"], p.env); await sleep(1800); await p.picture("full-screen-app");
        p.ask("q7"); await p.is({ question: "q7", awake: true }); await sleep(900); await p.picture("over-full-screen");
        await p.tap("answer-no"); await p.is({ question: "" });
        await p.until("the finger reaches it over a full screen app", () => p.said("answer").at(-1).id === "q7" && p.said("answer").at(-1).choice === "no");
    }
};
const [, , shell, files, flea, only] = process.argv;
if (!only || only === "words") {
    const t = mkdtempSync("/tmp/oap"); let run;
    try {
        mkdirSync(join(t, "run"), { mode: 0o700 });
        writeFileSync(join(t, "W.js"), source + checks);
        writeFileSync(join(t, "t.qml"), `import Quickshell\nimport Quickshell.Io\nimport QtQuick\nimport "W.js" as W\nShellRoot { IpcHandler { target: "t"\n function check(): string { return JSON.stringify(W.check()); } } }\n`);
        const env = { PATH: "/usr/bin:/bin", HOME: t, XDG_RUNTIME_DIR: join(t, "run"), LANG: "C.UTF-8", TZ: "Europe/London" };
        run = spawn(shell, ["--headless", "-p", join(t, "t.qml")], { env, stdio: "ignore" });
        let said = "";
        for (let i = 0; i < 50 && !said; i++) { await sleep(100); try { said = execFileSync(shell, ["-p", join(t, "t.qml"), "ipc", "call", "t", "check"], { env, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }).trim(); } catch {} }
        assert.deepStrictEqual(JSON.parse(said), want);
        console.log("OK: the same words on osmund-shell");
    } finally { run?.kill(); rmSync(t, { recursive: true, force: true }); }
}
const plan = { install: ["osmund", "ios", "android"], page: ["osmund", "ios", "android"], question: ["osmund", "ios", "android"], odd: ["osmund"], died: ["osmund"] };
for (const [name, styles] of Object.entries(plan)) for (const style of styles) {
    if (only && only !== name && only !== `${name}-${style}`) continue;
    const p = new Phone(style, shell, files, flea);
    p.part = name; try { await p.start(); await parts[name](p); console.log(`OK: ${name} (${style})`); }
    catch (e) { await p.picture("fail"); if (process.env.DUMP) await p.dump(); console.log(`FAIL: ${name} (${style}): ${e.message.slice(0, 900)}`); process.exitCode = 1; }
    finally { p.close(); }
}
process.exit();
