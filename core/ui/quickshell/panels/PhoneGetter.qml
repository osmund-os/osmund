import Quickshell
import Quickshell.Io
import QtQuick

// Installs and removes what the menu offers, one at a time, by way of /usr/lib/osmund/apps. It lives in the session, so an
// install goes on when its page is closed. Nothing starts here by itself: someone tapped Install, or ticked it in setup.
Item {
    id: getter
    visible: false
    property string helper: "/usr/lib/osmund/apps"
    property var known: ({})           // by id: { how, in, file, run }
    property var sizes: ({})           // by id: what `apps look` said
    property var job: null             // { id, name, what: "get" | "drop", at, part, stop, stopping }
    property var queue: []             // { id, name, what }
    property var ended: ({})           // by id: how the last try went, if it went wrong
    signal finished(string id, string name, string what, var reply)

    function isHere(id) { return !!getter.known[id] && getter.known[id].in === true; }
    function isBusy(id) { return (!!getter.job && getter.job.id === id) || getter.queue.some(q => q.id === id); }
    function refresh() { if (!listProc.running) listProc.running = true; }
    property string lookFor: ""
    function look(id) {
        if (getter.sizes[id] && getter.sizes[id].ok === true) return;
        getter.lookFor = id;
        if (!lookProc.running) getter.lookNow();
    }
    function lookNow() {
        if (getter.lookFor === "") return;
        lookProc.about = getter.lookFor;
        getter.lookFor = "";
        lookProc.command = [getter.helper, "look", lookProc.about];
        lookProc.running = true;
    }
    function put(what, id, name) {
        if (getter.isBusy(id)) return;
        const e = Object.assign({}, getter.ended);
        delete e[id];
        getter.ended = e;
        getter.queue = getter.queue.concat([{ id: id, name: name, what: what }]);
        getter.next();
    }
    function get(id, name) { getter.put("get", id, name); }
    function drop(id, name) { getter.put("drop", id, name); }
    function stop(id) {
        if (getter.job && getter.job.id === id) {
            getter.job = Object.assign({}, getter.job, { stopping: true });
            Quickshell.execDetached([getter.helper, "stop"]);
        } else getter.queue = getter.queue.filter(q => q.id !== id);
    }
    function next() {
        if (getter.job || getter.queue.length === 0) return;
        const q = getter.queue[0];
        getter.queue = getter.queue.slice(1);
        getter.job = { id: q.id, name: q.name, what: q.what, at: "start", part: -1, stop: false, stopping: false };
        workProc.reply = null;
        workProc.command = [getter.helper, q.what, q.id];
        workProc.running = true;
    }

    Process {
        id: listProc
        command: [getter.helper, "list"]
        stdout: StdioCollector { id: listOut }
        onExited: (code, status) => {
            try { const n = {}; for (const a of JSON.parse(listOut.text).apps) n[a.id] = a; getter.known = n; } catch (e) {}
        }
    }
    Process {
        id: lookProc
        property string about: ""
        stdout: StdioCollector { id: lookOut }
        onExited: (code, status) => {
            let r = { ok: false, why: "Its size could not be read" };
            try { r = JSON.parse(lookOut.text); } catch (e) {}
            const n = Object.assign({}, getter.sizes);
            n[lookProc.about] = r;
            getter.sizes = n;
            getter.lookNow();
        }
    }
    Process {
        id: workProc
        property var reply: null
        stdout: SplitParser {
            onRead: line => {
                let r = null;
                try { r = JSON.parse(line); } catch (e) { return; }
                if (r.ok !== undefined) workProc.reply = r;
                else if (getter.job && r.at) getter.job = Object.assign({}, getter.job, { at: r.at, part: r.part === undefined ? -1 : r.part, stop: r.stop === true });
            }
        }
        onExited: (code, status) => endTimer.restart()
    }
    // The last line can come just after the end
    Timer {
        id: endTimer
        interval: 60
        onTriggered: {
            const j = getter.job, r = workProc.reply || { ok: false, wrong: "other", why: "The part that installs isn't running" };
            if (!j) return;
            if (r.ok !== true && r.wrong !== "stopped") { const e = Object.assign({}, getter.ended); e[j.id] = r; getter.ended = e; }
            getter.job = null;
            getter.refresh();
            getter.finished(j.id, j.name, j.what, r);
            getter.next();
        }
    }
}
