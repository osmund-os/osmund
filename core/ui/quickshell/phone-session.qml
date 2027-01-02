//@ pragma AppId uk.osmund.mobile.session
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import QtQuick
import qs.controls
import qs.home
import qs.overlays
import qs.panels
import qs.theme

// OSmund on a phone after setup: home, status bar, navigation bar, panels and the lock screen.
// Each is its own window on the compositor, so real Linux apps open between the bars.
ShellRoot {
    id: root
    property bool locked: Quickshell.env("OSMUND_PHONE_VIEW") !== "home"
    property bool screenOff: false
    property bool proxNear: false
    property string panel: ""          // menu | apps | recents | shade | settings | dialer | messages | contacts | ai | camera | clock | files | tailscale | bluetooth | about | calculator | notes | calendar | photos | weather | install | appsettings | starting
    property string timeText: Qt.formatTime(new Date(), "HH:mm")
    property string wifiText: "Offline"
    property int buttonSeq: -1
    property string hudText: ""
    property real hudLevel: -1

    onLockedChanged: { if (locked) { panel = ""; assistOpen = false; note = null; noteQueue = []; } helper.locked(locked); }

    // Calls, texts and contacts. A call has the whole screen, on the lock screen too, and lights a dark one.
    PhoneComms {
        id: link
        onTextsChanged: { root.findCode(); if (link.textsKnown) noter.own("messages", noter.texts(link.threads)); }
        onRecentsChanged: root.noteCalls()
        onMissedChanged: root.noteCalls()
        onTextArrived: name => {
            if (noter.loaded) return;
            root.hudLevel = -1;
            root.hudText = root.locked ? "New message" : "New message from " + name;
            root.hudOpens = "messages";
            hudTimer.restart();
        }
        onPhaseChanged: { root.callPhase = link.phase; if (link.phase === "incoming") root.litForCall = true; else if (link.phase === "") root.litForCall = false; }
        onHiddenChanged: root.callHidden = link.hidden
        onModemChanged: root.modem = link.modem
    }
    // Notifications: from apps, and the phone's own. A card drops in only where nothing matters more: never on the
    // lock screen, over a call, an alarm, a question, or anything of the assistant. Then it waits, or is only listed
    PhoneNotes {
        id: noter
        onArrived: n => root.noteCame(n)
        onChanged: {
            root.noteDots = noter.dots;
            root.noteRows = noter.lock.rows.length;
            root.notesOn = noter.loaded;
            root.noteMany = noter.many;
            root.noteQuiet = noter.quiet.on;
            // Read or taken back while its card is up
            if (root.note) { const now = noter.find(root.note.id); if (now) root.note = now; else root.noteAway(); }
        }
    }
    property var notes: null
    property bool notesOn: false
    property var noteDots: ({})
    property int noteRows: 0
    property int noteMany: 0
    property bool noteQuiet: false
    property var note: null            // on the card
    property var noteQueue: []         // and after it: { note, at }
    property bool noteOut: false       // the card leaves
    property int noteStay: 6000        // ms. One that matters stays twice as long, and one with others behind it shorter
    readonly property bool noteRoom: !root.locked && !root.dark && root.callPhase !== "incoming" && !root.callShown && !root.ringing && !root.assistOpen && !root.assistBusy && root.sheet === null && !root.volumeAll && !damage.asking && root.hudText === "" && root.panel !== "shade"
    readonly property bool noteShown: root.note !== null && root.noteRoom && !root.noteOut
    function noteCalls() { if (link.callsKnown) noter.own("dialer", noter.calls(link.recents, link.missed)); }
    function noteCame(n) {
        if (n.feel && root.callPhase === "") typist.buzz(40, 40);
        if (!n.card || root.locked || root.dark || root.panel === "shade" || (n.own && root.panel === n.key)) return;
        if (root.note && root.note.id === n.id && !root.noteOut) { noteTimer.restart(); return; }
        root.noteQueue = root.noteQueue.filter(q => q.note.id !== n.id).concat([{ note: n, at: Date.now() }]).slice(-4);
        if (!root.note) root.noteNext();
    }
    function noteNext() {
        // One that could not be shown for a while is no news any more
        const left = root.noteQueue.filter(q => Date.now() - q.at < 30000 && noter.find(q.note.id));
        root.noteQueue = left.slice(1);
        root.noteOut = false;
        root.note = left.length > 0 ? left[0].note : null;
    }
    // While the phone slept, hours may have passed (noter.look() runs in onDarkChanged below)
    function noteAway() { if (!root.note || root.noteOut) return; root.noteOut = true; noteNextTimer.restart(); }
    Timer { id: noteTimer; interval: root.noteQueue.length > 0 ? Math.round(root.noteStay * 0.6) : root.note && root.note.urgency === 2 ? 2 * root.noteStay : root.noteStay; running: root.noteShown; onTriggered: root.noteAway() }
    Timer { id: noteNextTimer; interval: Theme.normal + 40; onTriggered: root.noteNext() }
    // Nothing to show it on for a while: it stays in the list
    Timer { interval: 30000; running: root.note !== null && !root.noteRoom; onTriggered: { root.note = null; root.noteNext(); } }
    // A tap opens what it is about, in front. A button only tells the app, unless that is frozen and can't hear it
    function noteOpen(n, action) {
        if (root.locked || !n) return;
        if (root.note && root.note.id === n.id) root.noteAway();
        if (n.own) {
            noter.away(n.id);
            if (n.key === "messages") root.writeTo(n.opens);
            else if (n.key !== "battery") root.openApp(n.key);
            else root.panel = "";
            return;
        }
        const tap = action === "default", win = root.openApps.find(a => n.family.indexOf(a.id) >= 0) || root.openApps.find(a => String(a.app).toLowerCase() === n.key.toLowerCase());
        if (win && (tap || win.frozen)) { root.panel = ""; root.apps(["show", String(win.id)]); }
        else if (tap && !win) {
            const a = home.allAppsList.find(a => String(a.id).toLowerCase() === n.key.toLowerCase());
            if (a) home.launch(a); else { root.panel = ""; root.say(n.name + " is not open"); }
        }
        noter.act(n.id, action);
    }
    onPanelChanged: {
        if (root.panel === "files" && noter.many > 0) noter.clear("files");
        if (root.everydayShown && root.everydayPage !== root.panel) everydaySoon.restart();
    }
    PhoneVolume {
        id: sounds
        onCurrentChanged: root.volumeBar = sounds.current
        onAllChanged: root.volumeAll = sounds.all
        onLevelsChanged: root.volumeLevels = sounds.levels
        onSilentChanged: root.volumeSilent = sounds.silent
    }
    property string volumeBar: ""
    property bool volumeAll: false
    property bool volumeSilent: false
    property var volumeLevels: ({ ringer: 0, media: 0, call: 0, alarm: 0 })
    readonly property var volumeKinds: [
        { id: "ringer", name: "Ringer", icon: root.volumeSilent ? "mute-bell" : "bell" },
        { id: "media", name: "Media", icon: "sound" },
        { id: "call", name: "Call", icon: "phone" },
        { id: "alarm", name: "Alarm", icon: "clock" }
    ]
    readonly property var volumeKind: root.volumeKinds.find(k => k.id === root.volumeBar) || root.volumeKinds[1]
    readonly property real volumeLevel: root.volumeBar === "" ? 0 : root.volumeLevels[root.volumeBar]
    // ---- Short menus from the bottom: an app held in the list, the power button held down
    property var sheet: null           // { kind, id, title, items }
    readonly property var powerItems: [
        { id: "poweroff", name: "Power off", icon: "power", danger: true },
        { id: "reboot", name: "Restart", icon: "restart" },
        { id: "lock", name: "Lock", icon: "lock" }
    ]
    function appMenu(id) {
        const app = home.appNamed(id), there = home.onHome(id);
        if (!app) return;
        // Our own apps stay
        const gone = app.glyph || app.own ? [] : [ { id: "uninstall", name: "Uninstall", icon: "trash", danger: true } ];
        if (app.android) gone.unshift({ id: "details", name: "App settings", icon: "settings" });
        root.sheet = { kind: "app", id: id, title: app.name, items: there ? [ { id: "open", name: "Open", icon: "apps" }, { id: "remove", name: "Remove from home", icon: "minus" } ] : [ { id: "open", name: "Open", icon: "apps" }, { id: "addone", name: "Add to home", icon: "plus" } ] };
        root.sheet = Object.assign({}, root.sheet, { items: root.sheet.items.concat(gone) });
    }
    function say(words) { root.hudLevel = -1; root.hudOpens = ""; root.hudText = words; hudTimer.restart(); }
    function sheetChosen(what) {
        const s = root.sheet;
        root.sheet = null;
        if (what === "open") home.launch(home.appNamed(s.id));
        else if (what === "remove") { home.remove(s.id); root.say(s.title + " is still in all apps"); }
        else if (what === "addone") root.say(home.add(s.id) ? s.title + " is on home" : "Home is full. Remove an app first");
        else if (what === "uninstall") root.askApps("can-remove", s);
        else if (what === "details") root.showAndroid(s.id.slice(8));
        else if (s.kind === "android") { if (what !== "no") android.ask({ cmd: "uninstall", package: s.id.slice(8), keep_data: what === "keep" }, r => root.say(r.ok ? "Uninstalling" : android.words(r))); }
        else if (what === "really") { root.say("Uninstalling " + s.app); root.askApps("remove", s); }
        else if (what === "lock") root.locked = true;
        else if (what === "follow") root.openLink(s.url);
        else if (what.indexOf("use-") === 0) reader.ask({ cmd: "choose", kind: s.id, id: what.slice(4), value: s.value }, (r, asked) => { if (r.ok) root.openPlace(asked.kind, asked.value); else root.say(r.error); });
        else if (s.kind === "power" && (what === "poweroff" || what === "reboot")) Quickshell.execDetached(["systemctl", what]);
    }
    // Uninstalling: first whether it may go, then the question, then the deed
    property var going: null
    function askApps(what, s) {
        if (String(s.id).indexOf("android.") === 0) {
            root.sheet = { kind: "android", id: s.id, title: "Uninstall " + s.title + "?", items: [ { id: "all", name: "Uninstall", icon: "trash", danger: true }, { id: "keep", name: "Uninstall, keep its files", icon: "folder" }, { id: "no", name: "Keep it", icon: "close" } ] };
            return;
        }
        if (appsProc.running) { root.say("Still busy with the last one"); return; }
        root.going = { what: what, id: s.id, name: s.app || s.title };
        appsProc.command = ["/usr/lib/osmund/apps", what, s.id];
        appsProc.running = true;
    }
    Process {
        id: appsProc
        stdout: StdioCollector { id: appsOut }
        onExited: (code, status) => {
            const g = root.going;
            let r = {};
            try { r = JSON.parse(appsOut.text); } catch (e) {}
            if (g.what === "can-remove") {
                if (r.can === true) root.sheet = { kind: "sure", id: g.id, app: g.name, title: "Uninstall " + g.name + (r.how === "web" ? "? You will be signed out" : "?"), items: [ { id: "really", name: "Uninstall", icon: "trash", danger: true }, { id: "no", name: "Keep it", icon: "close" } ] };
                else root.say(g.name + " stays. " + (r.why || "It could not be checked"));
            } else if (r.ok === true) { home.remove(g.id); root.say(g.name + " is uninstalled"); }
            else root.say(g.name + " is still here. " + (r.why || "It could not be uninstalled"));
        }
    }
    // ---- The menu, as Super+Space opens it on a computer. It says what was chosen; where that is, is known here
    function openMenu(typing) { menuPanel.show(typing); root.panel = "menu"; }
    // Pages that are still being built, for entries that wait for theirs
    readonly property var menuHas: ({ ai: typeof aiPanel !== "undefined", install: typeof installPanel !== "undefined", appsettings: typeof appsSettings !== "undefined", tasks: assistantPage.showTasks !== undefined })
    function menuAct(act) {
        if (root.locked || !act) return;
        const to = act.to;
        if (act.kind === "web") { root.openLink(to); return; }
        if (act.kind === "page") { root.panel = "settings"; settingsPanel.openRow(to); return; }
        if (act.kind === "open") {
            if (to === "damage") { root.panel = ""; damage.start(); }
            else if (to === "share") { root.openApp("files"); root.say("Hold a file, then Share"); }
            else if (to === "downloads") { root.panel = ""; root.sway("exec /usr/lib/osmund/phone-files \"$HOME/Downloads\""); }
            else if (to === "remove") menuPanel.go("remove");
            else root.openApp(to);
            return;
        }
        if (to === "ask") { root.panel = ""; root.assistOpen = true; }
        else if (to === "talk") { root.panel = ""; root.buttonAction("assistant"); }
        else if (to === "lock") root.locked = true;
        else if (to === "screenshot") { root.panel = ""; root.hudText = ""; shotTimer.restart(); }
        else if (to === "reboot" || to === "poweroff") root.sheet = { kind: "power", id: "", title: to === "reboot" ? "Restart the phone?" : "Turn the phone off?", items: [ { id: to, name: to === "reboot" ? "Restart" : "Power off", icon: to === "reboot" ? "restart" : "power", danger: true }, { id: "no", name: "Cancel", icon: "close" } ] };
    }
    // Once the menu is off the screen
    Timer { id: shotTimer; interval: 500; onTriggered: shotProc.running = true }
    Process {
        id: shotProc
        command: ["sh", "-c", "mkdir -p \"$HOME/Pictures/Screenshots\" && grim \"$HOME/Pictures/Screenshots/osmund-$(date +%Y%m%d-%H%M%S).png\""]
        onExited: (code, status) => root.say(code === 0 ? "Screenshot saved in Pictures" : "Screenshot failed")
    }
    PhoneGetter {
        id: getting
        onFinished: (id, name, what, reply) => {
            if (reply.ok === true && what === "drop" && getting.known[id]) home.remove(getting.known[id].file);
            // The page that started it says so itself
            if (root.panel === "menu" && menuPanel.getting && menuPanel.at.get === id) return;
            root.say(reply.ok === true ? name + (what === "get" ? " is installed" : " is removed") : reply.wrong === "stopped" ? name + " was not installed" : name + ": " + (reply.why || "it did not work"));
        }
    }
    property var getter: null
    // What was chosen in first-time setup and waits for the first unlock: apps to install, and AI to set up. Once
    property var setupNext: null
    FileView {
        id: nextFile
        path: Quickshell.env("HOME") + "/.config/osmund/setup-next.json"
        printErrors: false
        onLoaded: { try { const n = JSON.parse(text()); if (n && (n.ai === true || (Array.isArray(n.apps) && n.apps.length > 0))) root.setupNext = n; } catch (e) {} }
    }
    Timer {
        interval: 1500
        running: root.setupNext !== null && !root.locked && menuPanel.entries.length > 0
        onTriggered: {
            const n = root.setupNext, apps = Array.isArray(n.apps) ? n.apps : [];
            root.setupNext = null;
            nextFile.setText("{}\n");
            let many = 0;
            for (const e of menuPanel.entries) if (e.act.kind === "get" && apps.indexOf(e.act.to) >= 0) { getting.get(e.act.to, e.label); many += 1; }
            if (n.ai === true) root.panel = "assistant";
            if (many > 0) root.say(many === 1 ? "Installing the app you chose" : "Installing the " + many + " apps you chose");
        }
    }

    // What a button was set to do, in Settings
    function buttonAction(what) {
        if (what === "menu") root.sheet = { kind: "power", id: "", title: "Power", items: root.powerItems };
        else if (what === "search") { if (root.locked) root.say("Unlock to use the menu"); else root.openMenu(true); }
        else if (what === "silent") sounds.flipSilent();
        else if (what === "camera") { if (root.locked) root.say("Unlock to use the camera"); else root.openApp("camera"); }
        else if (what === "half") damage.flip();
        else if (what === "assistant") Quickshell.execDetached(["/usr/lib/osmund/assistant", "listen"]);
    }
    // Bindings go through this: set once the object is whole, or they would never see it change
    property var comms: null
    Component.onCompleted: { Theme.keys = typist; Theme.words = reader; Theme.awake = !root.dark && !root.proxBlank; root.comms = link; root.notes = noter; root.droid = android; root.question = android.question; root.alarms = bells; root.assist = helper; root.getter = getting; root.blueRadio = bluez; root.blue = bluez.now; root.hearBells(); Everyday.awake = root.lookedAt; }

    // Bluetooth. Only while its page is open and looked at can the phone be found, and pair
    PhoneBluez { id: bluez; open: root.bluePage; onNowChanged: root.blue = bluez.now }
    property var blue: ({ present: false, on: false, name: "", searching: false, devices: [], near: [], ask: null, note: { id: 0, text: "" }, playing: false, keyboard: false, outputs: [], set: { answers: true, keys_too: false } })
    property var blueRadio: null
    property bool blueFromSettings: false
    readonly property bool bluePage: root.panel === "bluetooth" && !root.locked && !root.dark && !root.callShown && !root.ringShown
    readonly property string blueLine: !root.blue.present ? "Not found" : !root.blue.on ? "Off" : root.blue.devices.filter(d => d.connected).map(d => d.name).join(", ") || "On, nothing connected"

    // ---- Android apps: installing, opening and what they ask (docs/ANDROID-APPS-API.md)
    PhoneAndroid {
        id: android
        onSaid: text => root.say(text)
        onQuestionChanged: root.question = android.question
        onArrived: (path, name) => { root.say(name + " has arrived. Tap to look at it"); root.hudOpens = "install"; root.apkPath = path; }
        onFinished: job => {
            if (job.what === "uninstall" && job.state === "done") home.remove("android." + job.package);
            // The page that started it says so itself
            if (root.panel === "install" && job.what !== "uninstall") return;
            root.say(android.ending(job));
        }
    }
    property var droid: null
    property var question: null
    property string apkPath: ""
    readonly property var androidBadges: { const n = {}, b = root.droid ? root.droid.badges : {}; for (const k of Object.keys(b)) n["android." + k] = Number(b[k]) || 0; return n; }
    // Never over the lock screen, a call or an alarm. It waits, and the app gets nothing meanwhile
    readonly property bool questionShown: root.question !== null && !root.locked && !root.dark && root.callPhase === "" && !root.ringing
    function install(path) { root.panel = "install"; installPanel.open(path); }
    function showAndroid(pkg) { root.panel = "appsettings"; appsSettings.show(pkg, true); }
    function openAndroid(app) {
        const had = root.openApps.find(a => a.app === String(app.id));
        if (had) { root.panel = ""; root.apps(["show", String(had.id)]); return; }
        android.open(app);
        root.panel = "starting";
    }
    onOpenAppsChanged: if (android.seen(root.openApps) && root.panel === "starting") root.panel = ""

    // Alarms and timers. One that rings has the whole screen, on the lock screen too, and lights a dark
    // one. During a call it is a small card, so the call can still be ended.
    PhoneAlarms {
        id: bells
        awake: !root.dark
        onNextShortChanged: root.hearBells()
        onRingsChanged: root.hearBells()
        // The clocks changed, or the phone is in another zone: the calendar's reminders are at other moments
        onOffsetChanged: Everyday.remind()
        onMissedChanged: if (bells.loaded) noter.own("clock", noter.alarms(bells.missed))
    }
    // Once more when the session is whole: what was read before that told nobody
    function hearBells() { root.nextAlarm = bells.nextShort || ""; root.ringing = bells.rings.length > 0; root.litForRing = bells.rings.some(r => !r.quiet); }
    property var alarms: null
    property string nextAlarm: ""
    property bool ringing: false
    property bool litForRing: false
    readonly property bool ringShown: root.ringing && root.callPhase === "" && !root.dark
    readonly property bool ringCard: root.ringing && root.callPhase !== "" && root.callPhase !== "incoming" && !root.dark
    readonly property int missedAlarms: root.alarms ? root.alarms.missed.length : 0

    // The assistant. Its sheet opens when it is asked for, from here or from the power button, and gets out
    // of the way while it uses the screen: then the sign with Stop stays. While it listens or acts there is
    // always one or the other, on the lock screen and a dark screen too.
    PhoneAssist {
        id: helper
        onPhaseChanged: {
            root.assistBusy = helper.busy;
            if (helper.busy && !helper.thread && !root.assistOpen) root.assistOpen = true;
            // A thread of the AI app only needs the sheet for its card
            if (helper.thread && !helper.busy) { root.assistOpen = false; root.aiActing = false; }
            if (helper.thread && helper.busy) root.aiActing = true;
        }
        onWorkingChanged: root.assistWorking = helper.working
        onUsingChanged: root.assistUsing = helper.using
        onYoursChanged: root.assistYours = helper.yours !== ""
        onCardChanged: { root.assistCard = !!helper.card; if (helper.thread) root.assistOpen = root.assistCard; }
        onReadyChanged: root.aiReady(helper.ready)
        onSignChanged: root.assistSign = helper.sign
        onLoadedChanged: helper.locked(root.locked)
        onFinished: {
            if (root.locked) { assistAway.restart(); return; }
            if (!helper.away) return;
            if (helper.thread) { root.say(helper.answer); return; }
            // What was asked for is there to see
            root.closeAssist();
            root.hudLevel = -1;
            root.hudOpens = "";
            root.hudText = helper.answer;
            hudTimer.restart();
        }
    }
    property var assist: null
    property bool assistOpen: false
    property bool assistBusy: false
    property bool assistWorking: false
    property bool assistUsing: false   // it is using an app: its bar and frame show
    property bool assistYours: false   // and the person has the phone for a moment
    property bool assistCard: false
    property bool aiActing: false
    // The AI app's page gets out of the way while its thread uses the screen. Then the app in front has everything,
    // the keyboard and Back too, as if no page were open
    readonly property bool aiAway: root.panel === "ai" && root.aiActing && root.assistWorking
    readonly property string shownPanel: root.aiAway ? "" : root.panel
    property var aiWaiting: null       // an answer of the AI app that nobody has seen
    function aiReady(what) {
        root.aiWaiting = what;
        noter.own("ai", what ? [{ tag: String(what.id), stamp: "1", title: "OSmund AI has answered", body: String(what.title), count: 1, at: 0 }] : []);
        if (noter.loaded) return;
        if (!what || (root.panel === "ai" && !root.locked)) return;
        root.hudLevel = -1;
        root.hudText = root.locked ? "OSmund AI has answered" : "OSmund AI: " + what.title;
        root.hudOpens = "ai";
        hudTimer.restart();
    }
    property string assistSign: ""
    readonly property bool sheetShown: root.assistOpen && !root.dark && (!root.assistWorking || root.assistCard)
    readonly property bool signShown: root.assistBusy && !root.sheetShown && !root.dark && !root.assistUsing
    readonly property bool usingShown: root.assistUsing && !root.sheetShown && !root.dark && !root.locked
    // What of ours lies over an app now, on the whole screen. The assistant paints it over in pictures and doesn't tap
    // there. So too with what is kept black of a broken screen
    function covers() {
        const w = DisplaySafeArea.partW, tall = DisplaySafeArea.partH, left = DisplaySafeArea.left, top = DisplaySafeArea.top, all = [];
        for (const k of DisplaySafeArea.part.kept) all.push([k.x, k.y, k.width, k.height]);
        const add = (x, y, wide, high) => all.push([left + x, top + y, wide, high]);
        // The bar moves down for a broken spot, and is over the app then
        const bar = DisplaySafeArea.clearOf(0, 0, w, Theme.phoneBarH);
        if (root.usingShown && bar > 0) add(0, bar, w, Theme.phoneBarH);
        if (root.keysShown) add(0, tall - Theme.phoneNavH - root.pageLift - keys.implicitHeight, w, keys.implicitHeight);
        if (root.noteShown) add(0, DisplaySafeArea.clearOf(0, Theme.phoneBarH + 4, w, noteCard.height), w, noteCard.height);
        if (root.hudText !== "") add(0, DisplaySafeArea.clearOf(0, 56, w, 72), w, 72);
        if (root.volumeBar !== "") add(w - 78, DisplaySafeArea.clearOf(w - 78, DisplaySafeArea.low ? Math.round((tall - 300) / 2) : 300, 64, 300), 64, 300);
        if (root.ringCard) add(0, DisplaySafeArea.clearOf(0, 56, w, 136), w, 136);
        if (root.sheet !== null || root.volumeAll || root.questionShown) add(0, 0, w, tall);
        return all;
    }
    Timer { id: assistAway; interval: 8000; onTriggered: if (root.locked && !root.assistBusy) root.closeAssist() }
    function closeAssist() { answerPicker.end(); assistantSheet.about = ""; root.assistOpen = false; helper.close(); }
    // ---- The everyday apps. One of them is there at a time, made when it is opened and kept until another is: every
    // page that is there takes room in our engine, which has a limit, and time at the start, which nobody has
    readonly property var everydayApps: ["calculator", "notes", "calendar", "photos", "weather"]
    readonly property bool everydayShown: root.everydayApps.indexOf(root.panel) >= 0
    property string everydayPage: ""
    readonly property bool lookedAt: !root.locked && !root.screenOff
    onLookedAtChanged: Everyday.awake = root.lookedAt
    property var everydayNext: null    // what to do in it once it is there
    // The one before sees that it is hidden, and keeps what was written, before it goes
    // First it goes, and only when its room is given back does the next one come
    Timer { id: everydaySoon; interval: 10; onTriggered: if (root.everydayShown && root.everydayPage !== root.panel) { if (root.everydayPage === "") root.everydayPage = root.panel; else { root.everydayPage = ""; everydaySoon.restart(); } } }
    Component { id: calculatorPage; PhoneCalculator {} }
    Component { id: notesPage; PhoneNotebook {} }
    Component { id: weatherPage; PhoneWeather {} }
    Component { id: calendarPage; PhoneCalendar {} }
    Component { id: photosPage; PhonePhotos { onOpenLink: url => root.openLink(url); onAppOpened: root.panel = "" } }
    function openEveryday(id, what) {
        root.everydayNext = { page: id, what: what };
        root.panel = id;
        if (root.everydayPage === id) root.everydayReady();
    }
    function everydayReady() {
        const n = root.everydayNext, page = everyday.item;
        if (!n || !page || n.page !== root.everydayPage) return;
        root.everydayNext = null;
        page.asked(n.what);
    }
    // For the assistant only: where things are, and opening what it was asked to open. It answers "ok" or
    // what is wrong. Nothing here works while the phone is locked, and nothing here can unlock it.
    IpcHandler {
        target: "assistant"
        function whereabouts(): string {
            const a = root.openApps.find(a => a.front);
            return JSON.stringify({
                locked: root.locked, panel: root.shownPanel, page: root.panel === "settings" ? settingsPanel.page : "",
                app: a ? a.id : 0, app_name: a ? String(a.title || a.app) : "", sheet: root.sheetShown, covers: root.covers(),
                busy: root.callPhase === "incoming" ? "ringing" : root.callPhase !== "" ? "call" : root.ringing ? "ring" : root.questionShown ? "question" : "",
                listens: typist.talk !== null
            });
        }
        function apps(): string { return JSON.stringify(home.allAppsList.map(a => ({ id: String(a.id), name: String(a.name) }))); }
        function launch(id: string): string {
            if (root.locked) return "Unlock the phone first";
            const a = home.allAppsList.find(a => String(a.id) === String(id));
            if (!a) return "That app is gone";
            home.launch(a);
            return "ok";
        }
        function page(name: string): string {
            if (root.locked) return "Unlock the phone first";
            if (["about", "clock", "tailscale", "assistant", "bluetooth"].indexOf(name) >= 0) { root.panel = name; return "ok"; }
            root.panel = "settings";
            settingsPanel.page = name;
            if (name === "wifi") { settingsPanel.refreshWifi(); settingsPanel.scanNetworks(true); }
            return "ok";
        }
        function goHome(): string { if (root.locked) return "Unlock the phone first"; root.goHome(); return "ok"; }
        function goBack(): string { if (root.locked) return "Unlock the phone first"; root.goBack(); return "ok"; }
    }

    property string shellMark: Quickshell.env("OSMUND_SHELL_MARK") || ""
    Timer { interval: 60000; running: root.shellMark !== ""; onTriggered: root.shellMark = "" }
    IpcHandler { target: "keeper"; function seen(): void { root.shellMark = ""; } }

    readonly property int missed: root.comms ? root.comms.missed : 0
    readonly property int unread: root.comms ? root.comms.unread : 0
    readonly property string talkTime: root.comms ? root.comms.talkTime : ""
    property string callPhase: ""
    property var modem: ({ present: false, calls: false, short: "", signal: 0 })
    property bool callHidden: false
    property bool litForCall: false
    property string hudOpens: ""
    // A dark screen: nothing of ours blinks or counts, and phone-apps freezes the app in front as well
    onDarkChanged: {
        Theme.awake = !root.dark && !root.proxBlank;
        if (root.dark) { root.apps(["dark"]); if (root.realOff) offTimer.restart(); return; }
        noter.look();
        offTimer.stop();
        if (root.realOff) { root.sway("output * power on"); onAgain.restart(); }
        root.apps(["light"]);
        root.tellTime();
        wifiProc.running = true;
        batteryProc.running = true;
    }
    onProxBlankChanged: Theme.awake = !root.dark && !root.proxBlank
    // Black is not off: the display goes on being fed. With "screen = off" in battery.conf it is really switched
    // off, once the black picture is on the glass
    property bool realOff: false
    // Said twice: "off" and "on" are two programs, and a quick press must never let "off" arrive last
    Timer { id: onAgain; interval: 600; onTriggered: if (!root.dark) root.sway("output * power on") }
    Timer { id: offTimer; interval: 1500; onTriggered: if (root.dark) root.sway("output * power off") }
    FileView {
        path: "/etc/osmund/mobile/battery.conf"
        printErrors: false
        onLoaded: root.realOff = /^screen *= *off *$/m.test(text())
    }
    readonly property bool dark: root.screenOff && !root.litForCall && !root.litForRing && !root.assistBusy
    readonly property bool callEarpiece: (root.callPhase === "active" || root.callPhase === "dialling") && root.comms !== null && root.comms.audio && root.comms.audio.speaker !== true && root.comms.audio.bluetooth !== true && root.comms.audio.headset !== true
    readonly property bool proxBlank: root.proxNear && root.callEarpiece && !root.dark
    readonly property bool callShown: root.callPhase !== "" && !root.callHidden && !root.dark
    function writeTo(number) { root.panel = "messages"; messagesPanel.open(number); }
    function showPerson(id) { root.panel = "contacts"; contactsPanel.open(id); }
    function addPerson(number) { root.panel = "contacts"; contactsPanel.edit(null, number); }
    // ---- Picked text. A tap on the bar, or on a link in a message, comes here. Calls, texts and alarms are only
    // filled in: the green button, Send and Save stay the person's. A link that isn't plain and safe asks first
    PhoneWords { id: reader; onActed: act => root.wordsAct(act); onSaid: text => root.say(text) }
    function wordsAct(act) {
        if (root.locked) return;
        if (root.assistOpen && !root.assistBusy) root.closeAssist();
        const v = act.value;
        if (act.id === "open") root.follow(act);
        else if (act.id === "page") root.openLink(act.url);
        else if (act.id === "search") root.searchWeb(v);
        else if (act.id === "maps" || act.id === "email") root.openPlace(act.id === "email" ? "mail" : "maps", v);
        else if (act.id === "call") { root.panel = "dialer"; dialerPanel.fill(v); }
        else if (act.id === "text") root.writeTo(v);
        else if (act.id === "contact") root.addPerson(v);
        else if (act.id === "alarm") { root.panel = "clock"; clockPanel.alarmAt(act.hour, act.minute); }
        else if (act.id === "timer") { root.panel = "clock"; clockPanel.timerFor(act.seconds); }
        else if (act.id === "ask") { root.panel = "ai"; aiPanel.about(v); }
    }
    // The host is shown whole, as its end says whose it is
    function follow(act) {
        if (act.warnings.length === 0) { root.openLink(act.url); return; }
        root.sheet = { kind: "link", id: "", url: act.url, title: "Open this link?", note: act.host + (act.real !== act.host && act.host.indexOf(act.real) < 0 ? "\nReally: " + act.real : "") + "\n\n" + act.warnings.join(" "),
            items: [ { id: "keep", name: "Don't open it", icon: "close" }, { id: "follow", name: "Open it anyway", icon: "globe", danger: true } ] };
    }
    // Maps and email are web pages until there are apps for them: this and osmund-text's choices.rs are all there is to replace
    function openPlace(kind, value) {
        reader.ask({ cmd: "page", kind: kind, value: value }, (r, asked) => {
            if (!r.ok) { root.say(r.error); return; }
            if (r.url !== "") { root.openLink(r.url); return; }
            root.sheet = { kind: "place", id: asked.kind, value: asked.value, title: asked.kind === "maps" ? "Which maps should open addresses?" : "Which email do you use?", note: "It is a web page, and gets the address. You can change this in Settings, Maps & Email.",
                items: r.choices.map(c => ({ id: "use-" + c.id, name: c.name, icon: asked.kind === "maps" ? "pin" : "send" })) };
        });
    }
    // Firefox's own choice of search engine. It may be frozen, and then it couldn't answer the one that asks it
    function searchWeb(words) { root.panel = ""; root.apps(["wake", "firefox"]); root.sway("exec firefox --search \"" + words.replace(/["\\$`;\n]/g, " ") + "\""); }
    function openLink(url) { root.panel = ""; root.apps(["wake", "firefox"]); root.sway("exec firefox \"" + url.replace(/["\\$`;]/g, "") + "\""); }

    // A screen that is broken in part: DisplaySafeArea knows the good part, and every window here has its margins.
    // Apps follow the bars: what a bar keeps for itself starts at the edge of the screen, margin and all
    PhoneDamage {
        id: damage
        locked: root.locked || root.dark
        onSaid: words => root.say(words)
        onHome: root.goHome()
        onBack: root.goBack()
    }
    // Where every button has to be reachable, what is broken is kept out, and the page lives in a part without it. Only
    // where the buttons are: a patch above the keyboard is no reason to give up half the screen. Lists scroll and apps
    // can't be helped, so they always have the whole screen. Home's tiles go round a patch (HomeGrid.holes)
    readonly property bool buttonPage: (root.panel === "menu" && menuPanel.getting) || root.panel === "shade" || root.panel === "camera" || root.panel === "dialer" || root.panel === "calculator" || root.panel === "assistant" || (root.panel === "bluetooth" && bluePanel.asking)
    readonly property bool pinOpen: root.locked && lockPanel.pinOpen
    readonly property bool helpOpen: root.locked && lockPanel.helpOpen
    readonly property bool pageTyping: Theme.keysUp > 0
    // [is it up, what must not be in its way, how tall it is from the bottom], the first that is up counts
    readonly property var reaches: [
        [damage.asking, "spot", 0],
        [root.callShown, "spot", root.comms !== null && root.comms.waiting !== null ? 0 : callPage.pad || lockCall.pad ? 690 : 340],
        [root.ringShown, "spot", 480],
        [root.helpOpen, "spot", 0],
        [root.pinOpen, "spot", 720],
        [root.sheet !== null || root.volumeAll, "patch", 0],
        [root.buttonPage, "patch", 0],
        [root.assistOpen, "patch", 0],
        [root.keysShown, "patch", Theme.phoneNavH + keys.implicitHeight],
        [root.pageTyping, "patch", Theme.phoneNavH + 340],
        [root.panel === "" && !root.appInFront && !root.locked && !root.dark, "patch", home.buttonsTall]
    ]
    readonly property var reachNow: root.reaches.find(r => r[0]) || [false, "", 0]
    readonly property string reach: root.reachNow[1]
    readonly property int reachTall: root.reachNow[2]
    onReachTallChanged: DisplaySafeArea.reachTall = root.reachTall
    onReachChanged: DisplaySafeArea.reach = root.reach
    // How far pages start below the status bar, or end above the navigation bar, to be clear of a thin line
    readonly property int pageDrop: Math.max(0, DisplaySafeArea.skipTop - Theme.phoneBarH)
    readonly property int pageLift: Math.max(0, DisplaySafeArea.skipBottom - Theme.phoneNavH)

    // app-env: the compositor may draw with the graphics chip, which apps mustn't inherit
    function sway(cmd) { Quickshell.execDetached(["swaymsg", cmd.indexOf("exec ") === 0 ? "exec /usr/lib/osmund/app-env " + cmd.slice(5) : cmd]); }
    function apps(what) { Quickshell.execDetached(["/usr/lib/osmund/phone-apps"].concat(what)); }
    // ---- The keyboard under apps. It comes when a program asks for typing, and goes when it stops
    property bool keysWanted: false
    property bool keysPutAway: false       // Back was pressed: stay away until a box is tapped again
    property real keysPutAwayAt: 0
    property bool keysCalled: false        // Back was held: for programs that never ask
    property int keysAsked: 0
    property string keysKind: "text"
    property string keysEnter: ""
    property bool keysLines: false
    property bool keysSecret: false
    // A real keyboard is connected: ours stays away, unless Back is held or it was asked to stay
    readonly property bool realKeys: root.blue.keyboard === true && root.blue.set.keys_too !== true
    readonly property bool keysShown: ((root.keysWanted && !root.keysPutAway && !root.realKeys) || root.keysCalled) && root.shownPanel === "" && !root.locked && root.appInFront && root.sheet === null && (!root.assistUsing || root.assistYours)
    onAppInFrontChanged: if (!root.appInFront) root.keysCalled = false
    // Our own pages have the keyboard for their boxes. When the last one closes, apps get it back: the page's keyboard
    // can't be relied on to say so, as it isn't told when the page around it goes
    readonly property bool ownPage: root.shownPanel !== "" || root.assistOpen
    onOwnPageChanged: if (!root.ownPage) typist.send({ op: "away" })
    onKeysShownChanged: if (!root.keysShown && !typist.local) typist.hush()
    // The assistant looks for itself too, but this is sooner
    readonly property bool noVoice: root.callPhase !== "" || root.ringing || typist.talk !== null
    onNoVoiceChanged: if (root.noVoice) helper.hush()
    KeyLink {
        id: typist
        busy: root.locked || root.dark || root.callPhase !== ""
        onHeard: {
            root.keysTerminals = typist.set.terminals || [];
            if (typist.local) return;
            if (typist.on && (!root.keysWanted || typist.asked !== root.keysAsked)) { root.keysPutAway = false; root.keysCalled = false; }
            root.keysAsked = typist.asked;
            // While it leaves it stays what it was
            if (typist.on) { root.keysKind = typist.kind; root.keysEnter = typist.enter; root.keysLines = typist.lines; root.keysSecret = typist.secret; }
            root.keysWanted = typist.on;
        }
    }
    // Any terminal gets a terminal's keys: one we know, one whose desktop file says so (phone-apps looks), or one
    // added by hand in Settings
    readonly property var front: root.openApps.find(a => a.front) || null
    readonly property bool frontClaude: root.front !== null && (root.front.claude === true || root.front.title === "Claude")
    readonly property bool frontTerminal: root.front !== null && (root.frontClaude || root.front.terminal === true || root.keysTerminals.indexOf(root.front.app) >= 0)
    property var keysTerminals: []
    readonly property int keysCover: DisplaySafeArea.bottom + (root.keysShown ? keys.implicitHeight + root.pageLift : 0)
    onKeysCoverChanged: typist.send({ op: "covers", points: root.keysCover })
    // A one-time code from the newest text, for a box that takes numbers. Only in memory, only on an unlocked phone,
    // and gone when it is used, five minutes old, or the box is left
    property string keysCode: ""
    property string keysCodeUsed: ""
    readonly property bool keysTakeCode: root.keysShown && ["number", "pin"].indexOf(root.keysKind) >= 0
    onKeysTakeCodeChanged: root.findCode()
    function findCode() {
        root.keysCode = "";
        codeTimer.stop();
        if (!root.keysTakeCode || root.locked) return;
        link.ask({ cmd: "code", unlocked: !root.locked }, r => {
            if (!r.ok || !r.code || r.code === root.keysCodeUsed || !root.keysTakeCode || root.locked) return;
            root.keysCode = r.code;
            codeTimer.interval = Math.max(1, 300 - r.age_s) * 1000;
            codeTimer.restart();
        });
    }
    Timer { id: codeTimer; onTriggered: root.keysCode = "" }
    function putKeysAway() { root.keysPutAway = true; root.keysCalled = false; root.keysPutAwayAt = Date.now(); }
    // A tap in the app, told by osmund-mobile-keys. The program knows whether it was in its box: it would have stopped
    // asking otherwise. The tap on Back itself comes this way too, and doesn't count
    function tapped() { if (root.keysPutAway && Date.now() - root.keysPutAwayAt > 350) tapTimer.restart(); typist.send({ op: "moved" }); }
    // The moment is for a tap outside the box, which ends the typing
    Timer { id: tapTimer; interval: 180; onTriggered: if (root.keysWanted) root.keysPutAway = false }
    // The bars lie over the wallpaper on home and take the page's colour everywhere else
    readonly property color barColor: root.shownPanel === "" ? (root.appInFront ? Theme.c.bg : "transparent")
        : (Theme.phoneIos && ["menu", "apps", "recents", "shade"].indexOf(root.panel) >= 0) || (Theme.phoneAndroid && root.panel === "recents") ? Theme.phoneVeil : Theme.c.bg
    // Sideways along the gesture bar: the app before this one
    function otherApp(step) {
        const list = root.openApps, at = list.findIndex(a => a.front), next = list[at < 0 ? 0 : (at + step + list.length) % list.length];
        if (next && !next.front) { root.panel = ""; root.apps(["show", String(next.id)]); }
    }
    // The iOS style: notifications from the left and the middle, switches from the right. Elsewhere they share a page,
    // and where that is too low the one with news comes first
    function openShade(left) { shadePanel.face = (Theme.phoneIos ? left : noter.many > 0) ? "notes" : "switches"; root.panel = "shade"; }
    function goHome() { home.cancel(); if (root.assistOpen && !root.assistBusy) root.closeAssist(); panel = ""; root.sheet = null; root.apps(["home"]); }
    // Back undoes one thing at a time, the way Android does
    function goBack() {
        if (root.questionShown) { questionPage.goBack(); return; }
        if (root.sheet) { root.sheet = null; return; }
        if (root.sheetShown) { if (!assistantSheet.goBack()) root.closeAssist(); return; }
        if (root.panel === "apps" && appsPanel.goBack()) return;
        if (root.panel === "menu" && menuPanel.goBack()) return;
        if (root.panel === "settings" && settingsPanel.page !== "root") settingsPanel.goBack();
        else if (root.panel === "dialer" && dialerPanel.goBack()) return;
        else if (root.panel === "messages" && messagesPanel.goBack()) return;
        else if (root.panel === "contacts" && contactsPanel.goBack()) return;
        else if (root.panel === "clock" && clockPanel.goBack()) return;
        else if (root.panel === "files" && filesPanel.goBack()) return;
        else if (root.everydayShown && everyday.item && everyday.item.goBack()) return;
        else if (root.panel === "assistant" && assistantPage.goBack()) return;
        else if (root.panel === "install" && installPanel.goBack()) return;
        else if (root.panel === "appsettings") { if (!appsSettings.goBack()) root.panel = ""; }
        else if (root.panel === "starting") { android.stopOpening(); root.panel = ""; }
        else if (root.panel === "bluetooth") { if (!bluePanel.goBack()) root.panel = root.blueFromSettings ? "settings" : ""; }
        else if (root.shownPanel === "ai" && aiPanel.goBack()) return;
        else if (root.shownPanel !== "") root.panel = "";
        else if (root.keysShown) root.putKeysAway();
        else if (!root.appInFront && home.cancel()) return;
        else root.apps(["back"]);
    }

    // A version that waits for a yes is said once, when somebody is there to hear it
    property var updateThere: null
    property real updateSaid: 0
    FileView {
        path: "/run/osmund/updates.json"
        watchChanges: true
        printErrors: false
        onFileChanged: reload()
        onLoaded: { try { const u = JSON.parse(text()); root.updateThere = u.waiting && !u.waiting.file && u.how !== "off" ? u.waiting : null; settingsPanel.updateWaits = u.waiting ? u.waiting.name : ""; } catch (e) {} }
    }
    Timer {
        interval: 4000
        running: root.updateThere !== null && root.updateThere.number !== root.updateSaid && !root.locked && root.panel === ""
        onTriggered: { root.updateSaid = root.updateThere.number; root.say("OSmund " + root.updateThere.name + " is there. See Settings, Updates"); root.hudOpens = "settings"; }
    }
    // Is it time for a backup? The program knows, and mostly says no
    Process { id: backupRound; command: [Quickshell.env("OSMUND_BACKUP_HELPER") || "/usr/lib/osmund/backup", "round"] }
    Timer { interval: 1800000; running: true; repeat: true; onTriggered: backupRound.running = true }

    // Files sent to this phone from the owner's other devices land in Downloads
    Process {
        id: inbox
        running: true
        command: [Quickshell.env("OSMUND_INBOX_HELPER") || "/usr/lib/osmund/inbox"]
        stdout: SplitParser {
            onRead: line => {
                const n = parseInt(line);
                if (!(n > 0)) return;
                if (noter.loaded) { noter.add("files", n); return; }
                root.say(n === 1 ? "A file has arrived in Downloads" : n + " files have arrived in Downloads");
                root.hudOpens = "files";
            }
        }
        onExited: (code, status) => inboxAgain.restart()
    }
    Timer { id: inboxAgain; interval: 60000; onTriggered: inbox.running = true }

    // The switcher opens once the app on screen has been pictured, or it would picture itself
    Process {
        id: pictureProc
        command: ["/usr/lib/osmund/phone-apps", "picture"]
        onExited: (code, status) => root.panel = "recents"
    }

    // Apps that are open, kept by phone-apps
    property var openApps: []
    readonly property bool appInFront: root.openApps.some(a => a.front)
    FileView {
        path: Quickshell.env("XDG_RUNTIME_DIR") + "/apps.json"
        watchChanges: true
        printErrors: false
        onFileChanged: reload()
        onLoaded: { try { root.openApps = JSON.parse(text()).apps; } catch (e) {} }
    }
    // One that is already open comes back as it was left
    function openOne(app, command) {
        const had = root.openApps.find(a => (a.title === "Claude" ? "claude-code" : String(a.app).toLowerCase()) === app);
        if (had) root.apps(["show", String(had.id)]);
        else root.sway("exec " + command);
    }
    // A project on another computer, in a terminal. The session lives there, and is found again after a break
    function openProject(computer, project) {
        const plain = /^[A-Za-z0-9_][A-Za-z0-9._-]{0,99}$/;
        if (!plain.test(computer) || !plain.test(project)) return;
        root.panel = "";
        root.sway("exec foot -c /etc/osmund/mobile/foot.ini -T " + project + " /usr/local/bin/osmund-headless dev join " + computer + " " + project);
    }
    function openApp(id) {
        if (id === "install") root.install(root.apkPath);
        else if (id === "appsettings") { appsSettings.pkg = ""; panel = id; }
        else if (id === "terminal") { panel = ""; root.openOne("foot", "foot -c /etc/osmund/mobile/foot.ini"); }
        else if (id === "files") { panel = ""; root.openOne("flea-gui", "/usr/lib/osmund/phone-files"); }
        else panel = id;
    }

    // The side buttons: osmund-mobile-keys says what was pressed
    FileView {
        path: "/run/osmund/buttons.json"
        watchChanges: true
        printErrors: false
        onFileChanged: reload()
        onLoaded: {
            try {
                const b = JSON.parse(text());
                const first = root.buttonSeq < 0;
                if (b.seq === root.buttonSeq) return;
                root.buttonSeq = b.seq;
                if (b.screen_off) root.locked = true;
                root.screenOff = b.screen_off === true;
                root.proxNear = b.prox_near === true;
                if (first) return;
                // The power button while it rings: quiet. After that it darkens the screen as always
                if (b.event === "power") {
                    helper.hush();
                    if (link.phase === "incoming") link.silence(); else { root.litForCall = false; if (root.ringing) bells.hush(); }
                }
                root.hudOpens = "";
                if (b.event === "volume") {
                    if (b.name === "ringing") return;
                    if (b.speaker && b.name) sounds.pressed(b.name, b.volume);
                    else { root.hudLevel = -1; root.hudText = "No sound device"; hudTimer.restart(); }
                } else if (b.event === "tap") {
                    // A tap in the app, with a text box still in use: the keyboard comes back. The moment is
                    // for a tap outside the box, which ends the typing
                    root.tapped();
                } else if (b.event === "answer") {
                    damage.button(b.name);
                } else if (b.event === "action") {
                    root.buttonAction(b.name);
                } else if (b.event === "screenshot") {
                    root.hudLevel = -1;
                    root.hudText = b.ok ? "Screenshot saved in Pictures" : "Screenshot failed";
                    hudTimer.restart();
                }
            } catch (e) {}
        }
    }
    Timer { id: hudTimer; interval: 3000; onTriggered: root.hudText = "" }
    function tellTime() { root.timeText = Qt.formatTime(new Date(), "HH:mm"); }
    Timer { id: beat; interval: 1000; running: !root.dark; repeat: true; onTriggered: { root.tellTime(); beat.interval = Theme.untilMinute(); } }
    Timer { interval: 15000; running: !root.dark; repeat: true; onTriggered: { wifiProc.running = true; batteryProc.running = true; } }
    // What people call each kind of network
    readonly property string radioName: {
        const t = root.modem.short;
        return /NR|5G/.test(t) ? "5G" : /LTE/.test(t) ? "4G" : /UMTS|HSPA|HSDPA|HSUPA/.test(t) ? "3G" : /GSM|EDGE|GPRS/.test(t) ? "2G" : "";
    }
    property int battery: -1
    property int batterySaid: 0
    property int batteryWords: 0       // the charge that was said
    property bool charging: false
    Process {
        id: batteryProc
        running: true
        command: ["sh", "-c", "for b in /sys/class/power_supply/*; do [ \"$(cat $b/type)\" = Battery ] && cat $b/capacity $b/status && break; done"]
        stdout: StdioCollector { id: batteryOut }
        onExited: (code, status) => {
            const w = batteryOut.text.trim().split("\n"), n = parseInt(w[0]);
            root.battery = isNaN(n) ? -1 : n;
            root.charging = w[1] === "Charging" || w[1] === "Full";
            // Said once at each step down, and again after it has charged
            const step = root.battery < 0 || root.charging ? 0 : root.battery <= 3 ? 3 : root.battery <= 5 ? 2 : root.battery <= 15 ? 1 : 0;
            const warning = step === 3 ? "The phone turns itself off soon" : "Plug it in";
            noter.own("battery", step > 0 ? [{ tag: "low", stamp: String(step), title: "Battery " + (step === root.batterySaid && root.batteryWords ? root.batteryWords : root.battery) + "%", body: warning, count: 1, urgency: step > 1 ? 2 : 1, at: 0 }] : []);
            if (step !== root.batterySaid) root.batteryWords = root.battery;
            if (step > root.batterySaid && !noter.loaded) root.say(step === 3 ? "Battery " + root.battery + "%. The phone turns itself off soon" : "Battery " + root.battery + "%. Plug it in");
            root.batterySaid = step;
        }
    }
    Process {
        id: wifiProc
        running: true
        command: ["/usr/lib/osmund/mobile-wifi", "status"]
        stdout: StdioCollector { id: wifiOut }
        onExited: (code, status) => {
            try {
                const j = JSON.parse(wifiOut.text);
                root.wifiText = j.connected && j.network ? j.network.ssid : "Offline";
            } catch (e) { root.wifiText = "Offline"; }
        }
    }

    // Home, behind everything
    PanelWindow {
        anchors { top: true; bottom: true; left: true; right: true }
        margins { top: DisplaySafeArea.top; bottom: DisplaySafeArea.bottom; left: DisplaySafeArea.left; right: DisplaySafeArea.right }
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.namespace: "osmund-phone-home"
        WlrLayershell.layer: WlrLayer.Background
        color: Theme.c.bg
        PhoneHome {
            id: home
            anchors.fill: parent
            // Its tiles go round a line, so home doesn't start below one. Only the search box can't: a line there lifts it
            barH: Theme.phoneBarH
            navH: Theme.phoneNavH + (DisplaySafeArea.line && DisplaySafeArea.lineEnd > DisplaySafeArea.partH - Theme.phoneNavH - (Theme.phoneIos ? 170 : 90) ? root.pageLift : 0)
            onSearch: root.openMenu(true)
            onTalk: root.assistOpen = true
            awake: !root.screenOff && !root.locked && !root.appInFront && root.panel === ""
            Accessible.ignored: root.appInFront
            onAllApps: root.panel = "apps"
            onMenuRequested: id => root.appMenu(id)
            onUninstallRequested: (id, name) => root.askApps("can-remove", { id: id, title: name })
            badges: Object.assign({}, root.noteDots, { dialer: root.missed, messages: root.unread, clock: root.missedAlarms, ai: root.aiWaiting ? 1 : 0 }, root.androidBadges)
            onAppAsked: (id, what) => { if (root.everydayApps.indexOf(id) >= 0) { root.openEveryday(id, what); return; } root.openApp(id); if (id === "ai" && what === "new") aiPanel.start(""); }
            onOpenApp: id => { if (id === "assistant") root.assistOpen = true; else root.openApp(id); }
            onAppLaunched: (id, command) => { if (id.indexOf("android.") === 0) { root.openAndroid(home.appNamed(id)); return; } root.panel = ""; if (command !== "") root.openOne(id, command); }
        }
    }

    // Status bar: time left, network, Wi-Fi and battery right of the camera hole. Pulling down opens quick settings.
    PanelWindow {
        anchors { top: true; left: true; right: true }
        margins { top: DisplaySafeArea.top; left: DisplaySafeArea.left; right: DisplaySafeArea.right }
        implicitHeight: 44
        exclusiveZone: 44
        WlrLayershell.namespace: "osmund-phone-bar"
        WlrLayershell.layer: WlrLayer.Top
        color: root.barColor
        Text {
            x: Theme.phoneIos ? 44 : 20
            anchors.verticalCenter: parent.verticalCenter
            text: root.timeText
            color: Theme.c.fg
            font.family: Theme.font
            font.pixelSize: Theme.phoneAndroid ? Theme.text : 17
            font.weight: Theme.phoneAndroid ? Font.Medium : Font.DemiBold
        }
        // Something waits in the list, or nothing may disturb
        Glyph { visible: (root.noteMany > 0 || root.noteQuiet) && !(root.callHidden && root.callPhase !== ""); x: (Theme.phoneIos ? 44 : 20) + 56; anchors.verticalCenter: parent.verticalCenter; name: root.noteQuiet ? "mute-bell" : "bell"; size: 17; ink: Theme.c.fg }
        Row {
            anchors.right: parent.right
            anchors.rightMargin: Theme.phoneIos ? 34 : 20
            anchors.verticalCenter: parent.verticalCenter
            spacing: Theme.space2
            Text {
                visible: root.modem.calls && root.radioName !== ""
                anchors.verticalCenter: parent.verticalCenter
                text: root.radioName
                color: Theme.c.fg
                font.family: Theme.font
                font.pixelSize: Theme.textSm
                font.weight: Font.DemiBold
            }
            // Four bars: how well the phone hears the network
            Row {
                visible: root.modem.present
                anchors.verticalCenter: parent.verticalCenter
                height: 14
                spacing: 2
                Repeater {
                    model: 4
                    delegate: Item {
                        required property int index
                        readonly property bool on: root.modem.calls && root.modem.signal > index * 20 + 5
                        width: 4
                        height: 14
                        Rectangle { anchors.bottom: parent.bottom; width: 4; height: 5 + index * 3; radius: 1; color: parent.on ? Theme.c.fg : Theme.alpha(Theme.c.muted, 0.4) }
                    }
                }
            }
            Glyph { visible: root.wifiText !== "Offline"; anchors.verticalCenter: parent.verticalCenter; name: "wifi"; size: 18; ink: Theme.c.fg }
            // iOS and Android draw the battery, with what is left written in it
            Item {
                visible: root.battery >= 0 && !Theme.phoneOsmund
                anchors.verticalCenter: parent.verticalCenter
                width: 34
                height: 17
                Rectangle { width: 31; height: 17; radius: 5; color: Theme.alpha(Theme.c.fg, 0.4) }
                Item { width: Math.max(5, Math.round(31 * root.battery / 100)); height: 17; clip: true; Rectangle { width: 31; height: 17; radius: 5; color: root.charging ? Theme.c.green : root.battery <= 15 ? Theme.c.red : Theme.c.fg } }
                Rectangle { x: 32; y: 5; width: 2; height: 7; radius: 1; color: Theme.alpha(Theme.c.fg, 0.4) }
                Text { width: 31; height: 17; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter; text: root.battery; color: root.charging || root.battery <= 15 ? "black" : Theme.c.bg; font.family: Theme.font; font.pixelSize: Theme.textXs; font.weight: Font.Bold }
            }
            Text {
                visible: root.battery >= 0 && Theme.phoneOsmund
                anchors.verticalCenter: parent.verticalCenter
                text: root.battery + "%" + (root.charging ? " +" : "")
                color: root.battery <= 15 && !root.charging ? Theme.redText : Theme.c.fg
                font.family: Theme.font
                font.pixelSize: Theme.textSm
                font.weight: Font.DemiBold
            }
        }
        // The way back to a call that was hidden
        Rectangle {
            visible: root.callHidden && root.callPhase !== ""
            x: 76
            anchors.verticalCenter: parent.verticalCenter
            width: 112
            height: 30
            radius: 15
            color: Theme.c.green
            Text { anchors.centerIn: parent; text: "Call " + root.talkTime; color: Theme.onColor(Theme.c.green); font.family: Theme.font; font.pixelSize: Theme.textMd; font.weight: Font.DemiBold }
        }
        MouseArea {
            objectName: "status-bar"
            anchors.fill: parent
            property real from: 0
            onPressed: m => { from = m.y; }
            property bool pulled: false
            onReleased: m => { pulled = m.y - from > 20; if (pulled) root.openShade(m.x < width * 0.6); }
            onClicked: m => { if (pulled) return; if (root.callHidden && root.callPhase !== "" && m.x > 64 && m.x < 200) link.hidden = false; else if (root.panel === "shade") root.panel = ""; else root.openShade(m.x < width * 0.6); }
        }
    }

    // Navigation, as on Android: back, home, open apps
    PanelWindow {
        anchors { bottom: true; left: true; right: true }
        margins { bottom: DisplaySafeArea.bottom; left: DisplaySafeArea.left; right: DisplaySafeArea.right }
        implicitHeight: Theme.phoneNavH
        exclusiveZone: Theme.phoneNavH + (root.keysShown ? keys.implicitHeight + root.pageLift : 0)
        WlrLayershell.namespace: "osmund-phone-nav"
        WlrLayershell.layer: WlrLayer.Top
        color: root.barColor
        PhoneGestureBar {
            visible: Theme.phoneGestures
            anchors.fill: parent
            onHome: root.goHome()
            onSwitcher: { if (root.panel === "recents") root.panel = ""; else pictureProc.running = true; }
            onOther: step => root.otherApp(step)
        }
        Row {
            visible: !Theme.phoneGestures
            anchors.fill: parent
            Repeater {
                model: [ { id: "back", name: "Back" }, { id: "home", name: "Home" }, { id: "apps", name: "Open apps" } ]
                delegate: Item {
                    id: nav
                    required property var modelData
                    objectName: "nav-" + modelData.id
                    Accessible.role: Accessible.Button
                    Accessible.name: modelData.name
                    width: Math.floor(parent.width / 3)
                    height: 52
                    Rectangle { anchors.centerIn: parent; width: 88; height: 44; radius: 22; color: navMa.pressed ? Theme.alpha(Theme.c.fg, 0.14) : "transparent" }
                    Glyph { anchors.centerIn: parent; name: "nav" + nav.modelData.id; size: 26; ink: Theme.c.fg }
                    Timer { id: navHold; interval: 500; onTriggered: { nav.wasHeld = true; if (root.shownPanel === "" && root.appInFront) { root.keysPutAway = false; root.keysCalled = true; } } }
                    property bool wasHeld: false
                    MouseArea {
                        id: navMa
                        anchors.fill: parent
                        onPressed: { nav.wasHeld = false; if (nav.modelData.id === "back") navHold.restart(); }
                        onReleased: navHold.stop()
                        onClicked: {
                            if (nav.wasHeld) return;
                            if (nav.modelData.id === "home") root.goHome();
                            else if (nav.modelData.id === "back") root.goBack();
                            else if (root.panel === "recents") root.panel = "";
                            else pictureProc.running = true;
                        }
                    }
                }
            }
        }
    }

    // The keyboard, over the navigation bar. The app gets its new size once; only the keys slide
    PanelWindow {
        id: keysWin
        property real up: root.keysShown ? 1 : 0
        Behavior on up { NumberAnimation { duration: Theme.normal; easing.type: Theme.easing } }
        visible: root.keysShown || keysWin.up > 0
        anchors { bottom: true; left: true; right: true }
        implicitHeight: keys.implicitHeight
        // The navigation bar keeps its room from the apps
        exclusionMode: ExclusionMode.Ignore
        margins { bottom: DisplaySafeArea.bottom + Theme.phoneNavH + root.pageLift; left: DisplaySafeArea.left; right: DisplaySafeArea.right }
        WlrLayershell.namespace: "osmund-phone-keys"
        WlrLayershell.layer: WlrLayer.Top
        WlrLayershell.keyboardFocus: WlrKeyboardFocus.None
        color: "transparent"
        TouchKeyboard {
            id: keys
            apps: true
            width: parent.width
            y: Math.round((1 - keysWin.up) * height)
            kind: root.keysKind
            enter: root.keysEnter
            lines: root.keysLines
            secret: root.keysSecret && root.keysWanted
            terminal: root.frontTerminal
            claude: root.frontClaude
            code: root.keysCode
            onCodeUsed: { root.keysCodeUsed = root.keysCode; root.keysCode = ""; }
            onSettingsRequested: { root.panel = "settings"; settingsPanel.page = "keyboard"; }
        }
    }

    // Gestures: in from the side is Back, as on Android and iOS. Only while there is something to go back from.
    Variants {
        model: ["left", "right"]
        PanelWindow {
            required property string modelData
            visible: Theme.phoneGestures && !root.locked && !root.dark && (!root.assistUsing || root.assistYours) && (root.shownPanel !== "" || root.appInFront) && (modelData === "left" || !Theme.phoneIos)
            anchors { top: true; bottom: true; left: modelData === "left"; right: modelData === "right" }
            margins { top: DisplaySafeArea.top + Theme.phoneBarH; bottom: DisplaySafeArea.bottom + Theme.phoneNavH; left: DisplaySafeArea.left; right: DisplaySafeArea.right }
            implicitWidth: 14
            exclusionMode: ExclusionMode.Ignore
            WlrLayershell.namespace: "osmund-phone-edge"
            WlrLayershell.layer: WlrLayer.Overlay
            color: "transparent"
            MouseArea {
                objectName: "edge-" + parent.modelData
                Accessible.role: Accessible.Button
                Accessible.name: "Back"
                Accessible.onPressAction: root.goBack()
                anchors.fill: parent
                property real fromX: 0
                property real fromY: 0
                onPressed: m => { fromX = m.x; fromY = m.y; }
                onReleased: m => { const far = Math.abs(m.x - fromX); if (far > 48 && far > Math.abs(m.y - fromY)) root.goBack(); }
            }
        }
    }

    // Flush deferred panel actions on the next tick so freshly loaded Loader items have finished property initialisation.
    Timer {
        id: panelReady
        interval: 1
        onTriggered: {
            menuPanel._applyPending(menuPanel.item);
            settingsPanel._applyPending(settingsPanel.item);
            dialerPanel._applyPending(dialerPanel.item);
            messagesPanel._applyPending(messagesPanel.item);
            contactsPanel._applyPending(contactsPanel.item);
            clockPanel._applyPending(clockPanel.item);
            filesPanel._applyPending(filesPanel.item);
            installPanel._applyPending(installPanel.item);
            appsSettings._applyPending(appsSettings.item);
            aiPanel._applyPending(aiPanel.item);
            assistantSheet._applyPending(assistantSheet.item);
        }
    }

    // Static settings row index so PhoneMenu search finds every Settings page without loading PhoneSettings at startup.
    readonly property var settingsRows: [
        { id: "wifi", icon: "wifi", title: "Wi-Fi & Hotspot", sub: root.wifiText === "Offline" ? "Not connected" : root.wifiText },
        { id: "bluetooth", icon: "bluetooth", title: "Bluetooth", sub: root.blueLine },
        { id: "display", icon: "sun", title: "Display & Style", sub: (Theme.phoneIos ? "iOS" : Theme.phoneAndroid ? "Android" : "OSmund") + " · " + (Theme.dark ? "Dark" : "Light") },
        { id: "sounds", icon: "sound", title: "Sounds", sub: root.volumeSilent ? "Silent, except alarms" : "Ringer, media, call and alarm volume" },
        { id: "notifications", icon: "bell", title: "Notifications", sub: root.noteQuiet ? "Do not disturb is on" : "Lock screen, quiet hours, and each app" },
        { id: "battery", icon: "battery", title: "Battery", sub: "What used it, and what may go on out of sight" },
        { id: "keyboard", icon: "keyboard", title: "Keyboard", sub: "Height, numbers, suggestions and layout" },
        { id: "buttons", icon: "power", title: "Buttons", sub: "What holding and double presses do" },
        { id: "assistant", icon: "mic", title: "Assistant", sub: "Voice, AI, and what leaves the phone" },
        { id: "links", icon: "pin", title: "Maps & Email", sub: "Where addresses and email open" },
        { id: "apps", icon: "apps", title: "Apps", sub: "Storage, permissions and uninstalling" },
        { id: "updates", icon: "download", title: "Updates", sub: settingsPanel.updateWaits !== "" ? "Version " + settingsPanel.updateWaits + " is there" : "What's new, and when it is installed" },
        { id: "backup", icon: "drive", title: "Backup", sub: "Copies of your own things, and putting them back" },
        { id: "privacy", icon: "shield", title: "Privacy & Security", sub: "Fingerprint · Randomised MAC · CE+ v3.3.1" },
        { id: "developer", icon: "terminal", title: "Developer Options", sub: "USB & Wireless Debugging · Sideload" },
        { id: "about", icon: "info", title: "About This Phone", sub: "OSmund Mobile 26.04 LTS" }
    ]

    // Panels: over the apps, between the bars, so Home always works.
    // Heavy panels load on demand via Loader and release their QML subtrees when closed; PhoneShade stays eager for instant pull-down.
    PanelWindow {
        // Out of the way while a thread of the AI app reads or touches what is behind it
        visible: root.shownPanel !== "" && !root.locked
        anchors { top: true; bottom: true; left: true; right: true }
        margins { top: DisplaySafeArea.top + Theme.phoneBarH + (root.panel === "shade" ? 0 : root.pageDrop); bottom: DisplaySafeArea.bottom + Theme.phoneNavH + root.pageLift; left: DisplaySafeArea.left; right: DisplaySafeArea.right }
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.namespace: "osmund-phone-panel"
        WlrLayershell.layer: WlrLayer.Top
        color: Theme.c.bg

        Loader {
            id: appsPanel
            anchors.fill: parent
            anchors.bottomMargin: 0
            visible: root.panel === "apps"
            active: root.panel === "apps"
            function goBack() { return item ? item.goBack() : false; }
            sourceComponent: Component {
                PhoneApps {
                    home: home
                    onCloseRequested: root.panel = ""
                    onSearchRequested: root.openMenu(true)
                    onMenuRequested: root.openMenu(false)
                }
            }
        }
        Loader {
            id: menuPanel
            anchors.fill: parent
            anchors.bottomMargin: 0
            visible: root.panel === "menu"
            active: root.panel === "menu" || (root.setupNext !== null && !root.locked)
            readonly property bool getting: item ? item.getting : false
            readonly property var at: item ? item.at : "root"
            readonly property var entries: item ? item.entries : []
            readonly property var rows: item ? item.rows : []
            readonly property var stack: item ? item.stack : []
            readonly property bool typing: item ? item.typing : false
            readonly property string typed: item ? item.typed : ""
            property var _pendingShow: null
            property string _pendingGo: ""
            property string _pendingSearch: ""
            property string _pendingSection: ""
            function show(typing) { if (item) item.show(typing); else _pendingShow = (typing === true); }
            function go(where) { if (item) item.go(where); else _pendingGo = where; }
            function search(words) { if (item) item.search(words); else _pendingSearch = words; }
            function section(id) { if (item) item.section(id); else _pendingSection = id; }
            function open(row) { if (item) item.open(row); }
            function goBack() { return item ? item.goBack() : false; }
            function _applyPending(it) {
                if (!it) return;
                if (_pendingShow !== null) { const t = _pendingShow; _pendingShow = null; it.show(t); }
                if (_pendingGo !== "") { const w = _pendingGo; _pendingGo = ""; it.go(w); }
                if (_pendingSearch !== "") { const w = _pendingSearch; _pendingSearch = ""; it.search(w); }
                if (_pendingSection !== "") { const s = _pendingSection; _pendingSection = ""; it.section(s); }
            }
            onLoaded: panelReady.restart()
            sourceComponent: Component {
                PhoneMenu {
                    id: menuItem
                    home: home
                    comms: root.comms
                    settings: settingsPanel.rows
                    getter: root.getter
                    has: root.menuHas
                    onActed: act => root.menuAct(act)
                    onSettingRequested: id => { root.panel = "settings"; settingsPanel.openRow(id); }
                    onPersonRequested: id => root.showPerson(id)
                    onFileRequested: (path, folder) => { root.panel = ""; const dir = (folder || path || "").replace(/["\\$`;\n]/g, ""); root.sway(dir ? "exec /usr/lib/osmund/phone-files \"" + dir + "\"" : "exec /usr/lib/osmund/phone-files"); }
                    onSearchRequested: words => root.searchWeb(words)
                    onAskRequested: words => { root.panel = ""; root.assistOpen = true; assistantSheet.about = words; }
                    onSaid: words => root.say(words)
                    onCloseRequested: root.panel = ""
                }
            }
        }
        Loader {
            anchors.fill: parent
            anchors.bottomMargin: 0
            visible: root.panel === "recents"
            active: root.panel === "recents"
            sourceComponent: Component {
                PhoneRecents {
                    apps: root.openApps
                    called: id => { const a = home.appNamed(String(id)); return a ? a.name : ""; }
                    onShow: id => { root.panel = ""; root.apps(["show", String(id)]); }
                    onClose: id => root.apps(["close", String(id)])
                }
            }
        }
        // Anywhere outside the pull-down puts it away: a tap, or a swipe up
        MouseArea {
            objectName: "shade-outside"
            visible: root.panel === "shade"
            anchors.fill: parent
            onReleased: root.panel = ""
        }
        PhoneShade {
            id: shadePanel
            visible: root.panel === "shade"
            notes: root.notes
            // While the assistant reads the screen, what strangers wrote is not on it
            Accessible.ignored: root.assistBusy
            onNoteOpened: n => root.noteOpen(n, "default")
            onNotePressed: (n, action) => root.noteOpen(n, action)
            onNoteSettings: { root.panel = "settings"; settingsPanel.page = "notifications"; }
            x: Theme.phoneOsmund ? 12 : 0
            y: Theme.phoneOsmund ? Math.max(6, root.pageDrop + 8) : 0
            width: parent.width - 2 * x
            fullHeight: parent.height
            online: root.wifiText !== "Offline"
            network: root.wifiText === "Offline" ? "" : root.wifiText
            // Only what does something here. Bluetooth, sound and battery have no driver yet.
            only: ["network", "bluetooth", "sun", "torch", "half", "look", "settings", DisplaySafeArea.low ? "notifications" : "quiet", "lock", "priv-cam", "priv-mic", "priv-loc"]
            onPanelRequested: name => {
                // Wi-Fi lives in Settings
                root.blueFromSettings = false;
                root.openApp(["dialer", "messages", "camera", "about", "bluetooth"].indexOf(name) >= 0 ? name : "settings");
            }
            bt: root.blue
            onBluetoothRequested: on => bluez.power(on)
            onLockRequested: root.locked = true
            // With nothing marked it opens the page. Only the side buttons take half the screen then: who presses them can't see
            onHalfRequested: if (DisplaySafeArea.marked) damage.flip(); else { root.panel = ""; damage.start(); }
            onCloseRequested: root.panel = ""
        }
        Loader {
            id: settingsPanel
            anchors.fill: parent
            anchors.margins: 8
            anchors.bottomMargin: 8
            visible: root.panel === "settings"
            active: root.panel === "settings"
            property string page: "root"
            property string updateWaits: ""
            readonly property var rows: item ? item.rows : root.settingsRows
            property string _pendingPage: ""
            property string _pendingRow: ""
            property bool _pendingWifi: false
            onPageChanged: {
                if (item) { if (item.page !== page) item.page = page; }
                else if (page !== "root") _pendingPage = page;
            }
            onUpdateWaitsChanged: if (item && item.updateWaits !== updateWaits) item.updateWaits = updateWaits
            function openRow(id) { if (item) { item.openRow(id); page = item.page; } else _pendingRow = id; }
            function goBack() { return item ? item.goBack() : false; }
            function refreshWifi() { if (item) item.refreshWifi(); else _pendingWifi = true; }
            function scanNetworks(force) { if (item) item.scanNetworks(force); else _pendingWifi = true; }
            function _applyPending(it) {
                if (!it) return;
                if (updateWaits !== "") it.updateWaits = updateWaits;
                if (_pendingRow !== "") { const r = _pendingRow; _pendingRow = ""; _pendingPage = ""; it.openRow(r); page = it.page; }
                else if (_pendingPage !== "") { const p = _pendingPage; _pendingPage = ""; it.page = p; page = it.page; }
                if (_pendingWifi) { _pendingWifi = false; it.refreshWifi(); it.scanNetworks(true); }
            }
            onLoaded: panelReady.restart()
            onActiveChanged: if (!active) { page = "root"; _pendingPage = ""; _pendingRow = ""; _pendingWifi = false; }
            sourceComponent: Component {
                PhoneSettings {
                    id: settingsItem
                    openApps: root.openApps
                    notes: root.notes
                    bluetoothSub: root.blueLine
                    onPageChanged: if (settingsPanel.item === settingsItem && !panelReady.running) settingsPanel.page = settingsItem.page
                    onCloseRequested: root.panel = ""
                    onOpenAboutRequested: root.panel = "about"
                    onOpenAssistantRequested: root.panel = "assistant"
                    onOpenBluetoothRequested: { root.blueFromSettings = root.panel === "settings"; root.panel = "bluetooth"; }
                    onDamageRequested: { root.panel = ""; damage.start(); }
                    onOpenAppsRequested: { root.panel = "appsettings"; appsSettings.pkg = ""; }
                }
            }
        }
        Loader {
            id: dialerPanel
            anchors.fill: parent
            anchors.bottomMargin: 0
            visible: root.panel === "dialer"
            active: root.panel === "dialer"
            property string _pendingFill: ""
            function fill(v) { if (item) item.fill(v); else _pendingFill = v; }
            function goBack() { return item ? item.goBack() : false; }
            function _applyPending(it) { if (it && _pendingFill !== "") { const v = _pendingFill; _pendingFill = ""; it.fill(v); } }
            onLoaded: panelReady.restart()
            onActiveChanged: if (!active) _pendingFill = ""
            sourceComponent: Component {
                PhoneDialer {
                    id: dialerItem
                    comms: root.comms
                    onContactRequested: id => root.showPerson(id)
                    onNewContactRequested: number => root.addPerson(number)
                    onMessageRequested: number => root.writeTo(number)
                }
            }
        }
        Loader {
            id: messagesPanel
            anchors.fill: parent
            anchors.bottomMargin: 0
            visible: root.panel === "messages"
            active: root.panel === "messages"
            property var _pendingOpen: null
            property var _pendingStart: null
            function open(number) { if (item) item.open(number); else _pendingOpen = number; }
            function startWith(words) { if (item) item.startWith(words); else _pendingStart = words; }
            function goBack() { return item ? item.goBack() : false; }
            function _applyPending(it) {
                if (!it) return;
                if (_pendingOpen !== null) { const n = _pendingOpen; _pendingOpen = null; it.open(n); }
                if (_pendingStart !== null) { const w = _pendingStart; _pendingStart = null; it.startWith(w); }
            }
            onLoaded: panelReady.restart()
            onActiveChanged: if (!active) { _pendingOpen = null; _pendingStart = null; }
            sourceComponent: Component {
                PhoneMessages {
                    id: messagesItem
                    comms: root.comms
                    onContactRequested: id => root.showPerson(id)
                    onNewContactRequested: number => root.addPerson(number)
                }
            }
        }
        Loader {
            id: contactsPanel
            anchors.fill: parent
            anchors.bottomMargin: 0
            visible: root.panel === "contacts"
            active: root.panel === "contacts"
            property var _pendingOpen: null
            property var _pendingEdit: null
            function open(id) { if (item) item.open(id); else _pendingOpen = id; }
            function edit(person, number) { if (item) item.edit(person, number); else _pendingEdit = { person: person, number: number }; }
            function goBack() { return item ? item.goBack() : false; }
            function _applyPending(it) {
                if (!it) return;
                if (_pendingOpen !== null) { const i = _pendingOpen; _pendingOpen = null; it.open(i); }
                if (_pendingEdit !== null) { const e = _pendingEdit; _pendingEdit = null; it.edit(e.person, e.number); }
            }
            onLoaded: panelReady.restart()
            onActiveChanged: if (!active) { _pendingOpen = null; _pendingEdit = null; }
            sourceComponent: Component {
                PhoneContacts {
                    id: contactsItem
                    comms: root.comms
                    onMessageRequested: number => root.writeTo(number)
                }
            }
        }
        Loader {
            id: clockPanel
            anchors.fill: parent
            anchors.bottomMargin: 0
            visible: root.panel === "clock"
            active: root.panel === "clock"
            property var _pendingAlarm: null
            property var _pendingTimer: null
            function alarmAt(hour, minute) { if (item) item.alarmAt(hour, minute); else _pendingAlarm = { hour: hour, minute: minute }; }
            function timerFor(seconds) { if (item) item.timerFor(seconds); else _pendingTimer = seconds; }
            function goBack() { return item ? item.goBack() : false; }
            function _applyPending(it) {
                if (!it) return;
                if (_pendingAlarm !== null) { const a = _pendingAlarm; _pendingAlarm = null; it.alarmAt(a.hour, a.minute); }
                if (_pendingTimer !== null) { const s = _pendingTimer; _pendingTimer = null; it.timerFor(s); }
            }
            onLoaded: panelReady.restart()
            onActiveChanged: if (!active) { _pendingAlarm = null; _pendingTimer = null; }
            sourceComponent: Component {
                PhoneClock { id: clockItem; alarms: root.alarms }
            }
        }
        Loader {
            id: filesPanel
            anchors.fill: parent
            anchors.bottomMargin: 0
            visible: root.panel === "files"
            active: root.panel === "files"
            readonly property var where: item ? item.where : ({ path: "" })
            readonly property var rows: item ? item.rows : ({})
            property var choosing: null
            onChoosingChanged: if (item) item.choosing = choosing
            function _applyPending(it) { if (it && choosing !== null) it.choosing = choosing; }
            onLoaded: panelReady.restart()
            onActiveChanged: if (!active) choosing = null
            function goBack() { return item ? item.goBack() : false; }
            function probe() { return item && item.probe ? item.probe() : ({}); }
            function keySpot(k) { return item && item.keySpot ? item.keySpot(k) : [0, 0, 0]; }
            sourceComponent: Component {
                PhoneFiles { id: filesPanel; onCloseRequested: root.panel = ""; onOpenLink: url => root.openLink(url); onAppOpened: root.panel = ""; onInstallRequested: path => root.install(path); onDatesOpened: path => { root.openEveryday("calendar", path); } }
            }
        }
        Loader {
            id: installPanel
            anchors.fill: parent
            visible: root.panel === "install"
            active: root.panel === "install"
            readonly property string step: item ? item.step : ""
            readonly property bool intro: item ? item.intro : false
            readonly property string wrong: item ? item.wrong : ""
            readonly property string mode: item ? item.mode : ""
            readonly property var shared: item ? item.shared : []
            readonly property string name: item ? item.name : ""
            property string _pendingPath: ""
            function open(path) { if (item) item.open(path); else _pendingPath = path; }
            function goBack() { return item ? item.goBack() : false; }
            function scrollTo(y) { if (item) item.scrollTo(y); }
            function _applyPending(it) { if (it && _pendingPath !== "") { const p = _pendingPath; _pendingPath = ""; it.open(p); } }
            onLoaded: panelReady.restart()
            onActiveChanged: if (!active) _pendingPath = ""
            sourceComponent: Component {
                PhoneInstall {
                    id: installItem
                    droid: root.droid
                    isHome: id => home.onHome(id)
                    onCloseRequested: root.panel = ""
                    onOpenRequested: app => root.openAndroid(app)
                    onHomeRequested: id => { if (!home.add(id)) root.say("Home is full. Remove an app first"); }
                    onAppRequested: pkg => root.showAndroid(pkg)
                }
            }
        }
        Loader {
            id: appsSettings
            anchors.fill: parent
            visible: root.panel === "appsettings"
            active: root.panel === "appsettings"
            property string pkg: ""
            readonly property string note: item ? item.note : ""
            readonly property bool restart: item ? item.restart : false
            readonly property var perms: item ? item.perms : []
            property string _pendingPkg: ""
            property var _pendingShow: null
            onPkgChanged: {
                if (item) { if (item.pkg !== pkg) item.pkg = pkg; }
                else if (pkg !== "") _pendingPkg = pkg;
            }
            function show(pkgName, direct) { if (item) item.show(pkgName, direct); else _pendingShow = { pkg: pkgName, direct: direct }; }
            function goBack() { return item ? item.goBack() : false; }
            function scrollTo(y) { if (item) item.scrollTo(y); }
            function _applyPending(it) {
                if (!it) return;
                if (_pendingShow !== null) { const s = _pendingShow; _pendingShow = null; _pendingPkg = ""; it.show(s.pkg, s.direct); pkg = it.pkg; }
                else if (_pendingPkg !== "") { const p = _pendingPkg; _pendingPkg = ""; it.pkg = p; pkg = it.pkg; }
            }
            onLoaded: panelReady.restart()
            onActiveChanged: if (!active) { pkg = ""; _pendingPkg = ""; _pendingShow = null; }
            sourceComponent: Component {
                PhoneAppsSettings {
                    id: appsSettingsItem
                    droid: root.droid
                    comms: root.comms
                    apps: home.allAppsList
                    onPkgChanged: if (appsSettings.item === appsSettingsItem && !panelReady.running) appsSettings.pkg = appsSettingsItem.pkg
                    onCloseRequested: root.panel = "settings"
                    onOpenRequested: app => root.openAndroid(app)
                    onMenuRequested: id => root.appMenu(id)
                }
            }
        }
        Loader {
            anchors.fill: parent
            visible: root.panel === "starting"
            active: root.panel === "starting"
            sourceComponent: Component {
                PhoneAndroidStart { droid: root.droid; onCloseRequested: root.goBack() }
            }
        }
        Loader {
            id: everyday
            visible: root.everydayShown && root.everydayPage === root.panel
            anchors.fill: parent
            active: root.everydayPage !== ""
            sourceComponent: ({ calculator: calculatorPage, notes: notesPage, calendar: calendarPage, photos: photosPage, weather: weatherPage })[root.everydayPage] || null
            onLoaded: root.everydayReady()
        }
        Loader {
            anchors.fill: parent
            anchors.bottomMargin: 0
            visible: root.panel === "camera"
            active: root.panel === "camera"
            sourceComponent: Component {
                PhoneCamera { onCloseRequested: root.panel = "" }
            }
        }
        Loader {
            id: assistantPage
            anchors.fill: parent
            anchors.bottomMargin: 0
            visible: root.panel === "assistant"
            active: root.panel === "assistant"
            readonly property bool showTasks: item ? item.showTasks : false
            function goBack() { return item ? item.goBack() : false; }
            sourceComponent: Component {
                PhoneAssistantSettings { assist: root.assist }
            }
        }
        Loader {
            id: bluePanel
            anchors.fill: parent
            anchors.bottomMargin: 0
            visible: root.panel === "bluetooth"
            active: root.panel === "bluetooth"
            readonly property bool asking: item ? item.asking : false
            readonly property var chosen: item ? item.chosen : null
            readonly property bool trouble: item ? item.trouble : false
            readonly property bool naming: item ? item.naming : false
            function goBack() { return item ? item.goBack() : false; }
            function boxes() { return item ? item.boxes() : []; }
            function slide(y) { if (item) item.slide(y); }
            sourceComponent: Component {
                PhoneBluetooth { radio: root.blueRadio; now: root.blue }
            }
        }
        Loader {
            id: aiPanel
            anchors.fill: parent
            anchors.bottomMargin: 0
            visible: root.panel === "ai"
            active: root.panel === "ai"
            property var _pendingAbout: null
            property var _pendingStart: null
            function about(v) { if (item) item.about(v); else _pendingAbout = v; }
            function start(v) { if (item) item.start(v); else _pendingStart = v; }
            function goBack() { return item ? item.goBack() : false; }
            function probe() { return item && item.probe ? item.probe() : ({}); }
            function fill(w) { if (item && item.fill) item.fill(w); }
            function fillForm(w) { if (item && item.fillForm) item.fillForm(w); }
            function pick(p) { if (item && item.pick) item.pick(p); }
            function scrollTo(y) { if (item && item.scrollTo) item.scrollTo(y); }
            function _applyPending(it) {
                if (!it) return;
                if (_pendingAbout !== null) { const v = _pendingAbout; _pendingAbout = null; it.about(v); }
                if (_pendingStart !== null) { const v = _pendingStart; _pendingStart = null; it.start(v); }
            }
            onLoaded: panelReady.restart()
            onActiveChanged: if (!active) { _pendingAbout = null; _pendingStart = null; }
            sourceComponent: Component {
                PhoneAi {
                    id: aiItem
                    shown: root.panel === "ai" && !root.locked && !root.screenOff
                    onCloseRequested: root.panel = ""
                    onOpenLink: url => root.openLink(url)
                    onSaid: words => root.say(words)
                    onAssistantSettings: root.panel = "assistant"
                    onTextRequested: words => { root.panel = "messages"; messagesPanel.startWith(words); }
                    // Anthropic's own sign-in, in a terminal. Nothing of it passes through here
                    onSignIn: command => { root.panel = ""; root.sway("exec foot -c /etc/osmund/mobile/foot.ini -T Claude " + command); }
                }
            }
        }
        Loader {
            anchors.fill: parent
            anchors.bottomMargin: 0
            visible: root.panel === "tailscale"
            active: root.panel === "tailscale"
            sourceComponent: Component {
                PhoneTailscale {
                    onCloseRequested: root.panel = ""
                    onOpenLink: url => root.openLink(url)
                    onSendFile: { root.panel = "files"; root.say("Hold a file, then Share"); }
                    onOpenProject: (computer, project) => root.openProject(computer, project)
                }
            }
        }
        Loader {
            anchors.fill: parent
            anchors.margins: 8
            anchors.bottomMargin: 8
            visible: root.panel === "about"
            active: root.panel === "about"
            sourceComponent: Component {
                PhoneAboutSection {
                    onCloseRequested: root.panel = ""
                    onUpdatesRequested: { root.panel = "settings"; settingsPanel.openRow("updates"); }
                }
            }
        }
    }

    // Pages start below a dead line; the room above it says which page this is
    PanelWindow {
        visible: root.panel !== "" && root.panel !== "shade" && !root.locked && root.pageDrop > 0
        anchors { top: true; left: true; right: true }
        margins { top: DisplaySafeArea.top + Theme.phoneBarH; left: DisplaySafeArea.left; right: DisplaySafeArea.right }
        implicitHeight: Math.max(1, root.pageDrop)
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.namespace: "osmund-phone-page-name"
        WlrLayershell.layer: WlrLayer.Top
        color: Theme.c.bg
        Text {
            x: 24
            // Above the line itself, not on it
            y: Math.round((DisplaySafeArea.lineTop - Theme.phoneBarH - height) / 2)
            text: ({ menu: "Menu", apps: "All apps", install: "Install", appsettings: "Apps", recents: "Open apps", dialer: "Phone" })[root.panel] || root.panel.charAt(0).toUpperCase() + root.panel.slice(1)
            color: Theme.c.fg
            font.family: Theme.font
            font.pixelSize: Theme.textDisplay
            font.weight: Font.DemiBold
        }
    }

    // What an Android app asks. Over every app and both bars, where no app can draw
    PanelWindow {
        visible: root.questionShown
        anchors { top: true; bottom: true; left: true; right: true }
        margins { top: DisplaySafeArea.top; bottom: DisplaySafeArea.bottom; left: DisplaySafeArea.left; right: DisplaySafeArea.right }
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.namespace: "osmund-phone-question"
        WlrLayershell.layer: WlrLayer.Overlay
        color: Theme.alpha(Theme.c.bg, 0.8)
        Loader {
            id: questionPage
            anchors.fill: parent
            active: root.questionShown
            readonly property bool awake: item ? item.awake : false
            function goBack() { if (item) item.goBack(); }
            sourceComponent: Component {
                PhoneQuestion { droid: root.droid; comms: root.comms; question: root.question; shown: root.questionShown }
            }
        }
    }

    // A call, over everything while the phone is in use
    PanelWindow {
        visible: root.callShown && !root.locked
        anchors { top: true; bottom: true; left: true; right: true }
        margins { top: DisplaySafeArea.top; bottom: DisplaySafeArea.bottom; left: DisplaySafeArea.left; right: DisplaySafeArea.right }
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.namespace: "osmund-phone-call"
        WlrLayershell.layer: WlrLayer.Overlay
        color: Theme.c.bg
        Loader {
            id: callPage
            anchors.fill: parent
            anchors.topMargin: 44
            active: root.callShown && !root.locked
            readonly property bool pad: item ? item.pad : false
            sourceComponent: Component {
                PhoneCall { comms: root.comms }
            }
        }
    }

    // An alarm or a timer that rings, the same way
    PanelWindow {
        visible: root.ringShown && !root.locked
        anchors { top: true; bottom: true; left: true; right: true }
        margins { top: DisplaySafeArea.top; bottom: DisplaySafeArea.bottom; left: DisplaySafeArea.left; right: DisplaySafeArea.right }
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.namespace: "osmund-phone-ring"
        WlrLayershell.layer: WlrLayer.Overlay
        color: Theme.c.bg
        Loader {
            anchors.fill: parent
            active: root.ringShown && !root.locked
            sourceComponent: Component {
                PhoneClockRing { alarms: root.alarms; timeText: root.timeText }
            }
        }
    }

    // Lock screen, and the OLED-black Always-On Display (AOD) when the screen is off.
    PanelWindow {
        visible: root.locked || root.dark
        anchors { top: true; bottom: true; left: true; right: true }
        margins { top: DisplaySafeArea.top; bottom: DisplaySafeArea.bottom; left: DisplaySafeArea.left; right: DisplaySafeArea.right }
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.namespace: "osmund-phone-lock"
        WlrLayershell.layer: WlrLayer.Overlay
        WlrLayershell.keyboardFocus: WlrKeyboardFocus.Exclusive
        // lint-ok: OLED black keeps off pixels unlit on Always-On Display
        color: "#000000"
        PhoneLock {
            id: lockPanel
            anchors.fill: parent
            visible: root.locked && !root.dark
            onUnlocked: { root.locked = false; const to = lockPanel.after; lockPanel.after = ""; if (to.indexOf("note:") === 0) root.noteOpen(noter.find(Number(to.slice(5))), "default"); else if (to !== "") root.openApp(to); }
            nextAlarm: root.nextAlarm
            crowded: root.noteRows > 0
            callsProblem: link.callsProblem
            onEmergency: number => link.dial(number, "")
        }
        // For the program that puts this shell in the place of another (osmund-update shell): it looks for these in a
        // picture of the screen, and only then ends the other one, so the phone is never without a lock screen
        Row {
            z: 10
            visible: root.shellMark.length === 24
            Repeater {
                model: root.shellMark.length === 24 ? [0, 6, 12, 18] : []
                delegate: Rectangle { required property int modelData; width: 4; height: 4; color: "#" + root.shellMark.slice(modelData, modelData + 6) }
            }
        }
        // What the service lets be seen here: as chosen in Settings, and never a code. A tap asks for the PIN
        PhoneLockNotes {
            id: lockNotes
            visible: root.locked && !root.dark && !lockPanel.pinOpen && !lockPanel.helpOpen && root.noteRows > 0
            lock: root.notes ? root.notes.lock : ({ rows: [], more: 0 })
            most: DisplaySafeArea.low ? 2 : 4
            x: 16
            width: parent.width - 32
            y: DisplaySafeArea.beside(parent.height - (Theme.phoneIos ? 148 : 96) - height, height, 0, parent.height)
            onTapped: id => { lockPanel.after = "note:" + id; lockPanel.pinOpen = true; }
        }
        // How many, never who or what. Only until the notifications are there
        Text {
            visible: !root.notesOn && root.locked && !root.dark && !lockPanel.pinOpen && !lockPanel.helpOpen && root.missed + root.unread + root.missedAlarms + (root.aiWaiting ? 1 : 0) > 0
            anchors.horizontalCenter: parent.horizontalCenter
            y: DisplaySafeArea.beside(parent.height - 112 - height, height, 0, parent.height)
            text: [root.missed > 0 ? root.missed + (root.missed === 1 ? " missed call" : " missed calls") : "", root.unread > 0 ? root.unread + (root.unread === 1 ? " new message" : " new messages") : "", root.missedAlarms > 0 ? root.missedAlarms + (root.missedAlarms === 1 ? " missed alarm" : " missed alarms") : "", root.aiWaiting ? "1 answer from OSmund AI" : ""].filter(t => t !== "").join(" · ")
            color: Theme.c.fg
            font.family: Theme.font
            font.pixelSize: Theme.text
        }
        ObButton {
            visible: root.locked && !root.dark && root.callHidden && root.callPhase !== ""
            semanticId: "lock-call"
            anchors.horizontalCenter: parent.horizontalCenter
            y: DisplaySafeArea.low ? parent.height - 160 : DisplaySafeArea.beside(104, Theme.controlH, 0, parent.height)
            height: Theme.controlH
            text: "Back to the call " + root.talkTime
            onClicked: link.hidden = false
        }
        // The call sits on the lock screen and can only be answered or ended. The phone stays locked.
        Loader {
            id: lockCall
            anchors.fill: parent
            visible: root.locked && root.callShown
            active: root.locked && root.callShown
            readonly property bool pad: item ? item.pad : false
            sourceComponent: Component {
                PhoneCall { comms: root.comms }
            }
        }
        // An alarm too: it can be snoozed or stopped here, and nothing else
        Loader {
            anchors.fill: parent
            visible: root.locked && root.ringShown
            active: root.locked && root.ringShown
            sourceComponent: Component {
                PhoneClockRing { alarms: root.alarms; timeText: root.timeText }
            }
        }
        // Always-On Display (AOD): dimmed time + under-display fingerprint target on pure black
        Item {
            id: aodLayer
            objectName: "aod-layer"
            anchors.fill: parent
            visible: root.dark && root.locked
            Text {
                anchors.horizontalCenter: parent.horizontalCenter
                y: Math.round(parent.height * 0.20)
                text: root.timeText
                color: Theme.alpha(Theme.c.fg, 0.55)
                font.family: Theme.font
                font.pixelSize: 64
                font.weight: Font.Light
            }
            FingerprintIcon {
                objectName: "aod-finger-target"
                readonly property var s: lockPanel.sensor
                readonly property real across: s ? aodLayer.width / s.w : 1
                readonly property real down: s ? aodLayer.height / s.h : 1
                visible: lockPanel.aodFingerReady
                stateMode: "aod"
                sensorRadius: s ? Math.round(s.r * across) : 34
                x: s ? Math.round(s.x * across) - sensorRadius : (aodLayer.width - width) / 2
                y: s ? Math.round(s.y * down) - sensorRadius : aodLayer.height - 200
            }
            MouseArea { anchors.fill: parent; enabled: aodLayer.visible }
        }
        MouseArea { anchors.fill: parent; visible: root.dark && !root.locked; enabled: root.dark && !root.locked }
    }

    // In-call proximity blanking: darkens the screen and swallows all cheek/ear touches while held to the ear.
    PanelWindow {
        visible: root.proxBlank
        anchors { top: true; bottom: true; left: true; right: true }
        margins { top: DisplaySafeArea.top; bottom: DisplaySafeArea.bottom; left: DisplaySafeArea.left; right: DisplaySafeArea.right }
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.namespace: "osmund-phone-proximity"
        WlrLayershell.layer: WlrLayer.Overlay
        WlrLayershell.keyboardFocus: WlrKeyboardFocus.Exclusive
        color: "#000000"
        MouseArea {
            objectName: "proximity-guard"
            anchors.fill: parent
            enabled: root.proxBlank
            hoverEnabled: true
            preventStealing: true
        }
    }

    // An alarm during a call
    PanelWindow {
        visible: root.ringCard
        anchors { top: true; left: true }
        margins { top: DisplaySafeArea.top + DisplaySafeArea.clearOf(0, 56, DisplaySafeArea.partW, 136); left: DisplaySafeArea.left + 12 }
        implicitWidth: DisplaySafeArea.partW - 24
        implicitHeight: 136
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.namespace: "osmund-phone-ring-card"
        WlrLayershell.layer: WlrLayer.Overlay
        color: "transparent"
        Loader {
            anchors.fill: parent
            active: root.ringCard
            sourceComponent: Component {
                PhoneClockRing { small: true; radius: 18; border.width: 1; border.color: Theme.c.border; alarms: root.alarms }
            }
        }
    }

    // The assistant's sheet. A tap above it puts it away, unless it is busy: then only Stop does.
    // It is not on the screen as far as its own eyes go, so it can never answer its own questions.
    PanelWindow {
        visible: root.sheetShown
        anchors { top: true; bottom: true; left: true; right: true }
        margins { top: DisplaySafeArea.top; bottom: DisplaySafeArea.bottom; left: DisplaySafeArea.left; right: DisplaySafeArea.right }
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.namespace: "osmund-phone-assistant"
        WlrLayershell.layer: WlrLayer.Overlay
        // It floats over what you were doing, which stays in sight. Only a question that needs a yes dims it
        color: Theme.alpha(Theme.c.bg, root.assistCard ? 0.7 : 0.12)
        Item {
            anchors.fill: parent
            Accessible.ignored: true
            MouseArea { anchors.fill: parent; onClicked: if (!root.assistBusy) root.closeAssist() }
            Loader {
                id: assistantSheet
                x: 8
                width: parent.width - 16
                anchors.bottom: parent.bottom
                anchors.bottomMargin: Theme.phoneNavH + 4
                active: root.sheetShown
                property string about: ""
                property string _pendingAbout: ""
                readonly property int keysH: item ? item.keysH : 0
                onAboutChanged: {
                    if (item) { if (item.about !== about) item.about = about; }
                    else if (about !== "") _pendingAbout = about;
                }
                function _applyPending(it) { if (it && _pendingAbout !== "") { const a = _pendingAbout; _pendingAbout = ""; it.about = a; about = it.about; } }
                onLoaded: panelReady.restart()
                onActiveChanged: if (!active) _pendingAbout = ""
                function goBack() { return item ? item.goBack() : false; }
                sourceComponent: Component {
                    PhoneAssistant {
                        id: assistantSheetItem
                        width: assistantSheet.width
                        assist: root.assist
                        locked: root.locked
                        marks: answerPicker
                        onAboutChanged: if (assistantSheet.item === assistantSheetItem && !panelReady.running) assistantSheet.about = assistantSheetItem.about
                        onCloseRequested: root.closeAssist()
                        onSettingsRequested: { root.closeAssist(); root.panel = "assistant"; }
                    }
                }
            }
            PhoneSelect { id: answerPicker; roof: Theme.phoneBarH; keysH: assistantSheet.keysH > 0 ? assistantSheet.keysH + Theme.phoneNavH + 4 : 0 }
        }
    }
    // The sign that it is acting, with Stop
    PanelWindow {
        visible: root.signShown
        anchors { top: true; left: true }
        margins { top: DisplaySafeArea.top + DisplaySafeArea.clearOf(0, 48, DisplaySafeArea.partW, 64); left: DisplaySafeArea.left + 12 }
        implicitWidth: DisplaySafeArea.partW - 24
        implicitHeight: 64
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.namespace: "osmund-phone-assistant-sign"
        WlrLayershell.layer: WlrLayer.Overlay
        color: "transparent"
        Rectangle {
            anchors.fill: parent
            Accessible.ignored: true
            radius: 18
            color: Theme.c.surface
            border.width: 2
            border.color: Theme.c.accent
            Rectangle { x: 18; anchors.verticalCenter: parent.verticalCenter; width: 12; height: 12; radius: 6; color: Theme.c.accent }
            Text { x: 42; anchors.verticalCenter: parent.verticalCenter; width: parent.width - 150; elide: Text.ElideRight; text: "Assistant: " + root.assistSign; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold }
            ObButton { semanticId: "assistant-sign-stop"; anchors.right: parent.right; anchors.rightMargin: 8; anchors.verticalCenter: parent.verticalCenter; width: 88; height: Theme.controlH; kind: "danger"; text: "Stop"; onClicked: helper.stop() }
        }
    }

    // While it uses an app: a bar where the status bar was, and a frame around the app that touches go through. Both
    // in the good part of the screen, as Stop has to be seen and pressed
    PanelWindow {
        id: usingWin
        visible: root.usingShown
        anchors { top: true; left: true; right: true }
        margins { top: DisplaySafeArea.top + DisplaySafeArea.clearOf(0, 0, DisplaySafeArea.partW, Theme.phoneBarH); left: DisplaySafeArea.left; right: DisplaySafeArea.right }
        implicitHeight: Theme.phoneBarH
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.namespace: "osmund-phone-assistant-bar"
        WlrLayershell.layer: WlrLayer.Overlay
        color: Theme.c.surface
        PhoneAssistantBar { id: usingBar; anchors.fill: parent; assist: root.assist }
    }
    Variants {
        model: ["top", "bottom", "left", "right"]
        PanelWindow {
            required property string modelData
            visible: root.usingShown
            anchors { top: modelData !== "bottom"; bottom: modelData !== "top"; left: modelData !== "right"; right: modelData !== "left" }
            margins { top: DisplaySafeArea.top + Theme.phoneBarH; bottom: DisplaySafeArea.bottom + Theme.phoneNavH; left: DisplaySafeArea.left; right: DisplaySafeArea.right }
            implicitWidth: 4
            implicitHeight: 4
            exclusionMode: ExclusionMode.Ignore
            mask: Region {}
            WlrLayershell.namespace: "osmund-phone-assistant-frame"
            WlrLayershell.layer: WlrLayer.Overlay
            color: root.assistYours ? Theme.c.green : Theme.c.cyan
        }
    }

    // Volume and screenshot message
    PanelWindow {
        visible: root.hudText !== "" && !root.dark
        anchors { top: true; left: true }
        margins { top: DisplaySafeArea.top + DisplaySafeArea.clearOf(0, 56, DisplaySafeArea.partW, 72); left: DisplaySafeArea.left + Math.round((DisplaySafeArea.partW - width) / 2) }
        implicitWidth: Math.min(400, DisplaySafeArea.partW - 24)
        implicitHeight: 72
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.namespace: "osmund-phone-hud"
        WlrLayershell.layer: WlrLayer.Overlay
        color: "transparent"
        Rectangle {
            anchors.fill: parent
            Accessible.ignored: true
            radius: 18
            color: Theme.c.surface
            border.width: 1
            border.color: Theme.c.border
            Text { x: 18; y: root.hudLevel >= 0 ? 14 : 25; width: parent.width - 36; elide: Text.ElideRight; text: root.hudText; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: 16 }
            MouseArea { anchors.fill: parent; enabled: root.hudOpens !== "" && !root.locked; onClicked: { root.hudText = ""; root.openApp(root.hudOpens); } }
            Rectangle {
                visible: root.hudLevel >= 0
                x: 18; y: 46
                width: parent.width - 36; height: 8; radius: 4
                color: Theme.c.border
                Rectangle { width: Math.round(parent.width * Math.max(0, root.hudLevel)); height: 8; radius: 4; color: Theme.c.accent }
            }
        }
    }

    // A notification drops in under the status bar. It leaves by itself, or with a swipe
    PanelWindow {
        id: noteWin
        property real up: root.noteShown ? 1 : 0
        Behavior on up { NumberAnimation { duration: Theme.normal; easing.type: Theme.easing } }
        visible: root.noteRoom && root.note !== null && (root.noteShown || noteWin.up > 0)
        anchors { top: true; left: true }
        margins { top: DisplaySafeArea.top + DisplaySafeArea.clearOf(0, Theme.phoneBarH + 4, DisplaySafeArea.partW, noteCard.height); left: DisplaySafeArea.left + 10 }
        implicitWidth: DisplaySafeArea.partW - 20
        implicitHeight: noteCard.height
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.namespace: "osmund-phone-note"
        WlrLayershell.layer: WlrLayer.Overlay
        WlrLayershell.keyboardFocus: WlrKeyboardFocus.None
        color: "transparent"
        PhoneNote {
            id: noteCard
            dropped: true
            width: parent.width
            y: -Math.round((1 - noteWin.up) * height)
            note: root.note || ({})
            when: "now"
            // Over a keyboard on half a screen there is little room
            lines: DisplaySafeArea.low && (root.keysShown || root.pageTyping) ? 1 : 2
            onOpened: root.noteOpen(root.note, "default")
            onGone: { noter.away(root.note.id); root.noteAway(); }
            onLifted: root.noteAway()
            onPressed: action => root.noteOpen(root.note, action)
        }
    }

    // ---- Volume
    // One bar, beside the buttons
    PanelWindow {
        visible: root.volumeBar !== "" && !root.dark
        anchors { top: true; right: true }
        margins { top: DisplaySafeArea.top + DisplaySafeArea.clearOf(DisplaySafeArea.partW - 78, DisplaySafeArea.low ? Math.round((DisplaySafeArea.partH - 300) / 2) : 300, 64, 300); right: DisplaySafeArea.right + 14 }
        implicitWidth: 64
        implicitHeight: 300
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.namespace: "osmund-phone-volume"
        WlrLayershell.layer: WlrLayer.Overlay
        color: "transparent"
        PhoneTallSlider {
            anchors.fill: parent
            headroom: 56
            name: root.volumeKind.name
            icon: root.volumeKind.icon
            level: root.volumeLevel
            onMoved: v => sounds.move(root.volumeBar, v)
            onReleased: sounds.letGo()
        }
        Item {
            objectName: "volume-all"
            Accessible.role: Accessible.Button
            Accessible.name: "All volumes"
            width: parent.width
            height: 56
            Glyph { anchors.centerIn: parent; name: "dots"; size: Theme.iconLg; stroke: 3; ink: root.volumeLevel > 0.9 ? Theme.c.bg : Theme.c.fg }
            MouseArea { anchors.fill: parent; onClicked: sounds.openAll() }
        }
    }
    PanelWindow {
        visible: root.sheet !== null && !root.dark && (!root.locked || root.sheet.kind === "power")
        anchors { top: true; bottom: true; left: true; right: true }
        margins { top: DisplaySafeArea.top; bottom: DisplaySafeArea.bottom; left: DisplaySafeArea.left; right: DisplaySafeArea.right }
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.namespace: "osmund-phone-sheet"
        WlrLayershell.layer: WlrLayer.Overlay
        color: Theme.alpha(Theme.c.bg, 0.6)
        Loader {
            anchors.fill: parent
            active: root.sheet !== null && !root.dark && (!root.locked || root.sheet.kind === "power")
            sourceComponent: Component {
                PhoneSheet {
                    title: root.sheet ? root.sheet.title : ""
                    note: root.sheet && root.sheet.note ? root.sheet.note : ""
                    items: root.sheet ? root.sheet.items : []
                    onChosen: id => root.sheetChosen(id)
                    onCloseRequested: root.sheet = null
                }
            }
        }
    }
    // Every volume. A tap outside puts it away.
    PanelWindow {
        visible: root.volumeAll && !root.dark
        anchors { top: true; bottom: true; left: true; right: true }
        margins { top: DisplaySafeArea.top; bottom: DisplaySafeArea.bottom; left: DisplaySafeArea.left; right: DisplaySafeArea.right }
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.namespace: "osmund-phone-volumes"
        WlrLayershell.layer: WlrLayer.Overlay
        color: Theme.alpha(Theme.c.bg, 0.6)
        MouseArea { anchors.fill: parent; onClicked: sounds.close() }
        Rectangle {
            x: 24
            id: volumesCard
            y: DisplaySafeArea.low ? Math.round((parent.height - height) / 2) : DisplaySafeArea.beside(230, height, 0, parent.height)
            width: parent.width - 48
            height: Math.min(452, parent.height - 16)
            radius: Theme.panelRadius(Theme.radiusLg)
            color: Theme.panelBg
            border.width: 1
            border.color: Theme.panelBorder
            MouseArea { anchors.fill: parent }
            Text { anchors.horizontalCenter: parent.horizontalCenter; y: 24; text: "Volume"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textLg; font.weight: Font.Bold }
            Repeater {
                model: [ { id: "silent", x: 8, name: root.volumeSilent ? "Silent is on" : "Silent is off", icon: root.volumeSilent ? "mute-bell" : "bell" }, { id: "settings", x: volumesCard.width - 56, name: "Sound settings", icon: "settings" } ]
                delegate: Item {
                    id: corner
                    required property var modelData
                    x: modelData.x
                    y: 8
                    width: 48
                    height: 56
                    objectName: "volumes-" + modelData.id
                    Accessible.role: Accessible.Button
                    Accessible.name: modelData.name
                    Glyph { anchors.centerIn: parent; name: corner.modelData.icon; size: Theme.iconLg; ink: corner.modelData.id === "silent" && root.volumeSilent ? Theme.c.accent : Theme.c.fg }
                    MouseArea {
                        anchors.fill: parent
                        onClicked: {
                            if (corner.modelData.id === "silent") sounds.setSilent(!root.volumeSilent);
                            else if (!root.locked) { sounds.close(); root.panel = "settings"; settingsPanel.page = "sounds"; }
                        }
                    }
                }
            }
            Row {
                anchors.horizontalCenter: parent.horizontalCenter
                y: 76
                spacing: Math.min(20, Math.floor((volumesCard.width - 336) / 3))
                Repeater {
                    model: root.volumeKinds
                    delegate: Item {
                        id: column
                        required property var modelData
                        width: 80
                        height: volumesCard.height - 102
                        PhoneTallSlider {
                            width: parent.width
                            height: parent.height - 40
                            name: column.modelData.name
                            icon: column.modelData.icon
                            level: root.volumeLevels[column.modelData.id]
                            onMoved: v => sounds.move(column.modelData.id, v)
                            onReleased: sounds.letGo()
                        }
                        Text { anchors.horizontalCenter: parent.horizontalCenter; y: parent.height - 28; text: column.modelData.name; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
                    }
                }
            }
        }
    }
}
