import Quickshell.Io
import QtQuick
import QtQuick.Layouts
import qs.controls
import qs.theme

// Rules in AI threads: standing instructions in plain text, for everything, for a group or for a thread. Shows all
// that apply to the open thread, where each comes from, and edits the three you can change from here.
// Behind it: `obuntu-ai threads rules` (ai/docs/AI-THREADS-API.md, "Rules").
Rectangle {
    id: panel
    required property var thread        // the open thread, or {} in a new chat
    property string group: ""           // the group a new chat will be in
    readonly property string threadId: panel.thread.id || ""
    readonly property string groupName: panel.threadId ? (panel.thread.group || "") : panel.group
    readonly property var inherited: (panel.thread.rules || []).filter(r => r.scope === "thread" && r.target !== panel.threadId)
    readonly property var scopes: [
        { id: "global", label: "Everything", target: ["--global"] },
        ...(panel.groupName ? [{ id: "group", label: "Group: " + panel.groupName, target: ["--group=" + panel.groupName] }] : []),
        ...(panel.threadId ? [{ id: "thread", label: "This thread", target: [panel.threadId] }] : [])]
    property string scope: panel.threadId ? "thread" : "global"
    readonly property var now: panel.scopes.find(s => s.id === panel.scope) || panel.scopes[0]
    property string saved: ""
    property string note: ""
    signal changed()

    implicitHeight: col.implicitHeight + Theme.space3 * 2
    radius: Theme.radius
    color: Theme.c.surface
    border.width: 1
    border.color: Theme.c.border

    function read() { readProc.running = false; readProc.command = ["obuntu-ai", "threads", "rules", "--json"].concat(panel.now.target); readProc.running = true; }
    onVisibleChanged: if (visible) read()
    onScopeChanged: if (visible) read()
    onThreadIdChanged: { scope = threadId ? "thread" : "global"; if (visible) read(); }

    Process {
        id: readProc
        stdout: StdioCollector {
            onStreamFinished: {
                let rows = [];
                try { rows = JSON.parse(this.text); } catch (e) {}
                if (!Array.isArray(rows)) rows = [];
                const own = rows.find(r => r.scope === panel.now.id && (panel.now.id !== "thread" || r.target === panel.threadId));
                panel.saved = own ? own.text : "";
                edit.text = panel.saved;
                panel.note = "";
            }
        }
    }
    Process {
        id: saveProc
        property string words: ""
        stdinEnabled: true
        onStarted: { write(saveProc.words); stdinEnabled = false; }
        stdout: StdioCollector { id: saveOut }
        onExited: code => {
            stdinEnabled = true;
            let d = null;
            try { d = JSON.parse(saveOut.text); } catch (e) {}
            if (code === 0) { panel.saved = saveProc.words.trim(); panel.note = "Saved. It counts from the next message."; panel.changed(); }
            else panel.note = (d && d.error) || "Couldn't save that.";
        }
    }
    function write(words) { edit.text = words; }
    function save() {
        saveProc.words = edit.text;
        saveProc.command = ["obuntu-ai", "threads", "rules", "--json", "--set=-"].concat(panel.now.target);
        saveProc.running = true;
    }

    ColumnLayout {
        id: col
        anchors.left: parent.left; anchors.right: parent.right; anchors.top: parent.top
        anchors.margins: Theme.space3
        spacing: Theme.space2

        Text { text: "Rules"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold; Accessible.role: Accessible.Heading; Accessible.name: text }
        Text {
            Layout.fillWidth: true; wrapMode: Text.Wrap
            text: "Given to every AI with your messages. The project's own CLAUDE.md or AGENTS.md is used too and never changed; where they disagree, these win."
            color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm
        }
        Flow {
            Layout.fillWidth: true
            spacing: 6
            Repeater {
                model: panel.scopes
                delegate: ObButton {
                    required property var modelData
                    readonly property bool on: panel.now.id === modelData.id
                    readonly property bool has: (panel.thread.rules || []).some(r => r.scope === modelData.id && (r.scope !== "thread" || r.target === panel.threadId))
                    kind: on ? "primary" : "secondary"; implicitHeight: 28
                    text: modelData.label + (has ? "  •" : "")
                    accessibleName: "Rules for " + modelData.label + (has ? ", set" : "")
                    onClicked: panel.scope = modelData.id
                }
            }
        }
        Rectangle {
            Layout.fillWidth: true
            implicitHeight: Math.max(64, Math.min(180, edit.contentHeight + 16))
            radius: Theme.radiusMd
            color: Theme.c.bg
            border.width: edit.activeFocus ? Theme.focusWidth : 1
            border.color: edit.activeFocus ? Theme.c.accent : Theme.c.border
            Flickable {
                anchors.fill: parent; anchors.margins: 8
                contentHeight: edit.contentHeight
                clip: true
                boundsBehavior: Flickable.StopAtBounds
                TextEdit {
                    id: edit
                    width: parent.width
                    textFormat: TextEdit.PlainText
                    wrapMode: TextEdit.Wrap
                    color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textSm
                    selectionColor: Theme.alpha(Theme.c.accent, 0.35)
                    activeFocusOnTab: true
                    Accessible.role: Accessible.EditableText
                    Accessible.name: "Rules for " + panel.now.label
                    Text { visible: edit.text === ""; text: "None yet. For example: answer in plain UK English. Never push to main."; color: Theme.c.muted; font: edit.font; Accessible.ignored: true }
                }
            }
        }
        RowLayout {
            Layout.fillWidth: true
            Text { Layout.fillWidth: true; wrapMode: Text.Wrap; text: panel.note; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
            ObButton { kind: "primary"; implicitHeight: 28; text: "Save"; enabled_: edit.text.trim() !== panel.saved.trim() && !saveProc.running; onClicked: panel.save() }
        }
        Repeater {
            model: panel.inherited
            delegate: Text {
                required property var modelData
                Layout.fillWidth: true; wrapMode: Text.Wrap; textFormat: Text.PlainText
                text: "From the thread above: " + modelData.text
                color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm
            }
        }
    }
}
