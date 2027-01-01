import Quickshell
import Quickshell.Io
import QtQuick
import qs.controls
import qs.panels
import "AndroidWords.js" as Words

// What every screen about Android apps shares: whether Android is here, what is being installed, what an app
// asks, and asking /usr/lib/osmund/android-apps to do things (docs/ANDROID-APPS-API.md). It shows nothing.
Item {
    id: droid
    visible: false
    property string helper: Quickshell.env("OSMUND_ANDROID_HELPER") || "/usr/lib/osmund/android-apps"

    // missing | off | starting | on | frozen | failed, or "none": this phone has nothing that looks after them
    property string system: ""
    property string systemText: ""
    readonly property bool here: ["", "none", "missing"].indexOf(droid.system) < 0
    property var jobs: []
    property var running: []
    property var badges: ({})          // new things by package, when the helper counts them
    property var question: null        // the newest one that has no answer yet
    signal said(string text)
    signal finished(var job)           // an install or the like ended, well or not
    signal changed()                   // apps came, went or changed
    signal arrived(string path, string name)

    PhoneAsk { id: line; helper: droid.helper; patience: 60 }
    PhoneAsk { id: answering; helper: droid.helper; patience: 30 }
    PhoneAsk { id: starting; helper: droid.helper; patience: 180 }
    // `done` gets the reply and the request. Names and paths go in on stdin, never in the process list
    function ask(request, done) { line.ask(request, done); }
    function look() {
        line.ask({ cmd: "status" }, r => {
            if (r.ok) droid.system = r.android.state;
            else if (!droid.known) droid.system = r.message || r.error === "not-yet" ? "missing" : "none";
            droid.systemText = r.ok ? Words.clean(r.android.message, 240) : "";
            droid.lost = !r.ok && !r.message;
        });
    }
    Component.onCompleted: droid.look()

    // ---- The file the helper keeps true
    property bool known: false
    property string lastText: ""
    property real beat: 0              // when it last changed
    property bool lost: false          // work was under way and nobody answers
    property var ended: ({})
    readonly property int stall: 20000
    FileView {
        id: file
        path: Quickshell.env("XDG_RUNTIME_DIR") + "/osmund-android.json"
        watchChanges: true
        printErrors: false
        onFileChanged: reload()
        onLoaded: droid.heard(text())
    }
    function heard(text) {
        if (text === droid.lastText) return;
        let s = null;
        try { s = JSON.parse(text); } catch (e) {}
        if (!s || !s.android) return;
        const first = !droid.known;
        droid.lastText = text;
        droid.known = true;
        droid.lost = false;
        droid.beat = Date.now();
        droid.system = s.android.state;
        droid.systemText = Words.clean(s.android.message, 240);
        droid.running = s.running || [];
        droid.badges = s.badges || {};
        droid.jobs = s.jobs || [];
        const over = Object.assign({}, droid.ended), now = [];
        for (const j of droid.jobs) {
            if (j.state === "working" || over[j.id]) continue;
            over[j.id] = true;
            if (!first) now.push(j);
        }
        droid.ended = over;
        droid.pickQuestion(s.questions || []);
        for (const j of now) droid.finished(j);
        if (now.length > 0) droid.changed();
        if (droid.opening && droid.system === "failed") droid.openingWrong = droid.systemText || "Android could not start.";
    }
    readonly property bool working: droid.jobs.some(j => j.state === "working")
    // A helper that dies part way changes nothing any more, so it is asked now and then whether it is there
    Timer {
        interval: 1500
        repeat: true
        running: droid.working || droid.opening !== null || droid.question !== null
        onTriggered: {
            file.reload();
            if (droid.working && !line.busy && Date.now() - droid.beat > droid.stall) { droid.beat = Date.now(); droid.look(); }
        }
    }
    function words(reply) { return Words.wrong(reply); }
    function ending(job) {
        const name = Words.nameOf(job), how = { install: " is installed", update: " is up to date", uninstall: " is uninstalled" }[job.what] || " is done";
        return job.state === "done" ? name + how : name + (job.what === "uninstall" ? " is still here. " : " was not installed. ") + Words.wrong(job);
    }
    function isRunning(pkg) { return droid.running.some(r => r.package === pkg); }

    // ---- Questions. Each is answered once
    property var answered: ({})
    property var asked: []
    function pickQuestion(all) {
        droid.asked = all;
        const left = all.filter(q => !droid.answered[q.id]), q = left.length > 0 ? left[left.length - 1] : null;
        // The same one again is no news: its buttons would go back to sleep
        if ((q ? q.id : "") !== (droid.question ? droid.question.id : "")) droid.question = q;
    }
    function answer(id, what) {
        const n = Object.assign({}, droid.answered);
        n[id] = true;
        droid.answered = n;
        answering.ask(Object.assign({ cmd: "answer", id: id }, what), (r, asked) => {
            if (r.ok) return;
            // Nothing was allowed. Too late is no fault of anyone
            if (r.error !== "not-found") droid.said(Words.wrong(r));
        });
        droid.pickQuestion(droid.asked);
    }

    // ---- Opening. The first app starts Android, which takes a while
    property var opening: null         // { id, package, name, icon, at }
    property string openingWrong: ""
    function open(app) {
        const pkg = String(app.id).slice(8);
        droid.openingWrong = "";
        droid.opening = { id: String(app.id), package: pkg, name: Words.nameOf(app), icon: app.icon || "", at: Date.now() };
        if (droid.system === "missing" || droid.system === "none") { droid.openingWrong = Words.MISSING; droid.look(); return; }
        starting.ask({ cmd: "start", package: pkg }, (r, asked) => { if (!r.ok && droid.opening && droid.opening.package === asked.package) droid.openingWrong = Words.wrong(r); });
    }
    function stopOpening() { droid.opening = null; droid.openingWrong = ""; }
    // True when the app that was waited for has its window
    function seen(openApps) {
        if (!droid.opening || !openApps.some(a => a.app === droid.opening.id)) return false;
        droid.stopOpening();
        return true;
    }

    // ---- App files that land in Downloads, from the browser or another device
    Process {
        id: arrivals
        running: true
        command: [Quickshell.env("OSMUND_FILES_HELPER") || "/usr/lib/osmund/files", "arrivals"]
        stdout: SplitParser { onRead: text => { let a = null; try { a = JSON.parse(text); } catch (e) {} if (a && a.path) droid.arrived(a.path, Words.clean(a.name, 40)); } }
        onExited: (code, status) => arrivalsAgain.restart()
    }
    Timer { id: arrivalsAgain; interval: 60000; onTriggered: arrivals.running = true }
}
