import Quickshell
import Quickshell.Io
import QtQuick
import qs.controls
import qs.theme

// Settings, Updates. /usr/lib/osmund/updates does the work as root and says how far it is in updates.json; this page
// only asks. Nothing is installed without a press here, or the choice to do it at night.
Column {
    id: page
    signal fileRequested()             // an update from a file: somebody has to choose it
    property var now: ({ version: { number: 0, name: "", notes: [] }, back: null, waiting: null, how: "ask", looked: 0, updated: 0, busy: null, failed: null, kept: [], restart: false, note: "", wrong: false, keys: 1 })
    property bool known: false
    property string error: ""
    property var waits: []             // reasons not to do it now
    property string doing: ""          // what they are about: install or back
    property bool sureBack: false
    readonly property bool busy: page.now.busy !== null && page.now.busy !== undefined
    readonly property var next: page.now.waiting || null
    spacing: Theme.space3

    PhoneAsk { id: line; helper: Quickshell.env("OSMUND_UPDATES_HELPER") || "/usr/lib/osmund/updates" }
    FileView {
        id: told
        path: "/run/osmund/updates.json"
        watchChanges: true
        printErrors: false
        onFileChanged: reload()
        onLoaded: page.hear(text())
    }
    function hear(text) { try { const v = JSON.parse(text); if (v && v.version) { page.now = v; page.known = true; } } catch (e) {} }
    function look() { line.ask({ cmd: "state" }, page.heardState); }
    function heardState(r) { if (r.ok) { page.now = r; page.known = true; page.error = ""; } else page.error = r.error; }
    onVisibleChanged: { page.waits = []; page.sureBack = false; page.error = ""; if (page.visible) page.look(); }

    // `anyway` are the reasons that were read and set aside
    function start(what, anyway) {
        page.error = "";
        page.waits = [];
        page.sureBack = false;
        page.doing = what;
        line.ask({ cmd: what, anyway: anyway, older: page.next !== null && page.next.older === true }, page.heard);
    }
    function heard(r) {
        if (r.wait) page.waits = r.wait;
        else if (!r.ok) page.error = r.error;
        page.look();
    }
    function ask(what) { page.error = ""; line.ask(what, page.heard); }
    /** A file somebody chose. */
    function take(path) { page.ask({ cmd: "file", path: path }); }

    function size(n) { return n < 1e6 ? Math.max(1, Math.round(n / 1000)) + " kB" : n < 1e9 ? Math.round(n / 1e6) + " MB" : (n / 1e9).toFixed(1) + " GB"; }
    function day(s) { return Qt.formatDateTime(new Date(s * 1000), "d MMMM yyyy, HH:mm"); }
    readonly property var words: ({ search: "Looking for an update", get: "Downloading", check: "Checking who made it, and that it arrived whole", unpack: "Unpacking", "try": "Trying the new version where nobody sees it", "switch": "Putting it in place", look: "Checking the screen, touch, phone network and internet", back: "Going back to the version before" })

    component Words: Text { width: parent ? parent.width : 0; wrapMode: Text.WordWrap; textFormat: Text.PlainText; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd }
    component Head: Text { width: parent ? parent.width : 0; wrapMode: Text.WordWrap; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textLg; font.weight: Font.DemiBold }

    PhoneCard {
        Head { text: page.now.version.name === "" || page.now.version.number === 0 ? "OSmund Mobile" : "OSmund Mobile " + page.now.version.name }
        Words { text: page.now.version.number === 0 ? "This phone was set up by hand and has had no update yet." : page.now.updated > 0 ? "Updated " + page.day(page.now.updated) : "" ; visible: text !== "" }
        Repeater {
            model: page.now.version.number === 0 ? [] : page.now.version.notes
            delegate: Words { required property string modelData; text: "\u2022 " + modelData }
        }
        Words { visible: page.now.note !== "" && !page.busy; text: page.now.note; color: page.now.wrong ? Theme.redText : Theme.c.fg }
        Words { visible: page.error !== ""; text: page.error; color: Theme.redText }
    }

    // ---- At work
    PhoneCard {
        visible: page.busy
        PhoneProgress { words: page.busy ? page.words[page.now.busy.at] || "Working" : ""; part: page.busy && ["get", "unpack"].indexOf(page.now.busy.at) >= 0 ? page.now.busy.part : -1 }
        ObButton { visible: page.busy && page.now.busy.at === "get"; semanticId: "updates-stop"; width: parent.width; text: "Stop"; onClicked: page.ask({ cmd: "stop" }) }
        Words { visible: page.busy && ["try", "switch", "look"].indexOf(page.now.busy.at) >= 0; text: "The phone locks once when the new screens take over. Apps stay open. If something doesn't work, the version before comes back by itself." }
    }

    // ---- Not now, and why
    PhoneCard {
        visible: page.waits.length > 0 && !page.busy
        strong: true
        Head { text: "This is not a good moment" }
        Repeater { model: page.waits; delegate: Words { required property var modelData; text: "\u2022 " + modelData.words; color: Theme.c.fg } }
        ObButton { semanticId: "updates-later"; width: parent.width; kind: "primary"; text: "Later"; onClicked: page.waits = [] }
        ObButton { semanticId: "updates-anyway"; width: parent.width; text: "Do it anyway"; onClicked: page.start(page.doing, page.waits.map(w => w.id)) }
    }

    // ---- What could be installed
    PhoneCard {
        visible: page.next !== null && !page.busy && page.waits.length === 0
        strong: true
        Head { text: page.next === null ? "" : (page.next.older ? "Older version " : "Version ") + page.next.name }
        Repeater { model: page.next === null ? [] : page.next.notes; delegate: Words { required property string modelData; text: "\u2022 " + modelData; color: Theme.c.fg } }
        Words { visible: page.next !== null && page.next.older; text: "This goes back in time. Faults that were put right since then come back." }
        Words { text: page.next === null ? "" : page.next.ready ? "It is on the phone, signed by OSmund and whole." : "Download: " + page.size(page.next.size) + "." }
        ObButton { semanticId: "updates-install"; width: parent.width; kind: page.next !== null && page.next.older ? "danger" : "primary"; text: page.next === null ? "" : page.next.older ? "Install the older version" : page.next.ready ? "Install" : "Download and install"; onClicked: page.start("install", []) }
        ObButton { visible: page.next !== null && page.next.file; semanticId: "updates-forget"; width: parent.width; text: "Don't install it"; onClicked: page.ask({ cmd: "forget" }) }
    }
    PhoneCard {
        visible: page.now.restart && !page.busy
        strong: true
        Head { text: "Part of it starts after a restart" }
        Words { text: "Everything else works already. Restart the phone when it suits you. If it doesn't start well, the version before comes back." }
        ObButton { semanticId: "updates-restart"; width: parent.width; kind: "primary"; text: "Restart now"; onClicked: Quickshell.execDetached(["systemctl", "reboot"]) }
    }

    ObButton { visible: !page.busy && page.now.keys > 0; semanticId: "updates-look"; width: parent.width; kind: page.next === null ? "primary" : "secondary"; text: "Look for an update"; onClicked: page.ask({ cmd: "look" }) }
    Words { visible: page.now.looked > 0 && page.now.keys > 0; text: (page.next === null ? "Nothing newer. " : "") + "Last looked " + page.day(page.now.looked) + "." }
    Words { visible: page.known && page.now.keys === 0; text: "Updates can't be checked on this phone yet: OSmund's key is not on it. Until it is, nothing is installed, from the internet or from a file." }

    Head { text: "When there is one" }
    PhoneChoice { width: page.width; name: "Updates"; options: [{ id: "ask", name: "Ask me" }, { id: "night", name: "At night" }, { id: "off", name: "Don't look" }]; chosen: page.now.how; onPicked: id => page.ask({ cmd: "how", how: id }) }
    Words { text: page.now.how === "night" ? "Between 1 and 5, on Wi-Fi, while the phone charges with its screen off. Never with an app open that would close, or an alarm within ten minutes." : page.now.how === "off" ? "The phone doesn't look by itself. You can still look here." : "The phone looks once a day on Wi-Fi, and waits for you." }

    ObButton { visible: !page.busy; semanticId: "updates-file"; width: parent.width; text: "Install from a file"; onClicked: page.fileRequested() }
    Words { text: "A file from a memory stick or another computer is checked in the same way. No internet is needed." }

    ObButton { visible: page.now.back !== null && page.now.back !== undefined && !page.busy && !page.sureBack; semanticId: "updates-back"; width: parent.width; text: !page.now.back ? "" : page.now.back.number === 0 ? "Go back to how it was before" : "Go back to " + page.now.back.name; onClicked: page.sureBack = true }
    PhoneCard {
        visible: page.sureBack && !page.busy
        strong: true
        Head { text: "Go back?" }
        Words { text: "Your own things stay. The version you leave is not installed again by itself." }
        ObButton { semanticId: "updates-back-no"; width: parent.width; kind: "primary"; text: "Stay on this version"; onClicked: page.sureBack = false }
        ObButton { semanticId: "updates-back-yes"; width: parent.width; text: "Go back"; onClicked: page.start("back", []) }
    }
    Words { visible: page.now.kept.length > 0; text: "You changed " + (page.now.kept.length === 1 ? "this settings file" : "these settings files") + ", so updates leave " + (page.now.kept.length === 1 ? "it" : "them") + " alone: " + page.now.kept.map(k => "/" + k).join(", ") + "." }
}
