import QtQuick
import qs.controls
import qs.theme

// What the assistant did in apps: each task, its steps with small pictures, and throwing them away.
Item {
    id: page
    objectName: "assistant-tasks-page"
    Accessible.role: Accessible.Pane
    Accessible.name: "What it did in apps"
    property var assist: null          // PhoneAssist
    property var tasks: []
    property string open: ""           // the task whose steps are shown
    property string going: ""          // the one to delete, or "all"
    property string note: ""
    signal closeRequested()
    onVisibleChanged: { page.open = ""; page.going = ""; page.note = ""; if (visible) page.read(); }
    function read() { if (page.assist) page.assist.ask({ cmd: "tasks" }, r => { if (r.ok) page.tasks = r.tasks; else page.note = r.error; }); }
    function goBack() {
        if (page.going !== "") { page.going = ""; return true; }
        if (page.open !== "") { page.open = ""; return true; }
        page.closeRequested();
        return true;
    }
    function about(t) {
        const s = t.steps.length, n = s + (s === 1 ? " step" : " steps");
        if (t.seconds === undefined) return n + ", not finished";
        return n + ", " + (t.seconds < 90 ? t.seconds + " s" : Math.round(t.seconds / 60) + " min") + (t.dollars > 0 ? ", about $" + (t.dollars < 0.01 ? "0.01" : t.dollars.toFixed(2)) : "");
    }
    readonly property var task: page.tasks.find(t => t.id === page.open) || null

    component Words: Text {
        width: parent ? parent.width : 0
        wrapMode: Text.Wrap
        textFormat: Text.PlainText
        color: Theme.c.muted
        font.family: Theme.font
        font.pixelSize: Theme.textMd
    }

    Flickable {
        x: Theme.space4
        width: parent.width - 2 * Theme.space4
        height: parent.height
        contentHeight: col.height + Theme.space5
        clip: true
        Column {
            id: col
            width: parent.width
            spacing: Theme.space2
            Item {
                width: parent.width
                height: 60
                Text { anchors.verticalCenter: parent.verticalCenter; text: page.task ? "One task" : "What it did in apps"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: 24; font.weight: Font.Bold }
                ObButton { semanticId: "assistant-tasks-back"; anchors.right: parent.right; anchors.verticalCenter: parent.verticalCenter; height: Theme.controlH; text: "Back"; onClicked: page.goBack() }
            }
            Words { visible: page.note !== ""; text: page.note; color: Theme.redText }
            Words { visible: !page.task; text: page.tasks.length === 0 ? "Nothing yet." : "Kept on this phone for a week. Passwords, and the pages of banks and shops' tills, are never pictured here." }
            Repeater {
                model: page.task ? [] : page.tasks
                delegate: Rectangle {
                    id: one
                    required property var modelData
                    width: col.width
                    height: lines.height + 2 * Theme.space3
                    radius: Theme.radiusLg
                    color: ma.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : Theme.c.surface
                    border.width: 1
                    border.color: Theme.c.border
                    objectName: "assistant-task-" + one.modelData.id
                    Accessible.role: Accessible.Button
                    Accessible.name: one.modelData.request
                    Accessible.onPressAction: page.open = one.modelData.id
                    Column {
                        id: lines
                        x: Theme.space3
                        y: Theme.space3
                        width: parent.width - 2 * Theme.space3
                        spacing: 4
                        Words { text: "\u201c" + one.modelData.request + "\u201d"; color: Theme.c.fg; font.weight: Font.DemiBold; maximumLineCount: 2; elide: Text.ElideRight }
                        Words { visible: text !== ""; text: one.modelData.end; maximumLineCount: 3; elide: Text.ElideRight }
                        Words { text: Qt.formatDateTime(new Date(one.modelData.at * 1000), "d MMM HH:mm") + ", " + page.about(one.modelData); font.pixelSize: Theme.textSm }
                    }
                    MouseArea { id: ma; anchors.fill: parent; onClicked: page.open = one.modelData.id }
                }
            }
            Words { visible: !!page.task; text: page.task ? "\u201c" + page.task.request + "\u201d" : ""; color: Theme.c.fg; font.weight: Font.DemiBold }
            Repeater {
                model: page.task ? page.task.steps : []
                delegate: Item {
                    id: step
                    required property var modelData
                    width: col.width
                    height: Math.max(words.height, shot.visible ? shot.height : 0) + Theme.space3
                    Image { id: shot; visible: step.modelData.picture !== ""; width: 90; height: 177; fillMode: Image.PreserveAspectFit; verticalAlignment: Image.AlignTop; source: visible ? "file://" + step.modelData.picture : "" }
                    Words { id: words; x: 102; width: parent.width - 102; text: step.modelData.words; color: Theme.c.fg }
                }
            }
            Words { visible: !!page.task && page.task.end !== ""; text: page.task ? page.task.end : ""; color: Theme.c.fg }
            ObButton { semanticId: "assistant-task-delete"; visible: page.tasks.length > 0; height: Theme.controlH; text: page.task ? "Delete this task" : "Delete them all"; onClicked: page.going = page.task ? page.task.id : "all" }
        }
    }
    PhoneConfirm {
        visible: page.going !== ""
        question: page.going === "all" ? "Delete every task and its pictures?" : "Delete this task and its pictures?"
        onConfirmed: {
            page.assist.ask({ cmd: "task-delete", id: page.going === "all" ? "" : page.going }, r => { page.note = r.ok ? "" : r.error; page.read(); });
            page.going = "";
            page.open = "";
        }
        onCancelled: page.going = ""
    }
}
