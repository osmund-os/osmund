import Quickshell.Io
import QtQuick

// Asks /usr/lib/osmund/telephony one thing at a time. Requests go in on stdin, so numbers and message
// text are never in the process list.
Item {
    id: line
    property string helper: ""
    property var queue: []
    property int patience: 0           // after so many seconds without an answer it counts as none. 0 waits
    readonly property bool busy: line.queue.length > 0

    // `done` gets the reply: { ok: true, ... } or { ok: false, error: "words to show" }, and the request again.
    // Our engine forgets the variables around a function that runs later, so what it needs comes with the request
    function ask(request, done) {
        line.queue = line.queue.concat([{ request: request, done: done || null }]);
        if (line.queue.length === 1) line.next();
    }
    function next() {
        if (line.queue.length === 0) return;
        proc.stdinText = JSON.stringify(line.queue[0].request) + "\n";
        proc.running = true;
    }
    // Gives up on what is being asked. A dial that is withdrawn like this never rings.
    function drop() {
        line.queue = [];
        proc.running = false;
    }

    Timer { interval: line.patience * 1000; running: line.patience > 0 && proc.running; onTriggered: proc.running = false }
    Process {
        id: proc
        property string stdinText: ""
        command: [line.helper, "ask"]
        stdout: StdioCollector { id: out }
        onExited: (code, status) => {
            proc.stdinText = "";
            if (line.queue.length === 0) return;
            const was = line.queue[0];
            let reply = { ok: false, error: "The phone did not answer" };
            try { reply = JSON.parse(out.text); } catch (e) {}
            line.queue = line.queue.slice(1);
            if (was.done) was.done(reply, was.request);
            if (line.queue.length > 0 && !proc.running) line.next();
        }
    }
}
