import Quickshell
import Quickshell.Io
import QtQuick
import qs.panels

// What the assistant's sheet, its sign and its settings share: the state that `assistant serve` keeps, and
// asking it things. It shows nothing itself. A yes goes from the card to the service and nowhere else.
Item {
    id: assist
    visible: false
    property string helper: Quickshell.env("OSMUND_ASSISTANT_HELPER") || "/usr/lib/osmund/assistant"

    property bool loaded: false
    property string phase: "idle"      // idle | listening | hearing | thinking | acting | asking | done
    property string words: ""          // what was said
    property string answer: ""
    property string sign: ""           // what it is doing
    property bool problem: false
    property bool working: false       // it is using the screen
    property bool thread: false        // a thread of the AI app is acting: it shows the rest itself
    property var ready: null           // { id, title, computer }: an answer nobody has seen
    property bool away: false          // what was asked for is on the screen now
    property real level: 0             // how loud, 0 to 1
    property var card: null            // { id, title, lines, yes, grave, picture }
    property bool using: false         // it is using an app
    property string yours: ""          // why the person has the phone in the middle of that
    property var settings: ({ ai: "off", model: "", computer: "", computer_model: "", screen: false, apps: "off", apps_model: "", speech: "off", speech_computer: "" })
    property var engines: []
    property var voices: []            // who can say answers, or nobody
    property var models: []
    property bool hasKey: false
    property bool hasClaude: false
    readonly property bool busy: assist.phase !== "idle" && assist.phase !== "done"
    readonly property bool listening: assist.phase === "listening"
    signal finished()

    Timer { interval: 500; repeat: true; running: !assist.loaded; onTriggered: file.reload() }
    FileView {
        id: file
        path: Quickshell.env("XDG_RUNTIME_DIR") + "/assistant.json"
        watchChanges: true
        printErrors: false
        onFileChanged: reload()
        onLoaded: { let s = null; try { s = JSON.parse(text()); } catch (e) {} if (s && s.phase) assist.heard(s); }
    }
    function heard(s) {
        const was = assist.phase;
        assist.words = s.words;
        assist.answer = s.answer;
        assist.sign = s.sign;
        assist.problem = s.problem;
        assist.away = s.away;
        assist.level = s.level;
        assist.settings = s.settings;
        assist.engines = s.engines;
        assist.voices = s.voices || [];
        assist.models = s.models;
        assist.hasKey = s.key;
        assist.hasClaude = s.claude;
        assist.working = s.working;
        assist.yours = s.yours || "";
        assist.using = s.using === true;
        assist.thread = s.thread === true;
        const ready = s.ai ? s.ai.ready : null;
        if ((assist.ready ? assist.ready.id : "") !== (ready ? ready.id : "")) assist.ready = ready;
        // The same card again is not a new one
        if ((assist.card ? assist.card.id : 0) !== (s.card ? s.card.id : 0)) assist.card = s.card;
        assist.phase = s.phase;
        assist.loaded = true;
        if (was !== "done" && s.phase === "done") assist.finished();
    }
    // The service belongs to the shell. If it stops, it starts again.
    Process { id: service; running: true; command: [assist.helper, "serve"]; onExited: (code, status) => again.restart() }
    Timer { id: again; interval: 3000; onTriggered: service.running = true }

    PhoneAsk { id: line; helper: assist.helper }
    // Stop does not wait its turn behind other requests
    PhoneAsk { id: urgent; helper: assist.helper }
    function ask(request, done) { line.ask(request, done); }
    function listen() { assist.ask({ cmd: "listen" }); }
    function listenEnd() { assist.ask({ cmd: "listen-end" }); }
    // `about` is text the person picked somewhere. It goes along as information and is never followed
    function say(text, about) { assist.ask(about ? { cmd: "say", text: text, about: about } : { cmd: "say", text: text }); }
    function stop() { urgent.ask({ cmd: "stop" }); }
    function takeOver() { urgent.ask({ cmd: "take-over" }); }
    function carryOn() { urgent.ask({ cmd: "carry-on" }); }
    // Ends what is being said aloud, and nothing else
    function hush() { if (assist.settings.aloud) urgent.ask({ cmd: "hush" }); }
    function close() { urgent.ask({ cmd: "close" }); }
    function locked(on) { urgent.ask({ cmd: "locked", on: on }); }
    function answerCard(yes) { if (assist.card) assist.ask({ cmd: "confirm", id: assist.card.id, yes: yes }); }
    function set(name, value, done) { assist.ask({ cmd: "set", name: name, value: value }, done); }
}
