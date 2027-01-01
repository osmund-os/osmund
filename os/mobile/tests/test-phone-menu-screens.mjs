#!/usr/bin/env node
// SPDX-License-Identifier: MIT
// The menu on a phone's real session, in a compositor nobody sees: every way in, every entry, searches, and installs with
// a stand-in that is slow, fails or is stopped. Nothing is installed, called or changed.
//   test-phone-menu-screens.mjs <osmund-shell> [osmund | ios | android]     SWAY=path  PICTURES=folder
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { Phone, REPO, sleep, which } from "./lib/phone-rig.mjs";

const shell = process.argv[2] || which("osmund-shell"), sway = process.env.SWAY || which("sway");
if (!shell || !sway) { console.log("SKIP: needs osmund-shell and sway"); process.exit(); }
const probe = `    IpcHandler { target: "m"
        function rows(): string { return JSON.stringify(menuPanel.rows.map(r => r.head ? "# " + r.head : r.title + (r.side ? " [" + r.side + "]" : ""))); }
        function search(t: string): void { root.openMenu(true); menuPanel.search(t); }
        function enter(): void { keys_(); }
        function section(id: string): void { root.openMenu(false); menuPanel.section(id); }
        function entries(): string { return JSON.stringify(menuPanel.entries.map(e => [e.id, e.act.kind, e.act.to])); }
        function open(id: string): void { root.sheet = null; root.assistOpen = false; root.openMenu(false); const e = menuPanel.entries.find(e => e.id === id); menuPanel.open({ kind: "act", act: e.act, title: e.label }); }
        function now(): string { return JSON.stringify({ panel: root.panel, page: root.panel === "settings" ? settingsPanel.page : "", sheet: root.sheet ? root.sheet.title : "", ask: root.assistOpen, hud: root.hudText, locked: root.locked, get: menuPanel.getting ? menuPanel.at.get : "", stack: menuPanel.stack.length, typing: menuPanel.typing, mark: damage.open, job: getting.job, files: filesPanel.where.path, queue: getting.queue.length }); }
        function keys_(): void { const f = menuPanel.rows.find(r => !r.head); if (f) menuPanel.open(f); }
        function back(): void { root.goBack(); }
        function lock(on: bool): void { root.locked = on; }
        function clean(): void { root.sheet = null; root.assistOpen = false; root.hudText = ""; root.panel = ""; }
    }
`;
const apps = `#!/bin/bash
echo "$*" >> @DIR@/apps-asked
here() { [ -e "@DIR@/in-$1" ] && echo true || echo false; }
case $1 in
  list) printf '{"apps":['; n=0; for a in firefox:apt:firefox: brave:flatpak:brave: zen:flatpak:zen: signal:flatpak:signal: bitwarden:flatpak:bitwarden: python:apt::python3; do IFS=: read -r i h f r <<< "$a"; [ $n = 0 ] || printf ,; n=1; printf '{"id":"%s","how":"%s","in":%s,"file":"%s","run":"%s"}' $i $h $(here $i) "$f" "$r"; done; echo ']}' ;;
  look) if [ "$2" = signal ]; then echo '{"ok":false,"wrong":"phones","why":"There is no version of it for phones"}'; else echo '{"ok":true,"get":170000000,"use":444000000,"free":9000000000,"shared":true}'; fi ;;
  stop) touch @DIR@/stop ;;
  drop) rm -f "@DIR@/in-$2"; echo '{"ok":true}' ;;
  get) rm -f @DIR@/stop
    case $2 in
      zen) echo '{"ok":false,"wrong":"internet","why":"No internet. Check Wi-Fi and try again"}' ;;
      bitwarden) echo '{"ok":false,"wrong":"space","why":"There isn'"'"'t enough room on the phone"}' ;;
      python) echo 'rubbish {'; exit 3 ;;
      *) for p in 0.1 0.4; do echo '{"at":"download","stop":true,"part":'$p'}'; sleep 0.2; done
         while [ ! -e @DIR@/stop ] && [ ! -e @DIR@/go ]; do sleep 0.1; done
         [ -e @DIR@/stop ] && { echo '{"ok":false,"wrong":"stopped","why":"Stopped. Nothing was installed"}'; exit 0; }
         echo '{"at":"install","stop":false,"part":0.5}'; touch "@DIR@/in-$2"; echo '{"ok":true}' ;;
    esac ;;
esac
`;
const found = `#!/bin/bash
if [ "$1" = serve ]; then touch @DIR@/said-$2; exec tail -n 0 -s 0.1 -f @DIR@/said-$2; fi
q=$(cat); echo "$q" >> @DIR@/files-asked
case $q in
  *'"to":"menu"'*'"text":"song'*) page=$(sed 's/.*"page":\\([0-9]*\\).*/\\1/' <<< "$q"); sleep 0.3; echo '{"e":"list","page":'$page',"v":5,"n":1,"from":0,"crumbs":[],"rows":[{"n":"song.mp3","p":"@DIR@/Music/song.mp3","d":false,"w":"Music"}]}' >> @DIR@/said-menu ;;
esac
echo '{"ok":true}'
`;
const telephone = `#!/bin/sh
[ "$1" = watch ] && exec sleep 600
read -r q
case $q in *'"contacts"'*) echo '{"ok":true,"country":"GB","contacts":[{"id":4,"name":"Sonia Test","letter":"S","email":"","notes":"","favourite":false,"find":" sonia test","pad":"","numbers":[{"label":"Mobile","number":"+447700900123","show":"07700 900123","key":"7700900123"}]}]}' ;; *) echo '{"ok":true,"contacts":[],"threads":[],"groups":[],"country":"GB"}' ;; esac
`;
const desktop = name => `[Desktop Entry]\nType=Application\nName=${name}\nExec=true\n`;

async function run(style) {
  const p = await Phone.start(shell, sway, { style, probe, ready: /home/, files: { "lib/apps": apps, "lib/files": found, "lib/telephony": telephone, "bin/swaymsg": "#!/bin/sh\necho \"$*\" >> @DIR@/sway-asked\n", "bin/systemctl": "#!/bin/sh\necho \"$*\" >> @DIR@/systemctl-asked\n",
      "lib/assistant": "#!/bin/sh\necho \"$*\" >> @DIR@/assistant-asked\n", ".local/share/applications/songbird.desktop": desktop("Songbird"), ".config/osmund/look": style === "ios" ? "light\n" : "dark\n" },
    env: { OSMUND_MENU_FILE: REPO + "/os/linux/overlay/usr/share/obuntu/menu/obuntu-menu.json", OSMUND_FILES_HELPER: "@DIR@/lib/files" } });
  const t = p.target("m"), now = () => JSON.parse(t("now")), rows = () => JSON.parse(t("rows"));
  const until = (test, what) => p.until(() => test(now()), `${style}: ${what}: ${JSON.stringify(now())}`, 20000);
  const picture = async what => { if (process.env.PICTURES) { await sleep(500); p.picture(`${process.env.PICTURES}/${style}-${what}.png`); } };
  const said = f => { try { return fs.readFileSync(path.join(p.dir, f), "utf8"); } catch { return ""; } };
  const press = async id => { const n = p.tree().nodes.find(n => n.id === id); assert.ok(n, `${style}: ${id} is there`); assert.ok(n.h >= 48 && n.w >= 48, `${id} is big enough: ${n.w}x${n.h}`); p.press(id); await sleep(250); };
  try {
    p.tools();
    t("search", ""); await until(n => n.panel === "menu", "warm"); t("clean");
    // ---- The ways in, with a finger
    await sleep(600);
    await (style === "ios" ? p.finger.swipe(240, 560, 240, 760) : p.finger.tap(200, style === "android" ? 962 : 940));
    await until(n => n.panel === "menu" && n.typing, "the search box, or the swipe");
    assert.deepEqual(rows(), ["Apps", "Connect", "Look & feel", "AI & voice", "Capture", "Devices", "Privacy & security", "System", "Help"]);
    await picture("1-menu");
    t("back"); await until(n => n.panel === "menu" && !n.typing, "Back: the keyboard first");
    t("back"); await until(n => n.panel === "", "then the menu");
    p.write("buttons.json", { seq: 2, screen_off: false, event: "action", name: "search" });
    await until(n => n.panel === "menu", "a side button"); t("clean");
    p.call("go", "apps"); await sleep(400); await press("apps-menu"); await until(n => n.panel === "menu" && !n.typing, "Menu, above all apps");

    // ---- Sections are pages, and Back goes one up
    await press("row-menu-apps"); await until(n => n.stack === 1, "a section");
    await press("row-menu-apps_get"); await until(n => n.stack === 2, "a section in it"); await picture("2-get-apps");
    await press("row-menu-get_browser"); assert.equal(rows()[0], "Zen");
    t("back"); t("back"); t("back"); await until(n => n.stack === 0 && n.panel === "menu", "back to the top");

    // ---- Every entry opens something
    const entries = JSON.parse(t("entries"));
    assert.ok(entries.length > 70);
    for (const [id, kind, to] of entries) {
      t("clean"); t("open", id);
      const n = now(), what = `${style}: ${id} (${kind}:${to}): ${JSON.stringify(n)}`;
      if (kind === "get") { assert.equal(n.get, to, what); continue; }
      if (kind === "page") { assert.deepEqual([n.panel, n.page], ["settings", to], what); continue; }
      if (kind === "web") { await p.until(() => said("sway-asked").includes(to), what); continue; }
      if (kind === "do") {
        if (to === "ask") assert.ok(n.ask, what);
        else if (to === "talk") await p.until(() => said("assistant-asked").includes("listen"), what);
        else if (to === "lock") { assert.ok(n.locked, what); t("lock", "false"); }
        else if (to === "screenshot") await p.until(() => fs.existsSync(p.dir + "/Pictures/Screenshots") && fs.readdirSync(p.dir + "/Pictures/Screenshots").length === 1, what);
        else assert.match(n.sheet, /\?$/, what + " asks first");
        continue;
      }
      if (to === "damage") { assert.ok(n.mark, what); t("back"); p.call("look", "none"); }
      else if (to === "remove") { assert.equal(n.stack, 1, what); assert.ok(rows().includes("Songbird") && !["Phone", "Settings", "Files", "Tailscale", "Assistant"].some(a => rows().includes(a)), "only what can go");  }
      else if (to === "share") assert.equal(n.panel, "files", what);
      else assert.equal(n.panel, to, what);
    }
    assert.equal(said("systemctl-asked"), "", "nothing restarted or turned off by being opened");
    assert.ok(!/^get /m.test(said("apps-asked")), "looking at an app installs nothing");
    t("clean");

    // ---- A search, in order
    t("search", "song"); await p.until(() => rows().includes("song.mp3"), "files are found", 20000);
    assert.deepEqual(rows(), ["# Apps", "Songbird", "# Files", "song.mp3", "# Web", "Search the web", "Ask the assistant"]);
    t("search", "so"); await sleep(400);
    assert.deepEqual(rows().filter(r => r.startsWith("# ")), ["# Apps", "# Contacts", "# Settings", "# Menu", "# Web"]); await picture("3-search");
    t("search", "5 km in miles"); assert.ok(rows().slice(0, 2).join().startsWith("# Answer,3.1"), rows().join());
    t("search", "12*(3+4)"); assert.equal(rows()[1], "84"); await picture("4-sum");
    t("enter"); await until(n => n.hud === "Copied 84", "a result is copied");
    t("search", "sonia"); t("enter"); await until(n => n.panel === "contacts", "a contact");
    t("search", "sounds"); t("enter"); await until(n => n.panel === "settings" && n.page === "sounds", "a setting, on its own page");
    for (const q of ["((", "\\", "$(reboot)", "😀", "é", "çırağan", "日本語", "20°C in F", "6÷2", "<b>", "x".repeat(900)]) { t("search", q); assert.ok(rows().includes("Ask the assistant"), q.slice(0, 9)); }
    t("search", "cheap flights"); t("enter"); await p.until(() => said("sway-asked").includes('firefox --search "cheap flights"'), "the web");

    // ---- Installing
    const page = async (id, name) => { t("section", "install.browser"); t("search", "install " + name); await sleep(200); const at = rows().findIndex(r => r.startsWith(name)); assert.ok(at > 0, name + ": " + rows()); t("open", id); await until(n => n.get !== "", name); await sleep(700); };
    const text = id => (p.tree().nodes.find(n => n.id === id) || {}).name || "";
    await page("brw_brave", "Brave"); await picture("5-app");
    await press("get-install"); await until(n => n.job && n.job.part === 0.4, "progress"); await picture("6-progress");
    assert.match(text("get-now"), /40%/);
    await page("signal", "Signal"); assert.match(text("get-wrong"), /no version of it for phones/);
    await page("brw_zen", "Zen"); await press("get-install"); await until(n => n.queue === 1, "one waits for the other");
    await page("brw_brave", "Brave"); await press("get-stop"); await until(n => !n.job || n.job.id === "zen", "stopped");
    await until(n => !n.job, "the next one had its turn");
    assert.ok(!fs.existsSync(p.dir + "/in-brave"), "nothing was installed");
    await page("brw_zen", "Zen"); assert.match(text("get-wrong"), /No internet/); await picture("7-wrong");
    await page("bitwarden", "Bitwarden"); await press("get-install"); await p.until(() => /room/.test(text("get-wrong")), "no room");
    await page("dev_py", "Python"); await press("get-install"); await p.until(() => /isn't running/.test(text("get-wrong")), "an answer that makes no sense");
    fs.writeFileSync(p.dir + "/go", "");
    await page("brw_brave", "Brave"); await press("get-install"); await p.until(() => p.tree().nodes.some(n => n.id === "get-remove"), "installed", 20000); await picture("8-installed");
    t("section", "install.browser"); assert.ok(rows().includes("Brave [Installed]"), rows().join());
    await page("brw_brave", "Brave"); await press("get-remove"); await press("get-really"); await p.until(() => p.tree().nodes.some(n => n.id === "get-install"), "removed", 20000);

    // ---- What first-time setup left for the first unlock. Never while locked, and once
    t("clean"); t("lock", "true");
    console.log(`OK: ${style}: ${entries.length} entries, searches and installs`);
  } finally { p.stop(); }
  const q = await Phone.start(shell, sway, { style, probe, view: "locked", ready: /locked/, files: { "lib/apps": apps, ".config/osmund/setup-next.json": '{"apps":["brave","nobody-knows-this"],"ai":true}\n', "go": "" }, env: { OSMUND_MENU_FILE: "/not/there", OSMUND_MENU_SPARE: REPO + "/os/linux/overlay/usr/share/obuntu/menu/obuntu-menu.json", OSMUND_FILES_HELPER: "/bin/false" } });
  try {
    const t = q.target("m"), asked = () => { try { return fs.readFileSync(q.dir + "/apps-asked", "utf8"); } catch { return ""; } };
    await sleep(2500);
    assert.ok(!asked().includes("get "), "nothing installs on a locked phone");
    t("lock", "false");
    await q.until(() => fs.existsSync(q.dir + "/in-brave"), "what was ticked in setup installs after the first unlock", 20000);
    assert.equal(JSON.parse(t("now")).panel, "assistant", "and AI can be set up");
    assert.deepEqual(asked().split("\n").filter(l => l.startsWith("get ")), ["get brave"]);
    await q.until(() => fs.readFileSync(q.dir + "/.config/osmund/setup-next.json", "utf8").trim() === "{}", "and only once");
    console.log(`OK: ${style}: what setup left for the first unlock`);
  } finally { q.stop(); }
}
for (const style of process.argv[3] ? [process.argv[3]] : ["osmund", "ios", "android"]) await run(style);
