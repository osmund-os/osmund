import Quickshell.Io
import QtQuick
import QtQuick.Layouts
import qs.controls
import qs.theme

// What goes along with the next message in AI threads: pictures, files and selected text. Only names are
// kept here; `obuntu-ai threads` reads, checks and copies them when the message is sent.
Flow {
    id: att
    property var items: []              // {kind: "file" | "text", name, value}
    signal trouble(string words)
    spacing: 6

    function args() {
        let a = [];
        for (const i of att.items) a = a.concat([i.kind === "text" ? "--selection" : "--attach", i.value]);
        return a;
    }
    function clear() { att.items = []; }
    function add(kind, value) {
        if (!value) return;
        if (att.items.length >= 10) { att.trouble("10 attachments on a message at most."); return; }
        if (att.items.some(i => i.kind === kind && i.value === value)) return;
        const name = kind === "text" ? "“" + value.trim().replace(/\s+/g, " ").slice(0, 24) + "…”" : value.split("/").pop();
        att.items = att.items.concat([{ kind: kind, name: name, value: value }]);
    }
    /// Files dropped on the message box.
    function addUrls(urls) {
        for (const u of urls || []) if (/^file:\/\//.test(String(u))) att.add("file", decodeURIComponent(String(u).slice(7)));
    }

    function pick() { pickProc.running = true; }
    function takeSelection() { selection.running = true; }

    Process {
        id: pickProc
        command: ["zenity", "--file-selection", "--multiple", "--separator=\n", "--title=Attach pictures or files"]
        stdout: StdioCollector { onStreamFinished: { for (const f of this.text.split("\n")) att.add("file", f); } }
    }
    Process {
        id: selection
        command: ["wl-paste", "--primary", "--no-newline", "--type", "text"]
        stdout: StdioCollector { id: selected }
        onExited: code => {
            const t = code === 0 ? String(selected.text || "") : "";
            if (!t.trim()) att.trouble("Select some text in any window first.");
            else if (t.length > 65536) att.trouble("That is a lot of text: attach it as a file.");
            else att.add("text", t);
        }
    }

    ObButton { kind: "ghost"; icon: "󰁦"; text: "Attach"; implicitHeight: 28; description: "Pictures, PDF or text files"; onClicked: att.pick() }
    ObButton { kind: "ghost"; icon: "󰒅"; text: "Selected text"; implicitHeight: 28; description: "Add what is selected in any window"; onClicked: att.takeSelection() }
    Repeater {
        model: att.items
        delegate: ObButton {
            required property var modelData
            required property int index
            kind: "secondary"; implicitHeight: 28
            icon: modelData.kind === "text" ? "󰒅" : "󰈔"
            text: modelData.name + "  ✕"
            accessibleName: "Remove attachment " + modelData.name
            onClicked: att.items = att.items.filter((x, i) => i !== index)
        }
    }
}
