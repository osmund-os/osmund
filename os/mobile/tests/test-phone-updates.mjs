#!/usr/bin/env node
// SPDX-License-Identifier: MIT
// Settings, Updates and Backup, used with a finger in a compositor nobody sees. Updates talks to a stand-in that says what
// a phone could say; Backup to the real program, in a home of its own.
//   test-phone-updates.mjs <osmund-shell> <osmund-backup> [osmund | ios | android | half]     SWAY=path  PICTURES=folder
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { Phone, sleep, which } from "./lib/phone-rig.mjs";

const shell = process.argv[2] || which("osmund-shell"), backup = process.argv[3], sway = process.env.SWAY || which("sway");
if (!shell || !sway || !backup) { console.log("SKIP: needs osmund-shell, osmund-backup and sway"); process.exit(); }
const probe = `    IpcHandler { target: "b"
        function now(): string { const u = settingsPanel.updates, b = settingsPanel.backup; return JSON.stringify({ page: settingsPanel.page, choosing: settingsPanel.choosing, waits: u.waits.length, uerror: u.error, number: u.now.version.number, busy: u.busy, view: b.view, asking: b.asking, berror: b.error, note: b.note, bbusy: b.busy, inside: b.inside ? b.inside.kinds.length : 0, known: b.known, hud: root.hudText }); }
        function type(t: string): void { settingsPanel.backup.box.insert(t); }
        function back(): void { root.goBack(); }
        function take(what: string, f: string): void { if (what === "update") settingsPanel.updates.take(f); else settingsPanel.backup.take(f); }
    }
`;
const updates = `#!/bin/bash
q=$(cat); echo "$q" >> @DIR@/updates-asked
case $q in
  *'"state"'*) sed 's/^{/{"ok":true,/' @DIR@/updates.json ;;
  *'"install"'*'"anyway":[]'*) [ -e @DIR@/calm ] && echo '{"ok":true}' || echo '{"ok":false,"wait":[{"id":"battery","words":"The battery is at 12%. Plug the phone in first"},{"id":"alarm","words":"An alarm or a timer goes off within ten minutes"}]}' ;;
  *) echo '{"ok":true}' ;;
esac
`;
const telephony = `#!/bin/bash
case $1 in watch) exec sleep 600 ;; copy) echo '{"kind":"contacts","name":"Ann"}'; echo '{"kind":"texts","text":"hello"}'; exit ;; put-back) cat > @DIR@/put-back; echo '{"ok":true,"contacts":1,"texts":1}'; exit ;; esac
read -r q; echo '{"ok":true,"contacts":[],"threads":[],"groups":[],"country":"GB"}'
`;
const version = { number: 3, name: "0.3", notes: ["Calls ring louder", "The keyboard keeps up with fast typing"], made: 1 };
const state = more => ({ version, back: { number: 2, name: "0.2", notes: [], made: 1 }, waiting: null, how: "ask", looked: 1798700000, updated: 1798600000, busy: null, failed: null, kept: [], restart: false, note: "", wrong: false, keys: 1, ...more });
const next = { number: 4, name: "0.4", notes: ["Photos open at once", "Alarms can fade in"], size: 84_000_000, ready: false, older: false, file: false };

async function run(style) {
  const half = style === "half";
  const p = await Phone.start(shell, sway, { style: half ? "osmund" : style, probe, files: {
    "lib/updates": updates, "lib/telephony": telephony, "updates.json": JSON.stringify(state({})) + "\n",
    "lib/backup": `#!/bin/sh\nexec ${backup} "$@"\n`, "bin/nmcli": "#!/bin/sh\nexit 1\n", "root/etc/machine-id": "test\n",
    "Documents/Notes/shopping.md": "Milk\n", "Pictures/one.jpg": "picture", ".config/osmund/look": style === "ios" ? "light\n" : "dark\n" },
    env: { OSMUND_BACKUP_QUICK: "1", OSMUND_BACKUP_ROOT: "@DIR@/root", OSMUND_BACKUP_CABLE: "127.0.0.1:0" },
    ...(half ? { safe: JSON.stringify({ version: 2, displays: [{ output: "HEADLESS-1", mask_oled_black: true, enabled: true, choice: "clear", insets: {}, dead_zones: [{ x: 0, y: 0, width: 480, height: 500 }], marked_on: { width: 480, height: 1040 } }] }) } : {}) });
  const t = p.target("b"), now = () => JSON.parse(t("now"));
  const until = (test, what) => p.until(() => test(now()), `${style}: ${what}: ${JSON.stringify(now())}`, 30000);
  const asked = () => fs.readFileSync(p.dir + "/updates-asked", "utf8");
  const picture = async what => { if (process.env.PICTURES) { await sleep(700); p.picture(`${process.env.PICTURES}/${style}-${what}.png`); } };
  const press = async id => {
    let n;
    for (let k = 0; k < 40 && !(n = p.tree().nodes.find(n => n.id === id && n.w > 0)); k++) await sleep(150);
    assert.ok(n, `${style}: ${id} is there: ${p.tree().nodes.map(n => n.id).filter(Boolean).slice(-40)}`);
    assert.ok(n.h >= 44, `${style}: ${id} is large enough: ${n.h}`);
    p.press(id);
    await sleep(250);
  };
  const write = more => p.write("updates.json", state(more));
  try {
    p.tools();
    // ---- Updates
    p.call("page", "updates");
    await until(n => n.page === "updates" && n.number === 3, "the version");
    await picture("1-updates");
    write({ waiting: next });
    await press("updates-install");
    await until(n => n.waits === 2, "two reasons to wait");
    await picture("2-not-now");
    assert.match(asked(), /"install","anyway":\[\]/);
    await press("updates-anyway");
    assert.match(asked(), /"anyway":\["battery","alarm"\]/);
    await until(n => n.waits === 0, "set aside");
    write({ waiting: next, busy: { at: "get", part: 0.4 } });
    await until(n => n.busy, "it is at work");
    await picture("3-downloading");
    await press("updates-stop");
    assert.match(asked(), /"stop"/);
    write({ version: { ...version, number: 4, name: "0.4" }, back: version, restart: true, note: "Updated to 0.4", kept: ["etc/osmund/modem.conf"] });
    await until(n => !n.busy && n.number === 4, "done");
    await picture("4-done");
    await press("updates-back");
    await press("updates-back-yes");
    assert.match(asked(), /"back","anyway":\[\]/);
    t("take", "update", "/media/stick/x.update");
    await p.until(() => asked().includes('"path":"/media/stick/x.update"'), "a file");
    write({ version: { number: 0, name: "", notes: [] }, back: null, keys: 0, looked: 0, updated: 0 });
    await until(n => n.number === 0, "no key");
    await picture("5-no-key");
    await press("updates-file");
    await until(n => n.choosing === "update", "choosing a file");
    t("back"); await until(n => n.choosing === "" && n.page === "updates", "Back leaves the chooser");

    // ---- Backup, with the real program
    p.call("page", "backup");
    await until(n => n.page === "backup" && n.known, "its state");
    await picture("6-backup");
    await press("backup-make");
    await until(n => n.asking === "new", "a passphrase first");
    await picture("7-passphrase");
    t("type", "short"); await press("backup-pass-go");
    await until(n => n.berror !== "" && n.asking === "new", "too short");
    t("type", " but longer now"); await press("backup-pass-go");
    await until(n => n.asking === "again", "once more");
    t("type", "something else"); await press("backup-pass-go");
    await until(n => n.asking === "new" && n.berror !== "", "not the same");
    for (const _ of [1, 2]) { t("type", "four words in a row"); await press("backup-pass-go"); await sleep(400); }
    await until(n => n.view === "" && n.asking === "" && n.note.includes("Write it down"), "set");
    await press("backup-what"); await until(n => n.view === "what", "what"); await picture("8-what");
    t("back"); await until(n => n.view === "" && n.page === "backup", "Back, one at a time");
    await press("backup-where"); await until(n => n.view === "where", "where"); await picture("9-where");
    t("back"); await until(n => n.view === "", "and back");
    await press("backup-make");
    await until(n => !n.bbusy && n.note.startsWith("Made and checked"), "a backup");
    const made = fs.readdirSync(p.dir + "/Backups");
    assert.equal(made.length, 1);
    fs.rmSync(p.dir + "/Pictures/one.jpg");
    fs.writeFileSync(p.dir + "/Documents/Notes/shopping.md", "Bread\n");
    // As on another phone: its own key is gone, so the passphrase is asked for
    fs.rmSync(p.dir + "/.config/osmund/backup.key");
    t("take", "backup", path.join(p.dir, "Backups", made[0]));
    await until(n => n.asking === "open", "the passphrase");
    t("type", "wrong words in a row"); await press("backup-pass-go");
    await until(n => n.berror.includes("not the passphrase"), "the wrong one");
    t("type", "four words in a row"); await press("backup-pass-go");
    await until(n => n.inside > 2, "what is inside");
    await picture("10-inside");
    assert.ok(!fs.existsSync(p.dir + "/Pictures/one.jpg"), "looking changes nothing");
    await press("backup-put");
    await until(n => !n.bbusy && n.note.startsWith("Put back"), "put back");
    await picture("11-put-back");
    assert.equal(fs.readFileSync(p.dir + "/Pictures/one.jpg", "utf8"), "picture");
    assert.equal(fs.readFileSync(p.dir + "/Documents/Notes/shopping.md", "utf8"), "Bread\n");
    assert.equal(fs.readFileSync(p.dir + "/Documents/Notes/shopping (from backup).md", "utf8"), "Milk\n");
    assert.match(fs.readFileSync(p.dir + "/put-back", "utf8"), /Ann/);
    console.log(`OK: updates and backup (${style})`);
  } finally { p.stop(); }
}

if (process.argv[4]) await run(process.argv[4]);
else {
  // Each in a process of its own, side by side
  const me = fileURLToPath(import.meta.url);
  const codes = await Promise.all(["osmund", "ios", "android", "half"].map(s => new Promise(done => spawn(process.execPath, [me, shell, backup, s], { stdio: "inherit" }).on("exit", done))));
  process.exit(codes.some(c => c !== 0) ? 1 : 0);
}
