import Quickshell
import Quickshell.Io
import QtQuick
import qs.panels

// What Phone, Messages, Contacts and the call screen share: the modem's state, the address book, and
// asking /usr/lib/osmund/telephony to do things. It shows nothing itself.
Item {
    id: comms
    visible: false
    property string helper: Quickshell.env("OSMUND_TELEPHONY_HELPER") || "/usr/lib/osmund/telephony"

    // From telephony.json, which `telephony watch` keeps true
    property var modem: ({ present: false, calls: false, texts: false, short: "", text: "Looking for the modem", signal: 0 })
    property var call: null
    property var waiting: null
    property var audio: ({ running: false, muted: false, can_mute: false, speaker: false, can_speaker: false, recording: false, can_record: false })
    property int unread: 0
    property int missed: 0

    property var contacts: []
    property var threads: []
    property var recents: []
    property bool loaded: false
    property bool textsKnown: false    // what the store has was read, so an empty list means there is none
    property bool callsKnown: false
    property string country: "GB"

    signal textArrived(string name)
    signal textsChanged()

    readonly property var emergency: ["999", "112", "101", "111"]
    // Said on every screen that needs the modem, when it can't do its job
    readonly property string callsProblem: comms.modem.calls ? "" : comms.modem.text
    readonly property string textsProblem: comms.modem.texts ? "" : comms.modem.text

    // ---- The state file
    property var rev: ({ calls: -1, texts: -1, contacts: -1 })
    property int arrivedId: -1
    FileView {
        path: Quickshell.env("XDG_RUNTIME_DIR") + "/telephony.json"
        watchChanges: true
        printErrors: false
        onFileChanged: reload()
        onLoaded: { let s = null; try { s = JSON.parse(text()); } catch (e) {} if (s && s.modem) comms.heard(s); }
    }
    function heard(s) {
        comms.modem = s.modem;
        comms.audio = s.audio;
        comms.waiting = s.waiting;
        comms.unread = s.unread;
        comms.missed = s.missed;
        const was = comms.call;
        comms.call = s.call;
        if (s.call && (!was || was.id !== s.call.id)) comms.callCame(s.call);
        else if (was && !s.call) comms.callWent(was, s.ended);
        const old = comms.rev;
        comms.rev = s.rev;
        if (s.rev.contacts !== old.contacts) comms.loadContacts();
        if (s.rev.texts !== old.texts) comms.loadThreads();
        if (s.rev.calls !== old.calls || s.rev.contacts !== old.contacts) comms.loadCalls();
        const id = s.arrived ? s.arrived.id : 0;
        if (comms.arrivedId >= 0 && id > comms.arrivedId) comms.textArrived(s.arrived.name);
        comms.arrivedId = id;
    }
    // The watcher belongs to the shell. If it stops, it starts again.
    Process { id: watcher; running: true; command: [comms.helper, "watch"]; onExited: (code, status) => watchAgain.restart() }
    Timer { id: watchAgain; interval: 3000; onTriggered: watcher.running = true }

    // ---- The store
    PhoneAsk { id: store; helper: comms.helper }
    function ask(request, done) { store.ask(request, done); }
    function loadContacts() { store.ask({ cmd: "contacts" }, r => { if (r.ok) { comms.contacts = r.contacts; comms.country = r.country; } comms.loaded = true; }); }
    function loadThreads() { store.ask({ cmd: "sms-list" }, r => { if (r.ok) { comms.threads = r.threads; comms.textsKnown = true; } comms.textsChanged(); }); }
    function loadCalls() { store.ask({ cmd: "calls" }, r => { if (r.ok) { comms.callsKnown = true; comms.recents = r.groups; } }); }
    // What is stored shows with or without a modem
    Component.onCompleted: { comms.loadContacts(); comms.loadThreads(); comms.loadCalls(); }

    function contact(id) { return comms.contacts.find(c => c.id === id) || null; }

    // ---- Calls. Dialling and DTMF each have a line of their own, so End and keypad tones never wait behind other controls.
    PhoneAsk { id: dialLine; helper: comms.helper }
    PhoneAsk { id: callLine; helper: comms.helper }
    PhoneAsk { id: dtmfLine; helper: comms.helper }
    property var pending: null         // the call just asked for, until the modem shows it
    property bool ended_: false        // End was pressed before the modem showed the call
    property var over: null            // the call that just ended, for a moment
    property string failure: ""
    property bool hidden: false        // the call goes on behind other screens
    property string callNote: ""       // why a control did not work

    readonly property var front: comms.call || comms.pending || comms.over
    readonly property string phase: comms.call ? (comms.call.ringing ? "incoming" : comms.call.state === "active" ? "active" : comms.call.state === "held" ? "held" : "dialling")
        : comms.failure !== "" ? "failed" : comms.pending ? "dialling" : comms.over ? "ended" : ""

    function dial(number, name) {
        const n = String(number).trim();
        if (n === "" || comms.call || dialLine.busy) return;
        comms.over = null;
        comms.failure = "";
        comms.callNote = "";
        comms.hidden = false;
        comms.ended_ = false;
        comms.pending = { name: name || n, number: name ? n : "", dialled: n };
        dialLine.ask({ cmd: "dial", number: n }, r => {
            if (!r.ok && comms.pending) comms.failure = r.error;
            if (!r.ok && !comms.pending) comms.ended_ = false;
        });
    }
    function callCame(c) {
        comms.pending = null;
        comms.over = null;
        comms.failure = "";
        comms.callNote = "";
        comms.hidden = false;
        if (comms.ended_ && !c.incoming) comms.end();
        comms.ended_ = false;
    }
    function callWent(was, ended) {
        // A call that came and went unanswered needs no goodbye
        if (was.incoming && !was.answered) { comms.hidden = false; return; }
        const failed = ended && ended.id === was.id && ended.failed && !was.answered;
        comms.over = { name: was.name, number: was.number, words: failed ? "The call did not go through" : "Call ended",
                       seconds: was.answered && ended ? Math.max(0, ended.at - was.answered) : 0 };
        overTimer.restart();
    }
    Timer { id: overTimer; interval: 1800; onTriggered: { comms.over = null; comms.hidden = false; } }
    function end() {
        if (comms.call) { callLine.ask({ cmd: "hangup", id: comms.call.id }, comms.noted); return; }
        if (comms.pending && comms.failure === "") comms.ended_ = true;
        dialLine.drop();
        comms.dismiss();
    }
    function dismiss() { comms.pending = null; comms.failure = ""; comms.over = null; comms.hidden = false; }
    function noted(r) { comms.callNote = r.ok ? "" : r.error; }
    function answer() { if (comms.call) callLine.ask({ cmd: "accept", id: comms.call.id }, comms.noted); }
    function decline(id) { callLine.ask({ cmd: "hangup", id: id }, comms.noted); }
    function silence() { callLine.ask({ cmd: "silence" }); }
    function tones(keys) { dtmfLine.ask({ cmd: "dtmf", id: comms.call ? comms.call.id : "", keys: keys }, comms.noted); }
    function mute(on) { callLine.ask({ cmd: "mute", value: on ? "on" : "off" }, comms.noted); }
    function speaker(on) { callLine.ask({ cmd: "speaker", value: on ? "on" : "off" }, comms.noted); }
    function record(on) { callLine.ask({ cmd: "record", value: on ? "on" : "off" }, comms.noted); }

    // ---- Words for times
    property real now: Date.now()
    Timer { interval: 1000; repeat: true; running: comms.call !== null && comms.call.answered > 0; onTriggered: comms.now = Date.now() }
    readonly property string talkTime: comms.call && comms.call.answered ? comms.length(Math.max(0, Math.floor(comms.now / 1000) - comms.call.answered)) : ""
    function length(s) {
        const two = n => String(n).padStart(2, "0"), h = Math.floor(s / 3600), m = Math.floor(s / 60) % 60;
        return h > 0 ? h + ":" + two(m) + ":" + two(s % 60) : m + ":" + two(s % 60);
    }
    function dayStart(ms) { const d = new Date(ms); return ms - ((d.getHours() * 60 + d.getMinutes()) * 60 + d.getSeconds()) * 1000; }
    function day(at) {
        const ms = at * 1000, d = new Date(ms), today = comms.dayStart(Date.now());
        if (ms >= today) return "Today";
        if (ms >= today - 86400000) return "Yesterday";
        if (ms >= today - 6 * 86400000) return Qt.formatDate(d, "dddd");
        return Qt.formatDate(d, d.getFullYear() === new Date().getFullYear() ? "d MMM" : "d MMM yyyy");
    }
    function when(at) { const day = comms.day(at); return day === "Today" ? Qt.formatTime(new Date(at * 1000), "HH:mm") : day; }

    // Contacts that match what is typed: words of a name, part of a number, or part of an email
    function search(typed) {
        const words = String(typed).toLowerCase().split(" ").filter(w => w !== "");
        if (words.length === 0) return comms.contacts;
        const digits = String(typed).replace(/[^0-9]+/g, "");
        const number = digits.length > 2 && /^[0-9+() -]+$/.test(String(typed));
        return comms.contacts.filter(c => number ? c.find.indexOf(digits.replace(/^0+/, "")) >= 0 : words.every(w => c.find.indexOf(" " + w) >= 0));
    }
    // Contacts whose number starts with what is on the keypad, or whose name its letters spell
    function onKeypad(typed) {
        const digits = String(typed).replace(/[^0-9+]+/g, "");
        if (digits.length < 2) return [];
        const out = [];
        for (let i = 0; i < comms.contacts.length && out.length < 3; i++) {
            const c = comms.contacts[i];
            if (c.numbers.length === 0) continue;
            const by = c.numbers.find(n => c.find.indexOf(" " + digits) >= 0 && (n.key.indexOf(digits) === 0 || n.show.replace(/ /g, "").indexOf(digits) === 0));
            if (by || c.pad.indexOf(" " + digits) >= 0) out.push({ contact: c, number: by || c.numbers[0] });
        }
        return out;
    }
}
