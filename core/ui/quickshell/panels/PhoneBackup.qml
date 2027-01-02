import Quickshell
import Quickshell.Io
import QtQuick
import qs.controls
import qs.theme

// Settings, Backup. /usr/lib/osmund/backup does the work and says how far it is in backup.json. Passphrases go in on its
// stdin and are kept nowhere. The page that holds this types into `box`, and asks for files to be chosen.
Column {
    id: page
    property string view: ""           // "" | pass | what | where | open | cable
    property var now: ({ every: "off", keep: 3, kinds: [], folders: [], to: "phone", place: "", called: "", last: 0, last_size: 0, wrong: "", pass: false, all_folders: [], here: [], drives: [], undo: false })
    property bool known: false
    property var work: ({ busy: null })
    property string error: ""
    property string note: ""
    property var computers: null
    // The backup that is being put back: its path, what is in it, and what of that is wanted
    property string file: ""
    property var inside: null
    property var wanted: []
    property string pass: ""
    property string first: ""          // the new passphrase, typed once
    property string asking: ""         // what the box is for: new, again, check, open
    property bool show: false
    property string mended: ""
    signal fileRequested()
    readonly property bool busy: page.work.busy !== null && page.work.busy !== undefined
    readonly property bool typing: page.visible && page.asking !== "" && !page.busy
    readonly property alias box: field
    property var marks: null           // what picks text on this page
    spacing: Theme.space3

    readonly property var kinds: [
        { id: "contacts", name: "Contacts" }, { id: "calls", name: "Calls" }, { id: "texts", name: "Messages" }, { id: "alarms", name: "Alarms and cities" },
        { id: "notes", name: "Notes" }, { id: "ai", name: "AI threads" }, { id: "words", name: "Words the keyboard learned" }, { id: "settings", name: "Settings" },
        { id: "home", name: "Home screen" }, { id: "files", name: "Files" }, { id: "secrets", name: "Passwords and sign-ins" }
    ]
    readonly property var words: ({ start: "Getting ready", copy: "Copying and encrypting", check: "Reading it back to check it", send: "Sending it to your computer", put: "Putting things back", cable: "Waiting for the computer" })

    PhoneAsk { id: line; helper: Quickshell.env("OSMUND_BACKUP_HELPER") || "/usr/lib/osmund/backup" }
    FileView {
        path: Quickshell.env("XDG_RUNTIME_DIR") + "/backup.json"
        watchChanges: true
        printErrors: false
        onFileChanged: reload()
        onLoaded: page.hear(text())
    }
    function hear(text) {
        let v = null;
        try { v = JSON.parse(text); } catch (e) {}
        if (!v || v.busy === undefined) return;
        const was = page.busy;
        page.work = v;
        if (was && v.busy === null) { page.note = v.note || ""; page.look(); if (page.view === "cable") page.view = ""; if (page.view === "open" && v.wrong !== true) page.leave(); }
    }
    function look() { line.ask({ cmd: "state" }, page.heardState); }
    function heardState(r) { if (r.ok) { page.now = r; page.known = true; } else page.error = r.error; }
    function set(what) { line.ask(Object.assign({ cmd: "set" }, what), page.heardState); }
    onVisibleChanged: { if (page.visible) page.look(); else page.leave(); }

    function forget() { field.clear(); page.first = ""; page.asking = ""; page.show = false; page.error = ""; }
    function leave() { page.forget(); page.pass = ""; page.file = ""; page.inside = null; page.view = ""; }
    function goBack() { if (page.view === "") return false; page.leave(); return true; }
    function open(view) { page.leave(); page.note = ""; page.view = view; if (view === "where") line.ask({ cmd: "state" }, page.heardState); if (view === "pass") page.asking = page.now.pass ? "check" : "new"; if (view === "where") devices.running = true; }

    // ---- The passphrase box. Enter and the button below it do the same
    function enter() {
        const t = field.text;
        page.error = "";
        if (page.asking === "new") {
            if (t.length < 10) { page.error = "Use at least 10 letters. Four words in a row are strong, and easier to keep."; return; }
            page.first = t; field.clear(); page.asking = "again";
        } else if (page.asking === "again") {
            if (t !== page.first) { page.error = "That was not the same. Type a new one."; page.first = ""; field.clear(); page.asking = "new"; return; }
            line.ask({ cmd: "pass", pass: t }, page.heardPass);
        } else if (page.asking === "check") line.ask({ cmd: "is-pass", pass: t }, page.heardCheck);
        else if (page.asking === "open") { page.pass = t; page.read(); }
    }
    function heardPass(r) { if (!r.ok) { page.error = r.error; return; } page.leave(); page.note = "The passphrase is set. Write it down and keep it somewhere safe."; page.look(); }
    function heardCheck(r) { if (!r.ok) { page.error = r.error; return; } page.leave(); page.note = "That is the right passphrase."; }

    // ---- Putting back: first what is inside
    function take(path) { page.leave(); page.note = ""; page.view = "open"; page.file = path; page.read(); }
    function read() { line.ask({ cmd: "look", path: page.file, pass: page.pass }, page.heardInside); }
    function heardInside(r) {
        field.clear();
        if (r.ok) { page.asking = ""; page.error = ""; page.inside = r; page.wanted = r.kinds.map(k => k.id).filter(k => k !== "secrets"); return; }
        page.asking = "open";
        page.error = r.error === "passphrase" ? "" : r.error;
    }
    function heardStart(r) { if (!r.ok) page.error = r.error; }
    function flip(list, id) { return list.indexOf(id) >= 0 ? list.filter(x => x !== id) : list.concat([id]); }
    function make() {
        page.error = ""; page.note = "";
        if (!page.now.pass) { page.open("pass"); return; }
        line.ask({ cmd: "make" }, page.heardStart);
    }

    function size(n) { return n < 1e6 ? Math.max(1, Math.round(n / 1000)) + " kB" : n < 1e9 ? Math.round(n / 1e6) + " MB" : (n / 1e9).toFixed(1) + " GB"; }
    function day(s) { return Qt.formatDateTime(new Date(s * 1000), "d MMMM yyyy, HH:mm"); }
    readonly property string whereTo: page.now.to === "phone" ? "On this phone, in Files" : page.now.called === "" ? "Not chosen" : page.now.called
    readonly property string whatOf: {
        const on = page.kinds.filter(k => page.now.kinds.indexOf(k.id) >= 0);
        return on.length === page.kinds.length ? "Everything, with passwords" : on.length === page.kinds.length - 1 && page.now.kinds.indexOf("secrets") < 0 ? "Everything but passwords and sign-ins" : on.length === 0 ? "Nothing" : on.map(k => k.name).join(", ");
    }

    // The person's own computers on Tailscale that are on now
    Process {
        id: devices
        command: ["tailscale", "status", "--json"]
        stdout: StdioCollector { id: devicesOut }
        onExited: (code, status) => {
            let v = null;
            try { v = JSON.parse(devicesOut.text); } catch (e) {}
            const me = v && v.Self ? v.Self.UserID : null, all = v && v.Peer ? Object.keys(v.Peer).map(k => v.Peer[k]) : [];
            page.computers = all.filter(d => d.Online === true && d.UserID === me && d.TailscaleIPs && d.TailscaleIPs.length > 0).map(d => ({ place: d.TailscaleIPs[0], called: d.HostName }));
        }
    }

    component Words: Text { width: parent ? parent.width : 0; wrapMode: Text.WordWrap; textFormat: Text.PlainText; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd }
    component Head: Text { width: parent ? parent.width : 0; wrapMode: Text.WordWrap; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textLg; font.weight: Font.DemiBold }
    // A line that leads somewhere, or is one of a few
    component Line: Rectangle {
        id: row
        property string title: ""
        property string sub: ""
        property bool on: false
        signal pressed()
        width: parent ? parent.width : 0
        height: lineWords.height + 2 * Theme.space3
        radius: Theme.radiusLg
        color: lineMa.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : Theme.c.surface
        border.width: row.on ? 2 : 1
        border.color: row.on ? Theme.focusRing : Theme.c.border
        Accessible.role: Accessible.Button
        Accessible.name: row.title + (row.sub !== "" ? ", " + row.sub : "")
        Accessible.onPressAction: row.pressed()
        Column {
            id: lineWords
            x: Theme.space4
            y: Theme.space3
            width: parent.width - 2 * Theme.space4 - Theme.icon
            spacing: 2
            Text { width: parent.width; text: row.title; textFormat: Text.PlainText; elide: Text.ElideRight; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold }
            Text { visible: row.sub !== ""; width: parent.width; text: row.sub; textFormat: Text.PlainText; wrapMode: Text.WordWrap; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
        }
        Glyph { anchors.right: parent.right; anchors.rightMargin: Theme.space3; anchors.verticalCenter: parent.verticalCenter; name: row.on ? "check" : "next"; size: 16; ink: row.on ? Theme.c.accent : Theme.c.muted }
        MouseArea { id: lineMa; anchors.fill: parent; onClicked: row.pressed() }
    }

    // ---- At work
    PhoneCard {
        visible: page.busy
        PhoneProgress { words: page.busy ? page.words[page.work.busy.at] || "Working" : ""; part: page.busy && ["copy", "check", "put"].indexOf(page.work.busy.at) >= 0 ? page.work.busy.part : -1 }
        Words { visible: page.busy && page.work.busy.at === "cable"; text: "Type this in the browser of the computer on the cable. It works for ten minutes, on the cable only."; color: Theme.c.fg }
        Text { visible: page.busy && page.work.busy.at === "cable"; width: parent.width; wrapMode: Text.WrapAnywhere; text: page.busy && page.work.busy.address ? page.work.busy.address : ""; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.mono; font.pixelSize: Theme.textLg; font.weight: Font.DemiBold }
        Words { visible: text !== ""; text: page.busy && page.work.busy.said ? page.work.busy.said : ""; color: Theme.greenText }
        ObButton { visible: page.busy && page.work.busy.at === "cable"; semanticId: "backup-cable-stop"; width: parent.width; text: "Done"; onClicked: line.ask({ cmd: "stop" }, page.heardStart) }
    }
    Words { visible: page.note !== "" && !page.busy; text: page.note; color: page.work.wrong === true ? Theme.redText : Theme.c.fg; font.pixelSize: Theme.text }
    Repeater { model: page.note !== "" && !page.busy && page.work.left ? page.work.left : []; delegate: Words { required property string modelData; text: "\u2022 " + modelData } }
    Words { visible: page.error !== ""; text: page.error; color: Theme.redText; font.pixelSize: Theme.text }

    // ---- A passphrase
    Column {
        visible: page.asking !== "" && !page.busy
        width: parent.width
        spacing: Theme.space3
        Head { text: page.asking === "new" ? "Choose a passphrase" : page.asking === "again" ? "Type it once more" : page.asking === "check" ? "Do you still know it?" : "The passphrase of this backup" }
        Words { visible: page.asking === "new"; text: "It encrypts every backup. Nobody can read one without it, and nobody can get it back for you: not OSmund, and not this phone. If you lose it, your backups are lost. Write it down, and keep that away from the phone."; color: Theme.c.fg }
        Words { visible: page.asking === "check"; text: "Try your passphrase here before you need it." }
        Rectangle {
            width: parent.width
            height: 60
            radius: Theme.radiusLg
            color: Theme.c.surface
            border.width: 1
            border.color: Theme.c.accent
            EditLine { id: field; objectName: "backup-passphrase"; x: Theme.space4; width: parent.width - 100; height: parent.height; limit: 200; placeholder: "Passphrase"; hidden: !page.show; guarded: true; marks: page.marks }
            ObButton { anchors.right: parent.right; anchors.rightMargin: Theme.space2; anchors.verticalCenter: parent.verticalCenter; kind: "ghost"; text: page.show ? "Hide" : "Show"; onClicked: page.show = !page.show }
        }
        ObButton { semanticId: "backup-pass-go"; width: parent.width; kind: "primary"; text: page.asking === "new" ? "Next" : page.asking === "again" ? "Use this passphrase" : page.asking === "check" ? "Check it" : "Open"; onClicked: page.enter() }
        ObButton { visible: page.asking === "check"; semanticId: "backup-pass-new"; width: parent.width; text: "Choose a new one"; onClicked: { page.forget(); page.asking = "new"; } }
        Words { visible: page.asking === "check"; text: "Backups you have made keep the passphrase they were made with." }
    }

    // ---- The first page
    Column {
        visible: page.view === "" && !page.busy
        width: parent.width
        spacing: Theme.space3
        PhoneCard {
            Head { text: page.now.last > 0 ? "Last backup" : "No backup yet" }
            Words { text: page.now.last > 0 ? page.day(page.now.last) + ", " + page.size(page.now.last_size) : "A backup brings your things to another phone, or back to this one." }
            Words { visible: page.now.wrong !== ""; text: "The last one by itself did not work: " + page.now.wrong; color: Theme.redText }
            ObButton { semanticId: "backup-make"; width: parent.width; kind: "primary"; text: page.now.pass ? "Back up now" : "Set up backups"; onClicked: page.make() }
        }
        Line { objectName: "backup-what"; title: "What"; sub: page.whatOf; onPressed: page.open("what") }
        Line { objectName: "backup-where"; title: "Where"; sub: page.whereTo; onPressed: page.open("where") }
        Line { objectName: "backup-pass"; title: "Passphrase"; sub: page.now.pass ? "Set. Try it, or choose a new one" : "Not set"; onPressed: page.open("pass") }
        Head { text: "By itself" }
        PhoneChoice { width: page.width; name: "Backup"; options: [{ id: "off", name: "Off" }, { id: "day", name: "Daily" }, { id: "week", name: "Weekly" }, { id: "month", name: "Monthly" }]; chosen: page.now.every; onPicked: id => { if (id !== "off" && !page.now.pass) { page.open("pass"); return; } page.set({ every: id }); } }
        PhoneChoice { visible: page.now.every !== "off" && page.now.to !== "computer"; width: page.width; name: "Keep"; options: [{ id: 2, name: "Keep 2" }, { id: 3, name: "Keep 3" }, { id: 7, name: "Keep 7" }, { id: 14, name: "Keep 14" }]; chosen: page.now.keep; onPicked: id => page.set({ keep: id }) }
        Words { visible: page.now.every !== "off"; text: "While the phone charges. Older ones that it made by itself are removed; those you made stay." }
        Words { visible: page.now.every !== "off" && page.now.to === "phone"; text: "These stay on this phone, so they don't help if you lose it. Choose a memory stick or a computer for that." }
        Head { text: "Put a backup back" }
        Words { text: "You see what is inside first. What you have here stays." }
        Repeater {
            model: page.now.here.slice(0, 5)
            delegate: Line { required property var modelData; title: modelData.name; sub: page.size(modelData.size); onPressed: page.take(modelData.path) }
        }
        ObButton { semanticId: "backup-choose"; width: parent.width; text: "Choose a file"; onClicked: page.fileRequested() }
        ObButton { visible: page.now.undo; semanticId: "backup-undo"; width: parent.width; text: "Undo the settings that were put back"; onClicked: line.ask({ cmd: "undo" }, page.heardUndo) }
        Head { text: "With a computer on the cable" }
        ObButton { semanticId: "backup-cable"; width: parent.width; text: "Copy to or from a computer"; onClicked: { page.note = ""; page.error = ""; line.ask({ cmd: "cable", path: page.now.here.length > 0 ? page.now.here[0].path : "" }, page.heardStart); } }
        Words { text: page.now.here.length > 0 ? "The computer can save the newest backup, or hand one to the phone." : "The computer can hand a backup to the phone." }
    }
    function heardUndo(r) { if (r.ok) { page.note = "Your settings are as they were"; page.look(); } else page.error = r.error; }

    // ---- What
    Column {
        visible: page.view === "what" && !page.busy
        width: parent.width
        Head { text: "What to back up"; bottomPadding: Theme.space2 }
        Repeater {
            model: page.view === "what" ? page.kinds : []
            delegate: PhoneSwitch { required property var modelData; width: page.width; label: modelData.name; checked: page.now.kinds.indexOf(modelData.id) >= 0; onToggled: page.set({ kinds: page.flip(page.now.kinds, modelData.id) }) }
        }
        Words { bottomPadding: Theme.space3; text: page.now.kinds.indexOf("secrets") >= 0 ? "Wi-Fi passwords, AI keys and sign-ins go along. Whoever has the backup and its passphrase can use them." : "Wi-Fi passwords, AI keys and sign-ins are left out." }
        Head { visible: page.now.kinds.indexOf("files") >= 0; text: "Which files"; bottomPadding: Theme.space2 }
        Repeater {
            model: page.view === "what" && page.now.kinds.indexOf("files") >= 0 ? page.now.all_folders : []
            delegate: PhoneSwitch { required property string modelData; width: page.width; label: modelData; checked: page.now.folders.indexOf(modelData) >= 0; onToggled: page.set({ folders: page.flip(page.now.folders, modelData) }) }
        }
    }

    // ---- Where
    Column {
        visible: page.view === "where" && !page.busy
        width: parent.width
        spacing: Theme.space2
        Head { text: "Where backups go" }
        Line { objectName: "backup-to-phone"; title: "This phone"; sub: "In Files, in Backups. Lost if the phone is lost"; on: page.now.to === "phone"; onPressed: page.set({ to: "phone" }) }
        Repeater {
            model: page.view === "where" ? page.now.drives : []
            delegate: Line { required property var modelData; title: modelData.called; sub: "Memory stick or card"; on: page.now.to === "drive" && page.now.place === modelData.place; onPressed: page.set({ to: "drive", place: modelData.place, called: modelData.called }) }
        }
        Repeater {
            model: page.view === "where" && page.computers !== null ? page.computers : []
            delegate: Line { required property var modelData; title: modelData.called; sub: "Your computer, over Tailscale. It lands in its Downloads"; on: page.now.to === "computer" && page.now.place === modelData.place; onPressed: page.set({ to: "computer", place: modelData.place, called: modelData.called }) }
        }
        Words { text: page.now.drives.length === 0 ? "Plug in a memory stick and open it in Files, and it is offered here too." : "" ; visible: text !== "" }
        Words { text: page.computers !== null && page.computers.length === 0 ? "None of your computers is on Tailscale now." : ""; visible: text !== "" }
    }

    // ---- What is in a backup, and what of it to put back
    Column {
        visible: page.view === "open" && page.inside !== null && !page.busy
        width: parent.width
        Head { text: page.inside === null ? "" : "Made " + page.day(page.inside.made) }
        Words { bottomPadding: Theme.space3; text: page.inside === null ? "" : page.inside["this"] ? "On this phone" : page.inside.phone !== "" ? "On another phone: " + page.inside.phone : "On another phone" }
        Repeater {
            model: page.inside === null ? [] : page.inside.kinds
            delegate: PhoneSwitch {
                required property var modelData
                readonly property var kind: page.kinds.find(k => k.id === modelData.id) || { name: modelData.id }
                width: page.width
                label: kind.name + " (" + (modelData.id === "settings" || modelData.id === "home" || modelData.id === "words" ? page.size(modelData.size) : modelData.count) + ")"
                checked: page.wanted.indexOf(modelData.id) >= 0
                onToggled: page.wanted = page.flip(page.wanted, modelData.id)
            }
        }
        Words { topPadding: Theme.space2; bottomPadding: Theme.space3; text: "Everything is added to what is here. Nothing of yours is written over: a file that has changed since gets \u201cfrom backup\u201d in its name. Settings and the home screen are replaced, and that can be undone. The phone locks once to use them." }
        ObButton { semanticId: "backup-put"; enabled_: page.wanted.length > 0; width: parent.width; kind: "primary"; text: "Put these back"; onClicked: { page.error = ""; line.ask({ cmd: "put", path: page.file, pass: page.pass, kinds: page.wanted }, page.heardStart); } }
    }
}
