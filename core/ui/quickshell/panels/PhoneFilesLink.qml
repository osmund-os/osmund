import Quickshell
import Quickshell.Io
import QtQuick
import qs.panels

// Files' way to its service, /usr/lib/osmund/files, which has Flea's engine behind it. Requests go in on
// stdin, so no file name is ever in the process list. What happens comes back as events, when it happens.
Item {
    id: link
    visible: false
    property string helper: Quickshell.env("OSMUND_FILES_HELPER") || "/usr/lib/osmund/files"
    property string page: "files"      // small letters: each page has a service of its own
    signal said(var event)
    signal ended()

    PhoneAsk { id: line; helper: link.helper }
    // The service leaves by itself when nobody needs it, and comes back when asked
    function ask(request) {
        if (!service.running) service.running = true;
        line.ask(Object.assign({ to: link.page }, request));
    }
    Process {
        id: service
        command: [link.helper, "serve", link.page]
        stdout: SplitParser { onRead: text => { let e = null; try { e = JSON.parse(text); } catch (err) {} if (e) link.said(e); } }
        onExited: (code, status) => link.ended()
    }
}
