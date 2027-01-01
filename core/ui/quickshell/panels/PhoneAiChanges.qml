import QtQuick
import qs.controls
import qs.theme

// What a thread on your computer changed: every file by its whole name, each opening to its lines. Apply stands after
// the last name, so all of them have gone by first, and it carries the id of exactly what is shown here. The words are
// whoever's wrote the files: plain lines of one width, cut to fit by osmund-assistant (changes.rs), and nothing else.
Item {
    id: page
    objectName: "ai-changes"
    Accessible.role: Accessible.Pane
    Accessible.name: "Changes"
    property var link: null            // PhoneAiLink
    property string thread: ""
    signal applyRequested(string id, int files, string project)
    signal discardRequested()
    signal closeRequested()
    visible: page.thread !== ""

    readonly property var now: page.link !== null && page.link.changes !== null && page.link.changes.thread === page.thread ? page.link.changes : ({ step: "loading", note: "", files: [], id: "", why: "", project: "", apply: false, discard: false })
    readonly property int letter: Theme.textSm
    readonly property int columns: Math.max(12, Math.floor((page.width - 70) / (page.letter * 0.6)))
    function open(thread) { page.file = -1; page.thread = thread; page.look(); }
    function look() { page.file = -1; names.contentY = 0; page.link.ask("changes", { id: page.thread, columns: page.columns }); }
    function close() { page.thread = ""; page.file = -1; page.link.ask("changes-close"); }
    function goBack() { if (page.thread === "") return false; if (page.file >= 0) page.file = -1; else page.closeRequested(); return true; }
    onColumnsChanged: if (page.thread !== "") again.restart()
    Timer { id: again; interval: 300; onTriggered: if (page.thread !== "") page.look() }

    Rectangle { anchors.fill: parent; color: Theme.c.bg }
    MouseArea { anchors.fill: parent }

    // ================= The files
    PhoneAiHead {
        id: bar
        visible: page.file < 0
        title: "Changes"
        sub: page.now.project !== "" ? page.now.project + " · " + page.count(page.now.files.length) : ""
        tools: page.now.step === "loading" || page.now.step === "doing" ? [] : [{ id: "look", name: "Look again", icon: "restart" }]
        onBack: page.closeRequested()
        onUsed: page.look()
    }
    function count(n) { return n === 1 ? "1 file" : n + " files"; }

    readonly property int nameH: 21
    // Each file and where it goes. Names are never cut short, so some are higher
    readonly property var placed: {
        const out = [];
        let y = 0;
        for (const f of page.now.files) {
            const h = 20 + (f.title.length + f.folder.length) * page.nameH + 24 + (f.runs || f.cant !== "" || f.odd ? 22 : 0);
            out.push({ f: f, at: y, high: h });
            y += h;
        }
        return out;
    }
    readonly property int tall: page.placed.length > 0 ? page.placed[page.placed.length - 1].at + page.placed[page.placed.length - 1].high : 0
    Flickable {
        id: names
        visible: page.file < 0
        y: bar.height
        width: parent.width
        height: parent.height - y
        contentHeight: top_.height + page.tall + end.height + 24
        clip: true
        Column {
            id: top_
            x: Theme.space4
            width: parent.width - 2 * x
            bottomPadding: told.visible || state_.visible ? 12 : 0
            Text {
                id: state_
                visible: text !== ""
                width: parent.width
                wrapMode: Text.WordWrap
                text: page.now.step === "loading" ? "Asking your computer…" : page.now.step === "busy" ? "The thread is still at work. Look again when it is done." : page.now.step === "ready" && page.now.files.length === 0 ? "Nothing is left to apply. Either nothing changed, or it was applied or discarded already." : ""
                color: Theme.c.muted
                font.family: Theme.font
                font.pixelSize: Theme.text
            }
            Rectangle {
                id: told
                visible: page.now.note !== "" && page.now.step !== "busy"
                width: parent.width
                height: toldText.height + 24
                radius: Theme.radiusLg
                color: Theme.c.surface
                border.width: 1
                border.color: page.now.step === "doing" ? Theme.c.border : Theme.c.yellow
                Text { id: toldText; x: 14; y: 12; width: parent.width - 28; wrapMode: Text.Wrap; text: page.now.note; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text }
            }
        }
        Item {
            y: top_.height
            width: names.width
            height: page.tall
            Repeater {
                model: page.placed
                delegate: Item {
                    id: row
                    required property var modelData
                    readonly property var f: modelData.f
                    visible: modelData.at + modelData.high > names.contentY - top_.height - 60 && modelData.at < names.contentY + names.height + 60
                    y: modelData.at
                    width: names.width
                    height: modelData.high
                    objectName: "ai-change-" + f.i
                    Accessible.role: Accessible.Button
                    Accessible.name: f.title.join("") + (f.folder.length > 0 ? ", in " + f.folder.join("") : "") + ", " + f.how + ", " + f.add + " lines added, " + f.del + " removed" + (f.runs ? ", can run something on your computer" : "")
                    Accessible.onPressAction: page.openFile(row.f.i)
                    Rectangle { anchors.fill: parent; color: ma.pressed ? Theme.alpha(Theme.c.accent, Theme.selectedAlpha) : "transparent" }
                    Rectangle { x: Theme.space4; anchors.bottom: parent.bottom; width: parent.width - 2 * x; height: 1; color: Theme.c.border }
                    Column {
                        x: Theme.space4
                        y: 10
                        width: parent.width - 2 * x
                        Repeater { model: row.f.title; delegate: Text { required property string modelData; height: page.nameH; text: modelData; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.mono; font.pixelSize: Theme.textMd; font.weight: Font.Bold } }
                        Repeater { model: row.f.folder; delegate: Text { required property string modelData; height: page.nameH; text: modelData; textFormat: Text.PlainText; color: Theme.c.muted; font.family: Theme.mono; font.pixelSize: Theme.textMd } }
                        Row {
                            height: 24
                            spacing: 10
                            Text { anchors.verticalCenter: parent.verticalCenter; text: row.f.how; textFormat: Text.PlainText; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
                            Text { anchors.verticalCenter: parent.verticalCenter; text: "+" + row.f.add; color: Theme.c.fg; font.family: Theme.mono; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
                            Text { anchors.verticalCenter: parent.verticalCenter; text: "−" + row.f.del; color: Theme.c.fg; font.family: Theme.mono; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
                        }
                        Text { visible: text !== ""; height: 22; text: row.f.runs ? "Can run something on your computer" : row.f.cant !== "" ? row.f.cant : row.f.odd ? "Its name has characters a screen hides" : ""; textFormat: Text.PlainText; color: Theme.redText; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
                    }
                    MouseArea { id: ma; anchors.fill: parent; onClicked: page.openFile(row.f.i) }
                }
            }
        }
        // After the last name
        Column {
            id: end
            x: Theme.space4
            y: top_.height + page.tall
            width: parent.width - 2 * x
            topPadding: 16
            spacing: Theme.space3
            Text { visible: page.now.why !== ""; width: parent.width; wrapMode: Text.Wrap; text: page.now.why; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text }
            Text { visible: page.now.apply; width: parent.width; wrapMode: Text.WordWrap; text: (page.now.files.length === 1 ? "That is the only changed file." : "Those are all " + page.now.files.length + " changed files.") + " Applying puts them in the project on your computer."; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd }
            Row {
                spacing: Theme.space2
                ObButton { visible: page.now.apply; semanticId: "ai-apply"; kind: "primary"; height: Theme.controlH; text: "Apply"; onClicked: page.applyRequested(page.now.id, page.now.files.length, page.now.project) }
                ObButton { visible: page.now.discard && (page.now.files.length > 0 || page.now.step === "cant"); semanticId: "ai-discard"; height: Theme.controlH; text: "Discard"; onClicked: page.discardRequested() }
                ObButton { visible: page.now.step === "busy" || page.now.step === "away" || page.now.step === "cant"; semanticId: "ai-look-again"; height: Theme.controlH; text: "Look again"; onClicked: page.look() }
            }
        }
    }

    // ================= One file
    property int file: -1
    property var lines: ({})           // by number, those that have come
    property int lineCount: 0
    property int come: 0               // one more for each part that came
    property int asked: -1
    property string fileTitle: ""
    property string fileCant: ""
    readonly property int lineH: 20
    readonly property int part: 300
    function openFile(i) { page.lines = ({}); page.lineCount = 0; page.asked = 0; page.fileTitle = ""; page.fileCant = ""; code.contentY = 0; page.file = i; page.link.ask("changes-file", { id: page.thread, file: i, columns: page.columns }); }
    // Files in the order of the list
    function beside(step) {
        const all = page.now.files;
        for (let k = 0; k < all.length; k++) if (all[k].i === page.file) { const f = all[k + step]; return f ? f.i : -1; }
        return -1;
    }
    Connections {
        target: page.link
        function onLinesCame(e) {
            if (e.thread !== page.thread || e.file !== page.file || e.id !== page.now.id) return;
            for (let k = 0; k < e.lines.length; k++) page.lines[e.from + k] = e.lines[k];
            page.lineCount = e.count;
            page.fileTitle = e.title;
            page.fileCant = e.cant;
            page.asked = -1;
            page.come += 1;
            page.fetch();
        }
        // Other changes: the file that is open is not one of them any more
        function onChangesChanged() { if (page.link.changes === null || page.link.changes.step !== "ready") page.file = -1; }
    }
    // The part in sight, if it isn't here yet
    function fetch() {
        if (page.file < 0 || page.asked >= 0 || page.lineCount === 0) return;
        const a = Math.max(0, Math.floor(code.contentY / page.lineH)), b = Math.min(page.lineCount - 1, a + Math.ceil(code.height / page.lineH) + 20);
        for (const k of [a, b]) if (page.lines[k] === undefined) { page.asked = Math.floor(k / page.part) * page.part; page.link.ask("changes-lines", { id: page.thread, from: page.asked }); return; }
    }
    PhoneAiHead {
        id: fileBar
        visible: page.file >= 0
        title: page.fileTitle.split("/").pop()
        sub: page.fileTitle.indexOf("/") >= 0 ? page.fileTitle.slice(0, page.fileTitle.lastIndexOf("/")) : ""
        tools: [{ id: "before", name: "The file before", icon: "upward" }, { id: "after", name: "The next file", icon: "down" }]
        onBack: page.file = -1
        onUsed: id => { const i = page.beside(id === "before" ? -1 : 1); if (i >= 0) page.openFile(i); else page.file = -1; }
    }
    Text { id: cant; visible: page.file >= 0 && page.fileCant !== ""; x: Theme.space4; y: fileBar.height; width: parent.width - 2 * x; height: visible ? implicitHeight + 12 : 0; wrapMode: Text.WordWrap; text: page.fileCant + "."; color: Theme.redText; font.family: Theme.font; font.pixelSize: Theme.textMd }
    Flickable {
        id: code
        visible: page.file >= 0
        y: fileBar.height + cant.height
        width: parent.width
        height: parent.height - y
        contentHeight: page.lineCount * page.lineH + 24
        clip: true
        onContentYChanged: page.fetch()
        Item {
            width: code.width
            height: page.lineCount * page.lineH
            readonly property int slots: Math.ceil(code.height / page.lineH) + 2
            id: sheet
            readonly property int from: Math.max(0, Math.floor(code.contentY / page.lineH))
            Repeater {
                model: page.file >= 0 ? sheet.slots : 0
                delegate: Item {
                    id: slot
                    required property int index
                    readonly property int i: sheet.from + (((index - sheet.from) % sheet.slots) + sheet.slots) % sheet.slots
                    readonly property var l: { page.come; return slot.i < page.lineCount ? page.lines[slot.i] || null : null; }
                    readonly property string kind: slot.l !== null ? slot.l[3] : " "
                    visible: slot.l !== null
                    y: slot.i * page.lineH
                    width: sheet.width
                    height: page.lineH
                    Accessible.role: Accessible.StaticText
                    Accessible.name: slot.l === null ? "" : (slot.kind === "+" ? "Added: " : slot.kind === "-" ? "Removed: " : "") + slot.l[2]
                    // What it is stands in the sign, and not only in the colour
                    Rectangle { anchors.fill: parent; color: slot.kind === "+" ? Theme.alpha(Theme.c.green, 0.18) : slot.kind === "-" ? Theme.alpha(Theme.c.red, 0.18) : slot.kind === "@" ? Theme.c.surface : "transparent" }
                    Rectangle { visible: slot.l !== null && slot.l[4] === true; width: 3; height: parent.height; color: Theme.c.yellow }
                    Text { width: 42; height: parent.height; horizontalAlignment: Text.AlignRight; verticalAlignment: Text.AlignVCenter; text: slot.l !== null ? slot.l[0] : ""; color: Theme.c.muted; font.family: Theme.mono; font.pixelSize: Theme.textXs }
                    Text { x: 48; height: parent.height; verticalAlignment: Text.AlignVCenter; text: slot.l !== null && (slot.l[1] === "+" || slot.l[1] === "-") ? (slot.l[1] === "-" ? "−" : "+") : ""; color: Theme.c.fg; font.family: Theme.mono; font.pixelSize: page.letter; font.weight: Font.Bold }
                    Text { x: 62; height: parent.height; verticalAlignment: Text.AlignVCenter; text: slot.l !== null ? slot.l[2] : ""; textFormat: Text.PlainText; color: slot.kind === "@" || slot.kind === "!" ? Theme.c.muted : Theme.c.fg; font.family: slot.kind === "@" ? Theme.font : Theme.mono; font.pixelSize: page.letter }
                }
            }
        }
    }
}
