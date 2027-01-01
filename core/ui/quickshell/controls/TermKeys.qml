import QtQuick

// The keys a terminal gets over the letters: what they are called, what each does, and the usual sets. The keyboard
// and Settings share it.
Item {
    visible: false
    readonly property int most: 11         // in a row
    readonly property var usual: ({
        terminal_keys: [["Esc", "Tab", "S-Tab", "Ctrl", "Alt", "clipboard", "left", "down", "up", "right"], ["/", "|", "-", "~", "_", "`", "$", "&", "*", ">", "="]],
        claude_keys: [["Esc", "Esc Esc", "Mode", "^C", "^R", "^O", "newline", "clipboard"], ["Tab", "Ctrl", "Alt", "/", "@", "#", "!", "left", "down", "up", "right"]]
    })
    readonly property var all: ["Esc", "Esc Esc", "Tab", "S-Tab", "Mode", "Ctrl", "Alt", "newline", "clipboard", "left", "down", "up", "right", "Home", "End", "PgUp", "PgDn", "Del",
        "^A", "^B", "^C", "^D", "^E", "^G", "^K", "^L", "^O", "^R", "^S", "^T", "^U", "^W", "^X", "^Z",
        "/", "|", "-", "~", "_", "`", "$", "&", "*", ">", "<", "=", "+", "@", "#", "!", "?", "\\", "\"", "'", ";", ":", "%", "^", "(", ")", "[", "]", "{", "}",
        "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12"]
    readonly property var names: ({ "Mode": "Change mode, Shift and Tab", "S-Tab": "Shift and Tab", "^C": "Stop, Control and C", "^R": "Search earlier commands", "^O": "Show the details", newline: "New line", clipboard: "Paste", close: "Back to words",
        PgUp: "Page up", PgDn: "Page down", Del: "Delete forwards" })
    readonly property var pics: ({ left: "back", right: "next", up: "upward", down: "down", clipboard: "clipboard", close: "close" })
    function say(k) { return names[k] || (k.length === 2 && k.slice(0, 1) === "^" ? "Control and " + k.slice(1) : k); }
    function face(k) { return k === "newline" ? "Line" : k === "S-Tab" ? "\u21e7Tab" : k; }
    // What was chosen, if it is whole and known; the usual ones otherwise
    function rows(set, which) {
        const own = set ? set[which] : null;
        if (!own || own.length !== 2) return usual[which];
        return own.map(r => (r || []).filter(k => all.indexOf(k) >= 0).slice(0, most));
    }
}
