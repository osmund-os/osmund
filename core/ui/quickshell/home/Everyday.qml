pragma Singleton
import Quickshell
import Quickshell.Io
import QtQuick
import qs.panels

// What the everyday apps and their widgets share: one way to /usr/lib/osmund/everyday, and news of what changed, so
// a widget shows what was just written. On a computer there is no such program, and widgets do without.
Singleton {
    id: days
    readonly property string helper: Quickshell.env("OSMUND_EVERYDAY_HELPER") || "/usr/lib/osmund/everyday"
    property bool there: false
    property bool awake: true          // the screen is on and the phone unlocked: someone can see it
    property int notes: 0              // counts the changes
    property int dates: 0
    signal noteMoved(string from, string to)
    // A note to keep. It is kept even if the page that wrote it is gone before the answer comes
    function keep(request, done) {
        line.ask(request, (r, asked) => {
            days.notes += 1;
            if (r.ok && asked.name !== "" && r.name !== asked.name && !r.apart) days.noteMoved(asked.name, r.name);
            try { done(r, asked); } catch (e) {}
        });
    }
    function ask(request, done) { line.ask(request, done); }
    // The clock is told of reminders two months ahead. Again now and then, so that it never runs out
    function remind() { if (days.there) line.ask({ app: "calendar", cmd: "remind" }, null); }
    onThereChanged: days.remind()
    Timer { interval: 6 * 3600 * 1000; repeat: true; running: days.there; onTriggered: days.remind() }
    PhoneAsk { id: line; helper: days.helper }
    FileView { path: days.helper; printErrors: false; onLoaded: days.there = true }
}
