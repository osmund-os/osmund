import Quickshell
import Quickshell.Io
import QtQuick
import QtQuick.Layouts
import qs.controls
import qs.theme

// "AI Hub on your phone", in Phone companion: whether paired phones may use this computer's AI threads,
// and what each one may do. Behind it: osmund-hub-link (ai/docs/HUB-LINK.md), off by default, and off for
// each phone until it is switched on here. Pairing and removing stay with the phone companion.
ColumnLayout {
    id: hub
    required property bool shown
    property bool quantumOnly: false    // "Quantum-safe phones only" is on
    readonly property bool testing: Quickshell.env("OBUNTU_TESTING") === "1"
    Layout.fillWidth: true
    spacing: Theme.space2

    property var info: ({ enabled: false, companion: true, phones: [] })
    property bool installed: false
    property bool loaded: false
    property string open: ""            // the phone whose settings are unfolded
    property string note: ""
    property var log: null
    readonly property var levels: [
        { id: "read", label: "Read only", words: "Its AI threads can read the project and answer. They change nothing." },
        { id: "sandbox", label: "Own copy", words: "Its AI threads change a private copy. Your folder changes when someone presses Apply." }]

    function refresh() { if (!statusProc.running) statusProc.running = true; }
    onShownChanged: if (shown) { note = ""; log = null; refresh(); }

    Process {
        id: statusProc
        command: ["sh", "-c", "command -v osmund-hub-link >/dev/null || exit 3; exec osmund-hub-link status --json"]
        stdout: StdioCollector { id: statusOut }
        onExited: code => {
            hub.installed = code !== 3;
            hub.loaded = true;
            try { if (code === 0) hub.info = JSON.parse(statusOut.text); } catch (e) {}
        }
    }
    Process {
        id: actProc
        stderr: StdioCollector { id: actErr }
        onExited: code => {
            hub.note = code === 0 ? "" : (String(actErr.text || "").trim() || "That didn't work.");
            hub.refresh();
        }
    }
    function cmd(argv) {
        if (actProc.running) return;
        actProc.command = ["osmund-hub-link"].concat(argv);
        actProc.running = true;
    }
    Process {
        id: pickProc
        property string phone: ""
        command: ["zenity", "--file-selection", "--directory", "--title=Choose a project this phone may use"]
        stdout: StdioCollector { id: picked }
        onExited: code => { const f = String(picked.text || "").replace(/\n$/, ""); if (code === 0 && f) hub.cmd(["phone", pickProc.phone, "add", f]); }
    }
    Process {
        id: logProc
        command: ["osmund-hub-link", "log", "--json"]
        stdout: StdioCollector { onStreamFinished: { try { hub.log = JSON.parse(this.text); } catch (e) { hub.log = []; } } }
    }
    function logLine(r) {
        const d = new Date((r.ts | 0) * 1000);
        return Qt.formatDateTime(d, "d MMM HH:mm") + "  " + [r.op, r.thread, r.result === "ok" ? "" : "refused: " + String(r.result).replace(/_/g, " ")].filter(x => x).join("  ");
    }

    // qs ipc call phonehub act state|refresh|log x. Everything that changes something is for the offscreen smoke
    // test only (OBUNTU_TESTING=1): a permission is given here by a person, never by a program.
    IpcHandler {
        target: "phonehub"
        function act(op: string, arg: string): string {
            if (!hub.testing && op !== "state" && op !== "refresh" && op !== "log") return "no";
            if (op === "toggle") { hub.cmd([hub.info.enabled ? "off" : "on"]); return "ok"; }
            if (op === "open") { hub.open = arg; return "ok"; }
            if (op === "phone") { hub.cmd(["phone"].concat(arg.split(" "))); return "ok"; }
            if (op === "log") { logProc.running = true; return "ok"; }
            if (op === "refresh") { hub.refresh(); return "ok"; }
            return JSON.stringify({ installed: hub.installed, enabled: !!hub.info.enabled, phones: hub.info.phones, note: hub.note, log: (hub.log || []).length });
        }
    }

    component Words: Text {
        Layout.fillWidth: true
        wrapMode: Text.Wrap
        textFormat: Text.PlainText
        color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm
    }
    component Switch: RowLayout {
        id: sw
        property string label: ""
        property string words: ""
        property bool on: false
        property bool usable: true
        signal flipped()
        Layout.fillWidth: true
        spacing: 10
        ObToggle { label: sw.label; enabled: sw.usable && !actProc.running; checked: sw.on; onToggled: sw.flipped() }
        Words { text: sw.words }
    }

    ObSection { text: "AI Hub" }
    Switch {
        label: "AI Hub on your phone"
        usable: hub.installed
        on: !!hub.info.enabled
        words: !hub.loaded ? "" : !hub.installed ? "Not installed. Install the osmund-hub-link package to use this."
               : "Start and answer this computer's AI threads from your phone, over Tailscale only. They use your own plans."
        onFlipped: hub.cmd([on ? "off" : "on"])
    }
    Words { visible: hub.note !== ""; text: hub.note; color: Theme.redText; Accessible.role: Accessible.StaticText; Accessible.name: text }
    Words {
        visible: !!hub.info.enabled && hub.quantumOnly
        text: "A phone running OSmund can't be paired now, because “Quantum-safe phones only” is on and it can't do that yet. To pair one, turn that off first. Phones already paired keep working."
        color: Theme.yellowText
        Accessible.role: Accessible.StaticText; Accessible.name: text
    }
    Words { visible: !!hub.info.enabled && hub.info.phones.length === 0; text: "Pair a phone first." }

    Repeater {
        model: hub.info.enabled ? hub.info.phones : []
        delegate: ColumnLayout {
            id: phone
            required property var modelData
            readonly property bool unfolded: hub.open === modelData.id
            function set(what) { hub.cmd(["phone", phone.modelData.id].concat(what)); }
            Layout.fillWidth: true
            spacing: Theme.space2

            RowLayout {
                Layout.fillWidth: true
                spacing: 10
                ObToggle {
                    label: "AI Hub for " + phone.modelData.name
                    enabled: !actProc.running && (phone.modelData.on || phone.modelData.device !== "")
                    checked: phone.modelData.on
                    onToggled: { if (!checked) hub.open = phone.modelData.id; phone.set([checked ? "off" : "on"]); }
                }
                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 0
                    Words { text: phone.modelData.name; color: Theme.c.fg; font.pixelSize: Theme.textMd }
                    Words {
                        text: phone.modelData.device === "" ? "Say which Tailscale device it is first"
                              : !phone.modelData.on ? "Off for this phone"
                              : phone.modelData.projects.length === 0 && !phone.modelData.no_project ? "On, but it can't see any project yet"
                              : hub.levels.find(l => l.id === phone.modelData.level).label + ", " + phone.modelData.projects.length + (phone.modelData.projects.length === 1 ? " project" : " projects")
                    }
                }
                ObButton {
                    kind: "ghost"; implicitHeight: 28
                    text: phone.unfolded ? "Done" : "What it may do"
                    accessibleName: (phone.unfolded ? "Close settings of " : "What may this phone do: ") + phone.modelData.name
                    onClicked: hub.open = phone.unfolded ? "" : phone.modelData.id
                }
            }

            ColumnLayout {
                visible: phone.unfolded
                Layout.fillWidth: true
                Layout.leftMargin: Theme.space3
                spacing: Theme.space2

                RowLayout {
                    visible: phone.modelData.device === ""
                    Layout.fillWidth: true
                    ObField { id: device; implicitHeight: 32; fontSize: Theme.textSm; placeholder: "Its name in Tailscale, e.g. pixel"; input.onAccepted: phone.set(["device", text.trim()]) }
                    ObButton { kind: "secondary"; implicitHeight: 32; text: "Save"; enabled_: device.text.trim() !== ""; onClicked: phone.set(["device", device.text.trim()]) }
                }

                Words { text: "How far its threads may go"; color: Theme.c.fg }
                Flow {
                    Layout.fillWidth: true
                    spacing: 6
                    Repeater {
                        model: hub.levels
                        delegate: ObButton {
                            required property var modelData
                            readonly property bool on: phone.modelData.level === modelData.id
                            kind: on ? "primary" : "secondary"; implicitHeight: 28
                            text: modelData.label
                            accessibleName: modelData.label + (on ? ", chosen" : "")
                            description: modelData.words
                            onClicked: if (!on) phone.set(["level", modelData.id])
                        }
                    }
                }
                Words { text: hub.levels.find(l => l.id === phone.modelData.level).words }
                Words { text: "They run in a sandbox with that copy and the usual sites, and nothing else of yours. Claude and local models can do that; the other AIs stay at the computer." }

                Words { text: "Projects it may use"; color: Theme.c.fg }
                Repeater {
                    model: phone.modelData.projects
                    delegate: RowLayout {
                        required property string modelData
                        Layout.fillWidth: true
                        Words { text: modelData; elide: Text.ElideMiddle; wrapMode: Text.NoWrap }
                        ObButton { kind: "ghost"; implicitHeight: 26; text: "Remove"; accessibleName: "Remove project " + modelData; onClicked: phone.set(["drop", modelData]) }
                    }
                }
                ObButton {
                    kind: "secondary"; implicitHeight: 28; icon: "󰉋"; text: "Add a project"
                    onClicked: { pickProc.phone = phone.modelData.id; pickProc.running = true; }
                }

                Switch {
                    label: "Threads without a project"; on: phone.modelData.no_project
                    words: "Start threads without a project. Each works in a copy, and nothing is kept until you apply it."
                    onFlipped: phone.set(["no-project", on ? "off" : "on"])
                }
                Switch {
                    label: "Answer \"needs you\""; on: phone.modelData.answer
                    words: "Answer threads that wait for you: apply or throw away changes, and carry on."
                    onFlipped: phone.set(["answer", on ? "off" : "on"])
                }
            }
        }
    }

    ObButton {
        visible: !!hub.info.enabled && hub.info.phones.length > 0
        kind: "ghost"; implicitHeight: 28
        text: hub.log === null ? "What phones did" : "Hide what phones did"
        onClicked: { if (hub.log === null) logProc.running = true; else hub.log = null; }
    }
    Words { visible: hub.log !== null && hub.log.length === 0; text: "Nothing yet." }
    Repeater {
        model: (hub.log || []).slice(-12).reverse()
        delegate: Words { required property var modelData; text: (modelData.name ? modelData.name + "  " : "") + hub.logLine(modelData) }
    }
}
