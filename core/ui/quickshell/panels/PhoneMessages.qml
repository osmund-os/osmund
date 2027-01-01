import QtQuick
import qs.controls
import qs.theme

// Messages: conversations, one conversation, and starting a new one. Text is shown as plain text, so
// nothing in a message is ever fetched by itself.
Item {
    id: msgs
    objectName: "phone-messages"
    Accessible.role: Accessible.Pane
    Accessible.name: "Messages"
    property var comms: null           // PhoneComms
    signal closeRequested()
    signal contactRequested(int id)
    signal newContactRequested(string number)

    property string page: "threads"    // threads | thread | new
    property var thread: null          // { key, name, number, contact, reply }
    property var messages: []
    property bool more: false
    property bool typing: false
    property var picked: null          // the message whose menu is open
    property var asking: null          // the thread that may be deleted
    property string note: ""
    property var drafts: ({})          // what was typed and not sent, by thread
    readonly property string problem: msgs.comms ? msgs.comms.textsProblem : ""

    // Opens a conversation. What is already here shows at once; the store then fills in the rest.
    function open(number) {
        const known = msgs.comms.threads.find(t => t.key === number || t.number === number) || null;
        msgs.leaveDraft();
        msgs.thread = known || { key: number, name: number, number: number, contact: 0, reply: true };
        msgs.messages = known && known.messages ? known.messages : [];
        msgs.more = false;
        msgs.note = "";
        msgs.picked = null;
        msgs.typing = false;
        msgs.page = "thread";
        box.text = msgs.carried || msgs.drafts[msgs.thread.key] || "";
        msgs.carried = "";
        msgs.load();
        toEnd.restart();
    }
    // Words from elsewhere, for whoever is picked next. They are filled in and not sent
    property string carried: ""
    function startWith(words) { msgs.carried = words; to.text = ""; msgs.note = ""; msgs.page = "new"; msgs.typing = true; }
    function leaveDraft() {
        if (msgs.page !== "thread" || !msgs.thread) return;
        const d = Object.assign({}, msgs.drafts);
        d[msgs.thread.key] = box.text;
        msgs.drafts = d;
    }
    function load() {
        const number = msgs.thread.key;
        msgs.comms.ask({ cmd: "sms-thread", number: number }, (r, asked) => {
            if (!r.ok || !msgs.thread || msgs.thread.key !== asked.number && msgs.thread.key !== r.key) return;
            const last = msgs.messages.length ? msgs.messages[msgs.messages.length - 1].id : 0;
            // Earlier pages that were opened stay
            const first = r.messages.length ? r.messages[0].id : 0, before = r.more ? msgs.messages.filter(m => m.id > 0 && m.id < first) : [];
            msgs.thread = r;
            msgs.messages = before.concat(r.messages);
            if (before.length === 0) msgs.more = r.more;
            if (r.messages.length && r.messages[r.messages.length - 1].id !== last) toEnd.restart();
            msgs.seen();
        });
    }
    function loadEarlier() {
        msgs.comms.ask({ cmd: "sms-thread", number: msgs.thread.key, before: msgs.messages[0].id }, r => {
            if (r.ok) { msgs.messages = r.messages.concat(msgs.messages); msgs.more = r.more; }
        });
    }
    // Read means it was on the screen
    function seen() {
        if (!msgs.visible || msgs.page !== "thread" || !msgs.thread) return;
        const t = msgs.comms.threads.find(t => t.key === msgs.thread.key);
        if (t && t.unread > 0) msgs.comms.ask({ cmd: "sms-read", number: msgs.thread.key });
    }
    onVisibleChanged: if (msgs.visible && msgs.page === "thread") msgs.load(); else if (!msgs.visible) picker.end()
    Connections {
        target: msgs.comms
        function onTextsChanged() { if (msgs.visible && msgs.page === "thread" && msgs.thread) msgs.load(); }
    }
    function send() {
        const text = box.text.trim();
        if (text === "") return;
        // The bubble is there before the store has answered
        msgs.messages = msgs.messages.concat([{ id: -Date.now(), out: true, text: text, at: Math.floor(Date.now() / 1000), state: "sending", error: "", picture: false }]);
        box.text = "";
        msgs.note = "";
        toEnd.restart();
        msgs.comms.ask({ cmd: "sms-send", number: msgs.thread.key, text: text }, (r, asked) => {
            if (r.ok) return;
            // It was not kept, so it goes back where it was typed
            msgs.messages = msgs.messages.filter(m => m.id > 0);
            box.text = asked.text;
            msgs.note = r.error;
        });
    }
    function retry(m) {
        msgs.picked = null;
        msgs.messages = msgs.messages.map(x => x.id === m.id ? Object.assign({}, x, { state: "sending" }) : x);
        msgs.comms.ask({ cmd: "sms-retry", id: m.id }, r => { if (!r.ok) msgs.note = r.error; msgs.load(); });
    }
    function goBack() {
        if (picker.box) { picker.end(); return true; }
        if (msgs.picked) { msgs.picked = null; return true; }
        if (msgs.asking) { msgs.asking = null; return true; }
        if (msgs.typing) { msgs.typing = false; return true; }
        if (msgs.page === "threads") return false;
        msgs.leaveDraft();
        msgs.page = "threads";
        msgs.thread = null;
        return true;
    }
    // Once the bubbles have their height
    Timer { id: toEnd; interval: 30; onTriggered: { flick.contentY = Math.max(0, flick.contentHeight - flick.height); toEndAgain.restart(); } }
    Timer { id: toEndAgain; interval: 60; onTriggered: flick.contentY = Math.max(0, flick.contentHeight - flick.height) }

    // ---- The top line
    Item {
        width: parent.width
        height: 64
        ObButton { visible: msgs.page !== "threads"; semanticId: "messages-back"; x: Theme.space3; y: Theme.space2; kind: "ghost"; text: "Back"; onClicked: { msgs.typing = false; msgs.picked = null; msgs.goBack(); } }
        Text { visible: msgs.page !== "thread"; x: msgs.page === "new" ? 92 : 20; anchors.verticalCenter: parent.verticalCenter; text: msgs.page === "new" ? "New message" : "Messages"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: msgs.page === "new" ? Theme.textLg : Theme.textXl; font.weight: Font.Bold }
        Item {
            visible: msgs.page === "thread"
            x: 92
            width: parent.width - 92 - 72
            height: parent.height
            objectName: "thread-title"
            Accessible.role: Accessible.Button
            Accessible.name: msgs.thread ? msgs.thread.name : ""
            Text { width: parent.width; y: msgs.thread && msgs.thread.contact ? 11 : 20; elide: Text.ElideRight; text: msgs.thread ? msgs.thread.name : ""; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textLg; font.weight: Font.DemiBold }
            Text { visible: msgs.thread !== null && msgs.thread.contact > 0; y: 37; text: msgs.thread ? msgs.thread.number : ""; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
            MouseArea { anchors.fill: parent; onClicked: { if (!msgs.thread) return; if (msgs.thread.contact) msgs.contactRequested(msgs.thread.contact); else if (msgs.thread.reply) msgs.newContactRequested(msgs.thread.number); } }
        }
        Item {
            visible: msgs.page === "thread" && msgs.thread !== null && msgs.thread.reply
            anchors.right: parent.right
            anchors.rightMargin: Theme.space2
            y: 6
            width: 52
            height: 52
            objectName: "thread-call"
            Accessible.role: Accessible.Button
            Accessible.name: "Call " + (msgs.thread ? msgs.thread.name : "")
            Glyph { anchors.centerIn: parent; name: "phone"; size: Theme.iconLg; ink: callMa.pressed ? Theme.c.muted : Theme.c.fg }
            MouseArea { id: callMa; anchors.fill: parent; onClicked: msgs.comms.dial(msgs.thread.key, msgs.thread.name) }
        }
        Rectangle { anchors.bottom: parent.bottom; width: parent.width; height: 1; visible: msgs.page === "thread"; color: Theme.c.border }
    }
    Rectangle {
        id: banner
        visible: msgs.problem !== "" || msgs.note !== ""
        x: Theme.space3
        y: 68
        width: parent.width - 2 * Theme.space3
        height: visible ? wrong.height + 24 : 0
        radius: Theme.radiusLg
        color: Theme.c.surface
        border.width: 1
        border.color: Theme.yellowText
        Text { id: wrong; x: 14; y: 12; width: parent.width - 28; wrapMode: Text.WordWrap; text: msgs.note !== "" ? msgs.note : msgs.problem; color: Theme.yellowText; font.family: Theme.font; font.pixelSize: Theme.textMd }
    }
    readonly property int roomTop: banner.visible ? banner.y + banner.height + Theme.space2 : 65

    // ---- Conversations
    PhoneRowList {
        visible: msgs.page === "threads"
        y: msgs.roomTop
        width: parent.width
        height: parent.height - y
        rows: msgs.comms ? msgs.comms.threads.map(t => ({ key: "thread-" + t.key, number: t.key, title: t.name, letter: /[A-Za-z]/.test(t.name.charAt(0)) ? t.name.charAt(0).toUpperCase() : "", glyph: /[A-Za-z]/.test(t.name.charAt(0)) ? "" : "user",
            sub: t.last.state === "failed" ? "Not sent: " + t.last.text : (t.last.out ? "You: " : "") + (t.last.picture ? "Picture message" : t.last.text), side: msgs.comms.when(t.last.at), badge: t.unread })) : []
        empty: "No messages yet"
        onOpened: r => msgs.open(r.number)
        onHeld: r => msgs.asking = r
    }
    ObButton {
        visible: msgs.page === "threads" && !msgs.asking
        semanticId: "messages-new"
        anchors.right: parent.right
        anchors.rightMargin: Theme.space4
        anchors.bottom: parent.bottom
        anchors.bottomMargin: Theme.space4
        height: 56
        kind: "primary"
        text: "New message"
        onClicked: { to.text = ""; msgs.note = ""; msgs.page = "new"; msgs.typing = true; }
    }
    PhoneConfirm {
        visible: msgs.asking !== null
        question: "Delete all messages with " + (msgs.asking ? msgs.asking.title : "") + "?"
        yes: "Delete"
        onCancelled: msgs.asking = null
        onConfirmed: { msgs.comms.ask({ cmd: "thread-delete", number: msgs.asking.number }); msgs.asking = null; }
    }

    // ---- Who to write to
    PhoneRowList {
        visible: msgs.page === "new"
        y: msgs.roomTop
        width: parent.width
        height: parent.height - y - 64 - (keys.visible ? keys.height : 0)
        rows: {
            if (!msgs.comms || msgs.page !== "new") return [];
            const out = [], typed = to.text.trim();
            if (/^[0-9+() -]{3,}$/.test(typed)) out.push({ key: "typed", title: typed, sub: "Send to this number", glyph: "chat", number: typed });
            const list = msgs.comms.search(typed);
            for (let i = 0; i < list.length; i++)
                for (let k = 0; k < list[i].numbers.length; k++)
                    out.push({ key: "to-" + list[i].id + "-" + k, title: list[i].name, letter: list[i].letter === "#" ? list[i].name.charAt(0) : list[i].letter, sub: list[i].numbers[k].label + "  " + list[i].numbers[k].show, number: list[i].numbers[k].key });
            return out;
        }
        empty: "Type a name or a number"
        onOpened: r => { const n = r.number; msgs.page = "threads"; msgs.open(n); msgs.write(); }
    }
    PhoneEntry {
        id: to
        visible: msgs.page === "new"
        x: Theme.space3
        y: parent.height - 56 - (keys.visible ? keys.height : 0)
        width: parent.width - 2 * Theme.space3
        placeholder: "Name or number"
        icon: "search"
        active: msgs.typing
        marks: picker
        onTapped: msgs.typing = true
    }

    // ---- One conversation
    // The time shows where a conversation picks up again
    readonly property var lines: msgs.messages.map((m, i) => ({
        m: m, stamped: i === 0 || m.at - msgs.messages[i - 1].at > 3600, bad: m.state === "failed" || m.state === "unknown",
        under: m.state === "failed" ? "Not sent. Tap to try again" : m.state === "unknown" ? "Not confirmed. Tap to check and send again"
            : m.state === "sending" ? "Sending" : m.out && i === msgs.messages.length - 1 ? "Sent" : "" }))
    function write() { msgs.typing = true; toEnd.restart(); }
    Flickable {
        id: flick
        visible: msgs.page === "thread"
        y: msgs.roomTop
        width: parent.width
        height: parent.height - y - foot.height - (keys.visible ? keys.height : 0)
        contentHeight: picker.still ? 0 : bubbles.height + 24
        clip: true
        Column {
            id: bubbles
            y: 12
            width: flick.width
            spacing: 6
            ObButton { visible: msgs.more; semanticId: "messages-earlier"; anchors.horizontalCenter: parent.horizontalCenter; text: "Earlier messages"; onClicked: msgs.loadEarlier() }
            Repeater {
                model: msgs.lines
                delegate: Item {
                    id: line
                    required property var modelData
                    readonly property var message: modelData.m
                    readonly property bool out: message.out
                    readonly property bool bad: modelData.bad
                    readonly property string under: modelData.under
                    width: bubbles.width
                    height: bubble.y + bubble.height + (under !== "" ? 22 : 0)
                    Text {
                        visible: line.modelData.stamped
                        anchors.horizontalCenter: parent.horizontalCenter
                        y: 10
                        text: msgs.comms ? msgs.comms.day(line.message.at) + " " + Qt.formatTime(new Date(line.message.at * 1000), "HH:mm") : ""
                        color: Theme.c.muted
                        font.family: Theme.font
                        font.pixelSize: Theme.textSm
                    }
                    // The room around the words, and what is said under them
                    MouseArea {
                        id: bubbleMa
                        property bool wasHeld: false
                        x: bubble.x
                        y: bubble.y
                        width: bubble.width
                        height: parent.height - bubble.y
                        onPressed: wasHeld = false
                        onClicked: if (!wasHeld && line.bad) msgs.retry(line.message)
                    }
                    Timer { interval: 450; running: bubbleMa.pressed; onTriggered: { bubbleMa.wasHeld = true; msgs.pick(line.message); } }
                    Rectangle {
                        id: bubble
                        x: line.out ? parent.width - width - Theme.space3 : Theme.space3
                        y: line.modelData.stamped ? 36 : 0
                        width: Math.min(said.naturalWidth + 2, 336) + 28
                        height: said.height + 20
                        radius: 18
                        color: line.out ? (line.bad ? Theme.c.surface : Theme.c.accent2) : Theme.c.surface
                        border.width: line.out && !line.bad ? 0 : 1
                        border.color: line.bad ? Theme.redText : bubbleMa.pressed || said.touched ? Theme.c.accent : Theme.c.border
                        objectName: "message-" + line.message.id
                        Accessible.role: Accessible.Button
                        Accessible.name: (line.out ? "You: " : "") + said.text + (line.under !== "" ? ". " + line.under : "")
                        // Plain text: what a stranger wrote is never read as anything else
                        PhoneText {
                            id: said
                            x: 14
                            y: 10
                            width: parent.width - 28
                            text: line.message.picture ? "Picture message. OSmund can't show these yet." : line.message.text
                            color: line.out && !line.bad ? Theme.onColor(Theme.c.accent2) : Theme.c.fg
                            tint: Theme.alpha(said.color, 0.32)
                            reach: 10
                            linked: !line.message.picture
                            marks: picker
                            page: flick
                            pageTall: bubbles.height + 24
                            extras: line.message.id > 0 ? [{ id: "message", name: "Message options", icon: "chat" }] : []
                            onExtra: id => msgs.pick(line.message)
                            onTapped: if (line.bad) msgs.retry(line.message)
                        }
                    }
                    Text {
                        visible: line.under !== ""
                        x: line.out ? parent.width - width - Theme.space4 : Theme.space4
                        y: bubble.y + bubble.height + 3
                        text: line.under
                        color: line.bad ? Theme.redText : Theme.c.muted
                        font.family: Theme.font
                        font.pixelSize: Theme.textSm
                    }
                }
            }
        }
    }
    Item {
        id: foot
        visible: msgs.page === "thread"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.bottomMargin: keys.visible ? keys.height : 0
        height: box.height + 16
        readonly property bool open: msgs.thread !== null && msgs.thread.reply
        Text { visible: !foot.open; anchors.centerIn: parent; text: "You can't reply to this sender"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.text }
        PhoneEntry {
            id: box
            visible: foot.open
            x: Theme.space3
            y: 8
            width: parent.width - 2 * Theme.space3 - 60
            placeholder: "Text message"
            lines: 5
            most: 1600
            active: msgs.typing && msgs.page === "thread"
            marks: picker
            onTapped: msgs.write()
        }
        Rectangle {
            visible: foot.open
            anchors.right: parent.right
            anchors.rightMargin: Theme.space3
            anchors.bottom: parent.bottom
            anchors.bottomMargin: 8
            width: 52
            height: 52
            radius: 26
            color: sendMa.pressed ? Qt.darker(Theme.c.accent, 1.18) : Theme.c.accent
            opacity: box.text.trim() === "" ? Theme.disabledOpacity : 1
            objectName: "messages-send"
            Accessible.role: Accessible.Button
            Accessible.name: "Send"
            Accessible.onPressAction: msgs.send()
            Glyph { anchors.centerIn: parent; name: "send"; size: Theme.iconLg; stroke: 2.2; ink: Theme.onAccent }
            MouseArea { id: sendMa; anchors.fill: parent; onClicked: msgs.send() }
        }
    }

    // ---- One message
    function pick(message) { if (message.id > 0) { msgs.typing = false; msgs.picked = message; } }
    Rectangle {
        visible: msgs.picked !== null
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        height: menu.height + 2 * Theme.space4
        color: Theme.c.surface
        MouseArea { anchors.fill: parent }
        Rectangle { width: parent.width; height: 1; color: Theme.c.border }
        Column {
            id: menu
            x: Theme.space4
            y: Theme.space4
            width: parent.width - 2 * Theme.space4
            spacing: Theme.space2
            Text { width: parent.width; elide: Text.ElideRight; text: msgs.picked ? String(msgs.picked.text).replace(/\n/g, " ") : ""; textFormat: Text.PlainText; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.text }
            ObButton { semanticId: "message-copy"; width: parent.width; text: "Copy"; onClicked: { Theme.words.act({ id: "copy", value: msgs.picked.text }); msgs.picked = null; } }
            ObButton { visible: msgs.picked !== null && msgs.picked.out && (msgs.picked.state === "failed" || msgs.picked.state === "unknown"); semanticId: "message-retry"; width: parent.width; text: "Send again"; onClicked: msgs.retry(msgs.picked) }
            ObButton { semanticId: "message-delete"; width: parent.width; kind: "danger"; text: "Delete this message"
                onClicked: { const id = msgs.picked.id; msgs.picked = null; msgs.messages = msgs.messages.filter(m => m.id !== id); msgs.comms.ask({ cmd: "sms-delete", id: id }); } }
            ObButton { semanticId: "message-close"; width: parent.width; kind: "ghost"; text: "Close"; onClicked: msgs.picked = null }
        }
    }

    TouchKeyboard {
        id: keys
        visible: msgs.typing && msgs.page !== "threads" && msgs.picked === null
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        into: msgs.page === "new" ? to : box
        kind: msgs.page === "new" ? "name" : "text"
        lines: msgs.page === "thread"
        enter: msgs.page === "new" ? "done" : ""
        onKeyPressed: t => keys.into.type(t)
        onBackspacePressed: keys.into.erase()
        onEnterPressed: { if (msgs.page === "thread") box.type("\n"); else msgs.typing = false; }
    }
    PhoneSelect { id: picker; keysH: keys.visible ? keys.height : 0 }
}
