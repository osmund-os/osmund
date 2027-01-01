import QtQuick
import qs.controls
import qs.panels
import qs.theme

// OSmund AI: threads here and on your computer, as in the AI Hub of the desktop. This file holds the pages together
// and has the conversation and the box to write in. The work is done by `osmund-assistant`; what a thread does on
// this phone is asked about on the assistant's own card.
Item {
    id: app
    objectName: "phone-ai"
    Accessible.role: Accessible.Pane
    Accessible.name: "OSmund AI"
    property bool shown: app.visible
    signal closeRequested()
    signal openLink(string url)
    signal signIn(string command)
    signal assistantSettings()
    signal textRequested(string words)
    signal said(string words)

    PhoneAiLink { id: link; open: app.shown; onSaid: text => app.said(text); onRowsOpened: rows => { talk.clear(); if (rows.length > 0) talk.put(0, rows); app.arrived(); } onRowsCame: (from, rows) => talk.put(from, rows) }

    property string page: "list"       // list | thread | setup | settings
    property bool remote: false        // My computer
    property bool typing: false
    property var sheet: null           // { title, note, items, for, row }
    property var sure: null            // { words, yes, what, more }
    property bool picking: false       // a model: for the thread, a new one, or a sub-thread
    property string pickFor: "thread"  // thread | new | sub
    property var newWay: null          // for a thread that isn't there yet
    property var subWay: null
    property string subFor: ""         // the next message starts a sub-thread of this one
    property string project: ""        // on the computer
    property bool choosing: false      // a file
    property bool wrote: false         // the first answer to "is there an AI" has come
    readonly property var head: link.head
    readonly property bool fresh: app.page === "thread" && link.head.id === ""
    readonly property bool busy: link.head.id !== "" && link.head.active === true
    readonly property string blocked: !app.fresh && app.remote && link.head.blocked ? link.head.blocked : ""
    readonly property bool canAnswer: app.remote ? ["on", "away"].indexOf(link.pc.state) >= 0 : link.ways.first.provider !== ""
    readonly property var way: {
        const none = { provider: "", account: "", model: "", effort: "" }, first = link.ways.first, own = link.head.way;
        if (app.fresh) return app.newWay !== null ? app.newWay : app.remote ? none : first;
        if (app.subFor !== "" && app.subWay !== null) return app.subWay;
        return own ? own : none;
    }
    readonly property var list: app.remote ? link.ways.computer : link.ways.phone
    readonly property string modelName: {
        const way = app.way, list = app.list, head = link.head.model_label, first = link.ways.first_model;
        if (!app.fresh && app.subFor === "" && head) return head;
        for (const w of list) if (w.provider === way.provider && w.account === way.account) for (const m of w.models) if (m.id === way.model) return m.label;
        return app.remote ? "Auto" : way.model ? way.model : first ? first : "Choose a model";
    }
    readonly property bool local: {
        const way = app.way;
        for (const w of app.list) if (w.local && w.provider === way.provider) return true;
        return false;
    }

    // The first time there is nothing to ask, so setting up comes first
    Connections {
        target: link
        function onLoadedChanged() { if (link.loaded && !app.wrote) { app.wrote = true; if (link.ways.first.provider === "" && link.pc.state === "none" && link.phone.length === 0) { setup.first = true; setup.start("choose"); app.page = "setup"; } } }
    }
    onShownChanged: {
        if (!app.shown) { picker.end(); app.typing = false; app.sheet = null; return; }
        link.ask("ways");
        // They can be others by now
        if (changes.visible) changes.look();
        // How wide letters are, before the first words come
        if (Theme.words) for (const f of ["r", "b", "s"]) Theme.words.learn(f, "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789 .,:;!?'\"()[]/+-=*&%£$#@_<>|\u2019\u2018\u201c\u201d\u2022\u2013\u2026\u00b0\u00e9");
    }
    function arrived() {
        if (link.head.id !== "") { app.remote = link.head.place === "computer"; app.page = "thread"; }
        else if (app.page === "thread" && !app.starting) app.page = "list";
        app.starting = false;
    }
    property bool starting: false

    // ---- Going about
    function start(text) {
        app.starting = link.head.id !== "";
        if (link.head.id !== "") link.ask("close");
        app.subFor = "";
        app.newWay = null;
        talk.clear();
        box.text = text || "";
        app.page = "thread";
        app.typing = true;
    }
    // Text that was picked somewhere, to ask about
    function about(words) { app.start(""); link.ask("about", { text: words }); }
    function open(id, remote) { box.text = ""; app.subFor = ""; link.ask("open", { id: id, place: remote ? "computer" : "phone" }); app.page = "thread"; }
    function goBack() {
        if (app.choosing) { if (!files.goBack()) app.choosing = false; return true; }
        if (form.goBack()) return true;
        if (picker.box) { picker.end(); return true; }
        if (app.sheet) { app.sheet = null; return true; }
        if (app.sure) { app.sure = null; return true; }
        if (app.picking) { app.picking = false; return true; }
        if (changes.goBack()) return true;
        if (rules.visible) { rules.open = false; return true; }
        if (app.typing) { app.typing = false; return true; }
        if (app.subFor !== "") { app.subFor = ""; return true; }
        if (app.page === "setup") { if (!setup.goBack()) { if (setup.first) return false; app.page = "settings"; } return true; }
        if (app.page === "settings") { app.page = "list"; return true; }
        if (app.page === "thread") { app.page = "list"; if (link.head.id !== "") link.ask("close"); return true; }
        if (find.text !== "") { find.text = ""; return true; }
        return false;
    }

    // ---- Sending
    function send() {
        const text = box.text.trim();
        if (text === "" || link.tray.busy || app.blocked !== "") return;
        // Your computer only starts threads in the projects this phone may use
        if (app.fresh && app.remote && app.project === "" && !link.pc.no_project) { app.typing = false; app.chip("project"); return; }
        const place = app.remote ? "computer" : "phone", more = { text: text, place: place };
        let what = "send";
        if (app.subFor !== "") { what = "sub"; more.id = app.subFor; if (app.subWay) more.way = app.subWay; }
        else if (app.fresh) { what = "new"; if (app.newWay) more.way = app.newWay; if (app.remote) more.project = app.project; if (app.group !== "") more.group = app.group; }
        else if (app.editing) { what = "edit"; more.id = link.head.id; }
        else more.id = link.head.id;
        talk.follows = true;
        box.text = "";
        link.ask(what, more, (r, asked) => {
            if (r.ok) { if (asked.do === "sub") app.said("Sub-thread started"); return; }
            // It was not taken, so it goes back where it was typed
            box.text = asked.text;
            app.said(r.error);
        });
        app.subFor = "";
        app.editing = false;
        app.group = "";
        app.typing = false;
    }
    property bool editing: false
    property string group: ""          // a new thread of a group

    // ---- What a row asks for
    function rowPressed(what, row) {
        const at = { id: link.head.id, place: app.remote ? "computer" : "phone", seq: row.seq };
        if (what === "copy") link.ask("text", at, r => { if (r.ok) Theme.words.act({ id: "copy", value: r.text }); });
        else if (what === "copy-code") { app.copyCode(row); }
        else if (what === "share") app.sheet = { title: "Share this answer", what: "share", row: row, items: [{ id: "text", name: "Send in a text", icon: "chat" }, { id: "save", name: "Save in Documents", icon: "download" }, { id: "copy", name: "Copy", icon: "copy" }] };
        else if (what === "retry") link.ask("retry", at);
        else if (what === "edit") { if (app.remote || app.busy) app.said(app.remote ? "Messages on your computer can't be changed" : "Stop it first"); else link.ask("text", Object.assign({}, at), (r, asked) => { if (r.ok) { box.text = r.text; app.editing = true; app.typing = true; } }); }
        else if (what === "unqueue") link.ask("unqueue", Object.assign({ n: row.wait }, at), (r, asked) => { if (r.ok) { if (box.text === "") box.text = r.text; } else app.said(r.error); });
        else if (what === "open-child") app.open(row.id, app.remote);
        else if (what === "fix") app.fix(row.fix, link.head.way ? link.head.way.account : "");
    }
    // Long code is in more than one row
    function copyCode(row) {
        let words = "";
        for (let i = 0; i < talk.count; i++) {
            const r = talk.rows[i];
            if (r.k !== "code" || r.seq !== row.seq || r.code !== row.code) continue;
            words += r.runs[0].t + (r.last || r.glue ? "" : "\n");
        }
        Theme.words.act({ id: "copy", value: words });
    }
    function fix(what, account) {
        app.picking = false;
        if (what === "key") { app.toSetup("key"); setup.typeKey(); }
        else if (what === "login") { app.toSetup("plan"); setup.account = account || ""; }
        else if (what === "computer") app.toSetup("computer");
        else app.toSetup("choose");
    }
    function toSetup(step) { setup.first = link.ways.first.provider === "" && link.pc.state === "none"; setup.account = ""; setup.start(step); app.page = "setup"; }

    // ---- Menus
    function threadMenu(t) {
        // One that waits for a yes at the computer can only be looked at from here
        const shut = app.remote && !!t.needs && link.pc.answer === false;
        const items = [{ id: "rename", name: "Rename", icon: "edit" }, { id: "group", name: t.group ? "Group: " + t.group : "Put in a group", icon: "folder" }];
        if (app.remote && !!t.needs) items.unshift({ id: "changes", name: "See changes", icon: "words" });
        if (!shut) items.push({ id: "sub", name: "Start a sub-thread", icon: "branch" });
        // On the computer a phone only sets the rules of threads it started. The rest can be read in the thread
        if (!app.remote || t.ours === true) items.push({ id: "rules", name: "Rules for this thread", icon: "words" });
        if (t.group && !app.remote) items.push({ id: "grouprules", name: "Rules for " + t.group, icon: "words" });
        if (!shut) { items.push(t.archived ? { id: "unsettle", name: "Back to the list", icon: "undo" } : { id: "settle", name: "Settle: done with it", icon: "check" }); items.push({ id: "delete", name: "Delete", icon: "trash", danger: true }); }
        app.sheet = { title: t.title, what: "thread", thread: t, items: items, note: shut ? "Its changes wait for you. You can look at them here. Once they are applied or discarded, it can be settled or deleted." : "" };
    }
    function sheetChosen(id) {
        const s = app.sheet, place = app.remote ? "computer" : "phone";
        app.sheet = null;
        if (s.what === "share") {
            const at = { id: link.head.id, place: place, seq: s.row.seq };
            if (id === "copy") app.rowPressed("copy", s.row);
            else if (id === "text") link.ask("text", at, r => { if (r.ok) app.textRequested(r.text); });
            else if (id === "save") link.ask("save", at, r => app.said(r.ok ? "Saved in Documents as " + r.name : r.error));
            return;
        }
        if (s.what === "project") { app.project = id === "none" ? "" : id; return; }
        const t = s.thread;
        if (id === "changes") app.seeChanges(t.id);
        else if (id === "rename") app.form_({ id: "rename", title: "Rename", value: t.title, kind: "text", most: 80, thread: t.id });
        else if (id === "group") app.form_({ id: "group", title: "Group", note: "Threads with the same group stand together, and can have rules of their own. Leave it empty to take it out.", value: t.group || "", hint: "Holiday", most: 60, thread: t.id });
        else if (id === "sub") { if (link.head.id !== t.id) app.open(t.id, app.remote); app.startSub(t.id); }
        else if (id === "rules") app.rulesFor("thread", t.id, t.title);
        else if (id === "grouprules") app.rulesFor("group", t.group, t.group);
        else if (id === "delete") app.sure = { words: "Delete “" + t.title + "” for good" + (t.kids && (t.kids.length || t.kids) > 0 ? ", with its sub-threads" : "") + (app.remote ? "? It goes from your computer too." : "? Its files go too."), yes: "Delete", what: "delete", more: { id: t.id, place: place } };
        else link.ask(id, { id: t.id, place: place });
    }
    function seeChanges(id) { app.typing = false; changes.open(id); }
    function rulesFor(scope, target, name) {
        const known = link.head.id === target || scope === "group" ? (link.head.rules || []).find(r => r.scope === scope && r.target === target) : null, all = app.remote ? null : link.ways.rules.find(r => r.scope === scope && r.target === target);
        const was = known || all;
        app.form_({ id: "rule", title: scope === "global" ? "Rules for every thread" : "Rules for " + name, note: scope === "thread" ? "They go along with each message of this thread and its sub-threads." : "They go along with each message.", value: was ? was.text : "", lines: 9, hint: "Answer briefly", scope: scope, target: target });
    }
    function startSub(id) { app.subFor = id; app.subWay = null; app.editing = false; box.text = ""; app.typing = true; }
    function form_(ask) { app.typing = false; form.ask = ask; }
    function formDone(ask, text) {
        const place = app.remote ? "computer" : "phone", over = (r, asked) => { if (r.ok) form.ask = null; else form.wrong = r.error; };
        if (ask.id === "rename" || ask.id === "group") link.ask(ask.id, { id: ask.thread, text: text, place: place }, over);
        else if (ask.id === "rule") link.ask("rule", { scope: ask.scope, target: ask.target, text: text, place: ask.scope === "global" ? "phone" : place }, over);
        else if (ask.id === "key") link.other({ cmd: "key", value: text }, (r, asked) => { if (!r.ok) { form.wrong = r.error; return; } form.ask = null; link.ask("ways"); setup.tryKey(); });
        else if (ask.id === "address") link.other({ cmd: "set", name: "computer", value: text }, (r, asked) => { if (!r.ok) { form.wrong = r.error; return; } form.ask = null; link.ask("ways"); setup.attempt({ provider: "local", account: asked.value, model: "", effort: "" }); });
        else if (ask.id === "pair") link.ask("pair", { code: text }, over);
        else if (ask.id === "password") link.ask("password", { value: text }, over);
        else if (ask.id === "plan") link.ask("add-plan", { text: text }, (r, asked) => { if (!r.ok) { form.wrong = r.error; return; } form.ask = null; setup.account = r.account; setup.start("plan"); app.page = "setup"; });
    }

    Rectangle { anchors.fill: parent; color: Theme.c.bg }

    // ================= The threads
    Item {
        visible: app.page === "list"
        anchors.fill: parent
        PhoneAiHead { id: top_; canBack: false; title: link.settled ? "Settled threads" : "OSmund AI"; tools: [{ id: "settled", name: link.settled ? "Threads" : "Settled threads", icon: link.settled ? "chat" : "box" }, { id: "settings", name: "Settings", icon: "settings" }]
            onUsed: id => { if (id === "settings") app.page = "settings"; else link.ask("settled", { on: !link.settled }); } }
        PhoneChoice {
            id: places
            visible: link.pc.state !== "none"
            x: Theme.space4
            y: 64
            width: parent.width - 2 * x
            name: "Place"
            options: [{ id: "phone", name: "This phone" }, { id: "computer", name: link.pc.waits > 0 ? "My computer (" + link.pc.waits + " waiting)" : "My computer" }]
            chosen: app.remote ? "computer" : "phone"
            onPicked: id => app.remote = id === "computer"
        }
        PhoneEntry {
            id: find
            x: Theme.space4
            y: places.visible ? 124 : 64
            width: parent.width - 2 * x
            radius: height / 2
            icon: "search"
            placeholder: "Search threads"
            active: app.typing && app.page === "list"
            marks: picker
            onTapped: app.typing = true
            onTextChanged: later.restart()
        }
        Timer { id: later; interval: 250; onTriggered: link.ask("find", { text: find.text }) }
        // How it stands with the computer
        Rectangle {
            id: news
            visible: app.remote && link.pc.state !== "on"
            x: Theme.space4
            y: find.y + 60
            width: parent.width - 2 * x
            height: visible ? newsText.height + 24 : 0
            radius: Theme.radiusLg
            color: Theme.c.surface
            border.width: 1
            border.color: Theme.c.border
            Text {
                id: newsText
                x: 14
                y: 12
                width: parent.width - 28 - (again.visible ? 92 : 0)
                wrapMode: Text.WordWrap
                text: link.pc.state === "away" ? (link.pc.name || "Your computer") + " is off or out of reach. You can read what was here" + (link.pc.seen > 0 ? " on " + Qt.formatDateTime(new Date(link.pc.seen * 1000), "d MMM, HH:mm") : "") + ". New messages wait and go when it is back."
                    : link.pc.state === "off" ? "AI Hub is switched off for this phone. On your computer, open Phone companion and switch it on."
                    : link.pc.state === "out" ? "Your computer no longer knows this phone. Forget it in Settings, then pair again." : ""
                color: Theme.c.fg
                font.family: Theme.font
                font.pixelSize: Theme.textMd
            }
            ObButton { id: again; visible: link.pc.state === "away" || link.pc.state === "off"; semanticId: "ai-wake"; anchors.right: parent.right; anchors.rightMargin: 8; anchors.verticalCenter: parent.verticalCenter; height: 48; text: "Look"; onClicked: link.ask("wake") }
        }
        PhoneAiList {
            id: threads
            y: find.y + 56 + (news.visible ? news.height + 12 : 4)
            width: parent.width
            height: parent.height - y - (keys.visible ? keys.height : 0)
            rows: app.remote ? link.computer : link.phone
            empty: link.find !== "" ? "Nothing with these words" : link.settled ? "Nothing is settled yet. Settle a thread when you are done with it: it leaves the list and stays here." : app.remote ? "No threads on your computer yet" : "No threads yet. Ask something."
            onOpened: r => app.open(r.id, app.remote)
            onHeld: r => app.threadMenu(r)
            onFolded: r => link.ask("fold", { id: r.id })
        }
        ObButton {
            visible: !keys.visible && !link.settled
            semanticId: "ai-new"
            anchors.right: parent.right
            anchors.rightMargin: Theme.space4
            anchors.bottom: parent.bottom
            anchors.bottomMargin: Theme.space4
            height: 56
            kind: "primary"
            text: "New thread"
            onClicked: app.start("")
        }
    }

    // ================= One thread
    Item {
        id: conversation
        visible: app.page === "thread"
        anchors.fill: parent
        PhoneAiHead {
            id: bar
            title: app.fresh ? "New thread" : link.head.title || ""
            sub: app.fresh ? (app.remote ? "On " + (link.pc.name || "your computer") : "On this phone") : (app.remote ? (link.pc.name || "Your computer") : "This phone") + " · " + (link.head.said || "") + (link.head.tokens ? " · " + link.head.tokens : "")
            tools: app.fresh ? [] : [{ id: "menu", name: "More", icon: "more" }, { id: "new", name: "New thread", icon: "edit" }]
            onBack: app.goBack()
            onTitled: if (!app.fresh) app.threadMenu(link.head)
            onUsed: id => { if (id === "new") app.start(""); else app.threadMenu(link.head); }
        }
        // Who answers, what applies, and what belongs to it
        Flickable {
            id: chips
            y: bar.height
            width: parent.width
            height: 52
            contentWidth: chipRow.width + 2 * Theme.space4
            clip: true
            Row {
                id: chipRow
                x: Theme.space4
                spacing: Theme.space2
                Repeater {
                    model: {
                        const h = link.head, out = h.changes === true && !app.fresh ? [{ id: "changes", name: "See changes", icon: "words" }] : [];
                        out.push({ id: "model", name: app.modelName + (app.remote ? "" : app.local ? " · local" : ""), icon: "spark" });
                        if (app.fresh) {
                            if (app.remote) out.push({ id: "project", name: app.project === "" ? (link.pc.no_project ? "No project" : "Choose a project") : app.project.split("/").pop(), icon: "folder" });
                            return out;
                        }
                        if (h.parent) out.push({ id: "parent", name: "From: " + h.parent.title, icon: "upward" });
                        if (h.kids && h.kids.length > 0) out.push({ id: "kids", name: h.kids.length + (h.kids.length === 1 ? " sub-thread" : " sub-threads"), icon: "branch" });
                        out.push({ id: "rules", name: h.rules && h.rules.length > 0 ? h.rules.length + (h.rules.length === 1 ? " rule" : " rules") : "Rules", icon: "words" });
                        if (h.project) out.push({ id: "", name: h.project, icon: "folder" });
                        return out;
                    }
                    delegate: Rectangle {
                        id: chip
                        required property var modelData
                        objectName: "ai-chip-" + modelData.id
                        Accessible.role: Accessible.Button
                        Accessible.name: modelData.name
                        Accessible.onPressAction: app.chip(chip.modelData.id)
                        width: Math.min(230, chipText.implicitWidth + 46)
                        height: 48
                        color: "transparent"
                        Rectangle { y: 6; width: parent.width; height: 36; radius: 18; color: chipMa.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : chip.modelData.id === "changes" ? Theme.alpha(Theme.c.accent, Theme.selectedAlpha) : Theme.c.surface; border.width: chip.modelData.id === "changes" ? 2 : 1; border.color: chip.modelData.id === "changes" ? Theme.focusRing : Theme.c.border }
                        Glyph { x: 12; y: 15; name: chip.modelData.icon; size: 18; ink: Theme.c.muted }
                        Text { id: chipText; x: 35; y: 14; width: Math.min(implicitWidth, chip.width - 46); elide: Text.ElideRight; text: chip.modelData.name; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textMd; font.weight: Font.Medium }
                        MouseArea { id: chipMa; anchors.fill: parent; onClicked: app.chip(chip.modelData.id) }
                    }
                }
            }
        }
        PhoneAiRows {
            id: talk
            visible: !app.fresh
            y: chips.y + chips.height
            width: parent.width
            height: foot.y - y
            marks: picker
            busy: app.busy
            sign: link.head.sign || ""
            canRetry: !app.busy && link.head.can_again === true && (!app.remote || link.pc.state === "on")
            onPressed: (what, row) => app.rowPressed(what, row)
        }
        // Nothing said yet
        Column {
            visible: app.fresh && !keys.visible
            x: Theme.space4
            y: chips.y + chips.height + 40
            width: parent.width - 2 * x
            spacing: Theme.space2
            Glyph { name: "spark"; size: 44; stroke: 1.25; ink: Theme.c.accent }
            Text { width: parent.width; topPadding: 4; bottomPadding: 10; wrapMode: Text.WordWrap; text: app.remote ? "What should your computer work on?" : "What can I help with?"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: 26; font.weight: Font.Bold }
            Repeater {
                model: app.remote ? ["Explain the structure of this project", "Run the tests and fix what fails"] : ["Plan a dinner from what is in my fridge", "Explain it to me like I am twelve: ", "Set a timer for 10 minutes", "What is on my screen?"]
                delegate: Rectangle {
                    id: idea
                    required property string modelData
                    objectName: "ai-idea"
                    Accessible.role: Accessible.Button
                    Accessible.name: modelData
                    Accessible.onPressAction: idea.use()
                    function use() { box.text = idea.modelData; app.typing = true; }
                    width: parent.width
                    height: 52
                    radius: Theme.radiusLg
                    color: ideaMa.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : Theme.c.surface
                    border.width: 1
                    border.color: Theme.c.border
                    Text { x: 16; anchors.verticalCenter: parent.verticalCenter; width: parent.width - 32; elide: Text.ElideRight; text: idea.modelData.trim().replace(/:$/, "…"); color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text }
                    MouseArea { id: ideaMa; anchors.fill: parent; onClicked: idea.use() }
                }
            }
            Text {
                width: parent.width
                topPadding: 8
                wrapMode: Text.WordWrap
                text: app.remote ? "It works on your computer, with its plans and its rules. What it changes stays in a copy until you apply it there."
                    : app.way.provider === "" ? "No AI is set up yet. Simple commands work without one." : app.local ? "What you write goes to your own computer and no further." : "What you write goes to Anthropic."
                color: Theme.c.muted
                font.family: Theme.font
                font.pixelSize: Theme.textSm
            }
            ObButton { visible: !app.remote && app.way.provider === ""; semanticId: "ai-setup-open"; kind: "primary"; height: Theme.controlH; text: "Set up"; onClicked: app.toSetup("choose") }
        }

        // ---- The box
        Rectangle {
            id: foot
            width: parent.width
            y: parent.height - height - (keys.visible ? keys.height : 0)
            height: box.height + 16 + (trayRow.visible ? 96 : 0) + (told.visible ? told.height + 8 : 0)
            color: Theme.c.bg
            Rectangle { width: parent.width; height: 1; color: Theme.c.border }
            Row {
                id: told
                visible: app.subFor !== "" || app.editing || link.tray.note !== "" || app.blocked !== ""
                x: Theme.space4
                y: 8
                width: parent.width - 2 * x
                height: 48
                Glyph { id: toldIcon; anchors.verticalCenter: parent.verticalCenter; name: app.subFor !== "" ? "branch" : app.editing ? "edit" : "info"; size: 18; ink: Theme.c.muted }
                Text {
                    anchors.verticalCenter: parent.verticalCenter
                    leftPadding: 10
                    width: parent.width - 18 - (subModel.visible ? subModel.width : 0) - 48
                    wrapMode: Text.WordWrap
                    maximumLineCount: 2
                    elide: Text.ElideRight
                    text: app.blocked !== "" ? app.blocked : link.tray.note !== "" ? link.tray.note : app.subFor !== "" ? "A new sub-thread. It reports back here when it is done." : "Changed and asked again. What came after it goes."
                    color: link.tray.note !== "" ? Theme.redText : Theme.c.fg
                    font.family: Theme.font
                    font.pixelSize: Theme.textSm
                }
                ObButton { id: subModel; visible: app.subFor !== "" && link.tray.note === ""; semanticId: "ai-sub-model"; height: 48; kind: "ghost"; text: app.modelName; onClicked: { app.pickFor = "sub"; app.openPicker(); } }
                Item {
                    objectName: "ai-told-close"
                    Accessible.role: Accessible.Button
                    Accessible.name: "Never mind"
                    Accessible.onPressAction: app.neverMind()
                    width: 48
                    height: 48
                    Glyph { anchors.centerIn: parent; name: "close"; size: 18; ink: Theme.c.muted }
                    MouseArea { anchors.fill: parent; onClicked: app.neverMind() }
                }
            }
            Row {
                id: trayRow
                visible: link.tray.files.length > 0 || link.tray.busy
                x: Theme.space3
                y: 8 + (told.visible ? told.height + 8 : 0)
                spacing: 8
                Repeater {
                    model: link.tray.files
                    delegate: PhoneAiFile { required property var modelData; required property int index; file: modelData; removable: true; onRemoved: link.ask("untray", { id: link.tray.ids[index] }) }
                }
                Text { visible: link.tray.busy; height: 84; verticalAlignment: Text.AlignVCenter; text: "Reading…"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd }
            }
            Item {
                id: plus
                objectName: "ai-attach"
                Accessible.role: Accessible.Button
                Accessible.name: "Attach a picture or a file"
                Accessible.onPressAction: app.chooseFile()
                x: 6
                anchors.bottom: parent.bottom
                anchors.bottomMargin: 8
                width: 48
                height: 48
                Glyph { anchors.centerIn: parent; name: "plus"; size: Theme.iconLg; ink: plusMa.pressed ? Theme.c.accent : Theme.c.fg }
                MouseArea { id: plusMa; anchors.fill: parent; onClicked: app.chooseFile() }
            }
            PhoneEntry {
                id: box
                x: 56
                anchors.bottom: parent.bottom
                anchors.bottomMargin: 8
                width: parent.width - 56 - 64
                radius: 24
                placeholder: app.blocked !== "" ? "Waits for you at your computer" : app.subFor !== "" ? "What should it do?" : app.busy ? "Your next message waits its turn" : "Message"
                most: 100000
                lines: 6
                active: app.typing && app.page === "thread"
                marks: picker
                onTapped: app.typing = true
            }
            Rectangle {
                id: go
                readonly property bool stops: app.busy && box.text.trim() === ""
                readonly property bool ready: box.text.trim() !== "" && !link.tray.busy
                objectName: go.stops ? "ai-stop" : "ai-send"
                Accessible.role: Accessible.Button
                Accessible.name: go.stops ? "Stop" : "Send"
                Accessible.onPressAction: go.press()
                function press() { if (go.stops) link.ask("cancel", { id: link.head.id, place: app.remote ? "computer" : "phone" }); else app.send(); }
                anchors.right: parent.right
                anchors.rightMargin: 8
                anchors.bottom: parent.bottom
                anchors.bottomMargin: 8
                width: 48
                height: 48
                radius: 24
                color: go.stops ? Theme.c.fg : go.ready ? (goMa.pressed ? Qt.darker(Theme.c.accent, 1.18) : Theme.c.accent) : Theme.c.surface
                Rectangle { visible: go.stops; anchors.centerIn: parent; width: 16; height: 16; radius: 3; color: Theme.c.bg }
                Glyph { visible: !go.stops; anchors.centerIn: parent; name: "send"; size: Theme.iconLg; stroke: 2.2; ink: go.ready ? Theme.onAccent : Theme.c.muted }
                MouseArea { id: goMa; anchors.fill: parent; onClicked: go.press() }
            }
        }
    }
    function neverMind() { if (app.editing) box.text = ""; app.subFor = ""; app.editing = false; link.ask("untray", { id: "" }); }
    function openPicker() { app.typing = false; app.picking = true; if (!app.remote) link.ask("ways", { find: true }); }
    function chip(id) {
        if (id === "changes") app.seeChanges(link.head.id);
        else if (id === "model" && app.blocked !== "") app.said(app.blocked);
        else if (id === "model") { app.pickFor = app.fresh ? "new" : "thread"; app.openPicker(); }
        else if (id === "project") app.sheet = { title: "Which project", what: "project", items: (link.pc.no_project ? [{ id: "none", name: "No project", icon: "chat" }] : []).concat(link.ways.projects.slice(0, 9).map(p => ({ id: p.path, name: p.name, icon: "folder" }))), note: link.ways.projects.length === 0 && !link.pc.no_project ? "This phone may not use any project yet. Add some in Phone companion, on your computer." : "" };
        else if (id === "parent") app.open(link.head.parent.id, app.remote);
        else if (id === "kids") { if (link.head.kids.length === 1) app.open(link.head.kids[0].id, app.remote); else { app.page = "list"; link.ask("close"); } }
        else if (id === "rules") rules.open = true;
    }
    function chooseFile() { app.typing = false; app.choosing = true; files.choosing = { title: "Attach", kinds: ["picture", "text", "pdf"], many: true }; }

    // ================= What applies in this thread
    Item {
        id: rules
        property bool open: false
        visible: rules.open && app.page === "thread"
        anchors.fill: parent
        Rectangle { anchors.fill: parent; color: Theme.c.bg }
        MouseArea { anchors.fill: parent }
        PhoneAiHead { id: rulesBar; title: "Rules in this thread"; onBack: rules.open = false }
        Flickable {
            y: rulesBar.height
            width: parent.width
            height: parent.height - y
            contentHeight: rulesCol.height + 32
            clip: true
            Column {
                id: rulesCol
                x: Theme.space4
                width: parent.width - 2 * x
                spacing: Theme.space3
                Repeater {
                    model: link.head.rules || []
                    delegate: Rectangle {
                        id: rule
                        required property var modelData
                        width: rulesCol.width
                        height: ruleText.height + 50
                        radius: Theme.radiusLg
                        color: Theme.c.surface
                        border.width: 1
                        border.color: Theme.c.border
                        Text { x: 14; y: 12; text: rule.modelData.scope === "global" ? "Every thread" : rule.modelData.scope === "group" ? "Group: " + rule.modelData.target : rule.modelData.own ? "This thread" : "From the thread above it"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
                        PhoneText { id: ruleText; x: 14; y: 36; width: parent.width - 28; text: rule.modelData.text; marks: picker }
                    }
                }
                Text { visible: (link.head.rules || []).length === 0; width: parent.width; wrapMode: Text.WordWrap; text: "None. Rules are a few lines that go along with every message, such as how long answers should be."; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.text }
                Text { visible: app.remote; width: parent.width; wrapMode: Text.WordWrap; text: link.head.ours === true ? "Rules for groups and for every thread are set on your computer." : "These rules are set on your computer."; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd }
                ObButton { visible: !app.remote || link.head.ours === true; semanticId: "ai-rules-thread"; width: parent.width; height: Theme.controlH; text: "Rules for this thread"; onClicked: { rules.open = false; app.rulesFor("thread", link.head.id, link.head.title); } }
                ObButton { visible: !app.remote && !!link.head.group; semanticId: "ai-rules-group"; width: parent.width; height: Theme.controlH; text: "Rules for the group " + (link.head.group || ""); onClicked: { rules.open = false; app.rulesFor("group", link.head.group, link.head.group); } }
                ObButton { visible: !app.remote; semanticId: "ai-rules-all"; width: parent.width; height: Theme.controlH; text: "Rules for every thread"; onClicked: { rules.open = false; app.rulesFor("global", "", ""); } }
            }
        }
    }

    // ================= Setting up, settings
    PhoneAiSetup {
        id: setup
        visible: app.page === "setup"
        anchors.fill: parent
        link: link_
        onSignIn: account => link.ask("sign-in", { account: account }, (r, asked) => { if (r.ok) app.signIn((r.folder !== "" ? "env CLAUDE_CONFIG_DIR=" + r.folder + " " : "") + r.bin + " auth login"); else app.said(r.error); })
        onTypeKey: app.form_({ id: "key", title: "Your Anthropic API key", note: "From platform.claude.com. It is checked right away.", hint: "sk-ant-...", hidden: true, kind: "password", yes: "Save and check" })
        onTypeAddress: app.form_({ id: "address", title: "Your computer's address", note: "Its Tailscale address and the port of the model server.", hint: "100.101.102.103:8080", kind: "url" })
        onTypeCode: app.form_({ id: "pair", title: "The pairing link", note: "From Phone companion on your computer. It is good for two minutes.", hint: "https://...", kind: "url", yes: "Pair" })
        onTypePassword: (user, wrong) => { app.form_({ id: "password", title: "Password of " + user, note: "The login password of " + user + " on your computer. It is locked for that computer before it leaves, and kept nowhere.", hidden: true, kind: "password", yes: "Pair" }); form.wrong = wrong; }
        onOpenLink: url => app.openLink(url)
        onFinished: { app.page = "list"; if (link.pc.state !== "none" && link.ways.first.provider === "") app.remote = true; else if (link.phone.length === 0) app.start(""); }
        onCloseRequested: app.page = setup.first ? "list" : "settings"
    }
    readonly property var link_: link
    PhoneAiMore {
        visible: app.page === "settings"
        anchors.fill: parent
        link: link_
        onAddWay: app.addWay()
        onPair: app.toSetup("pair")
        onRules: (scope, target, text) => app.rulesFor(scope, target, "")
        onDropPlan: way => app.sure = { words: "Remove " + way.label + " from this phone? Its sign-in here is deleted. The plan itself stays.", yes: "Remove", what: "drop-plan", more: { account: way.account } }
        onDeleteAll: app.sure = { words: "Delete every thread on this phone for good? This can't be undone. Threads on your computer stay.", yes: "Delete all", what: "delete-all", more: {} }
        onUnpair: app.sure = { words: "Forget your computer? The copies of its threads on this phone go, and messages that wait are dropped.", yes: "Forget", what: "unpair", more: {} }
        onAssistantSettings: app.assistantSettings()
        onCloseRequested: app.page = "list"
    }
    function addWay() {
        app.picking = false;
        if (link.ways.plans && link.ways.phone.some(w => w.provider === "claude-sub" && w.ready)) { app.sheet = null; app.addMore = true; return; }
        app.toSetup("choose");
    }
    property bool addMore: false

    PhoneAiPicker {
        visible: app.picking
        anchors.fill: parent
        list: app.list
        way: app.way
        remote: app.remote
        title: app.pickFor === "sub" ? "Who does the sub-thread" : "Who answers"
        onPicked: way => {
            if (app.pickFor === "new") app.newWay = way;
            else if (app.pickFor === "sub") app.subWay = way;
            else link.ask("switch", { id: link.head.id, place: app.remote ? "computer" : "phone", way: way });
        }
        onFix: (what, account) => app.fix(what, account)
        onMore: app.addWay()
        onCloseRequested: app.picking = false
    }

    // ================= What a thread on the computer changed
    PhoneAiChanges {
        id: changes
        anchors.fill: parent
        link: link_
        onApplyRequested: (id, files, project) => app.sure = { words: "Apply " + (files === 1 ? "this changed file" : "these " + files + " changed files") + (project !== "" ? " to " + project : "") + " on your computer?", yes: "Apply", no: "Not yet", what: "apply", more: { id: changes.thread, seen: id } }
        onDiscardRequested: app.sure = { words: "Throw these changes away? The project stays as it was, and what the thread did is lost.", yes: "Discard", what: "discard", more: { id: changes.thread } }
        onCloseRequested: changes.close()
    }
    Connections {
        target: link
        function onChangesChanged() {
            const c = link.changes, s = app.sure;
            // Done: there is nothing left to look at. And a question about other changes than those on the page is no question
            if (changes.visible && c !== null && c.thread === "") changes.thread = "";
            if (s !== null && s.what === "apply" && (c === null || c.id !== s.more.seen || !c.apply)) app.sure = null;
        }
    }

    TouchKeyboard {
        id: keys
        visible: app.typing && !changes.visible && !app.picking && form.ask === null && (app.page === "list" || app.page === "thread") && app.sheet === null && app.sure === null && !rules.visible
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        into: app.page === "list" ? find : box
        kind: app.page === "list" ? "search" : "text"
        lines: app.page === "thread"
        enter: app.page === "list" ? "search" : ""
        onKeyPressed: t => keys.into.type(t)
        onBackspacePressed: keys.into.erase()
        onEnterPressed: { if (app.page === "thread") box.type("\n"); else app.typing = false; }
        onHideRequested: app.typing = false
    }
    PhoneSelect { id: picker; keysH: keys.visible ? keys.height : 0 }

    PhoneAiForm { id: form; anchors.fill: parent; onDone: (ask, text) => app.formDone(ask, text); onCloseRequested: form.ask = null }
    Rectangle {
        visible: app.sheet !== null || app.addMore
        anchors.fill: parent
        color: Theme.alpha(Theme.c.bg, 0.6)
        PhoneSheet {
            anchors.fill: parent
            title: app.addMore ? "Add another" : app.sheet ? app.sheet.title : ""
            note: app.sheet && app.sheet.note ? app.sheet.note : ""
            items: app.addMore ? [{ id: "plan", name: "Another Claude plan", icon: "user" }, { id: "other", name: "Something else", icon: "plus" }] : app.sheet ? app.sheet.items : []
            onChosen: id => {
                if (!app.addMore) { app.sheetChosen(id); return; }
                app.addMore = false;
                if (id === "plan") app.form_({ id: "plan", title: "Another Claude plan", note: "It gets a sign-in of its own, beside the one you have.", hint: "Work", most: 30, yes: "Next" }); else app.toSetup("choose");
            }
            onCloseRequested: { app.sheet = null; app.addMore = false; }
        }
    }
    Rectangle { visible: app.sure !== null; anchors.fill: parent; color: Theme.alpha(Theme.c.bg, 0.6); MouseArea { anchors.fill: parent; onClicked: app.sure = null } }
    PhoneConfirm {
        visible: app.sure !== null
        question: app.sure ? app.sure.words : ""
        yes: app.sure ? app.sure.yes : ""
        no: app.sure && app.sure.no ? app.sure.no : "Keep"
        onConfirmed: { const s = app.sure; app.sure = null; link.ask(s.what, s.more); if (s.what === "delete") app.page = "list"; }
        onCancelled: app.sure = null
    }

    // ---- Files' own chooser
    PhoneFiles {
        id: files
        visible: app.choosing && app.shown
        anchors.fill: parent
        service: "aichooser"
        onChosen: paths => { app.choosing = false; link.ask("attach", { paths: paths }); }
        onCloseRequested: app.choosing = false
    }
}
