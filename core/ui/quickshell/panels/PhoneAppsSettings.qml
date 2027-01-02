import QtQuick
import qs.controls
import qs.panels
import qs.theme
import "AndroidWords.js" as Words

// Settings, Apps: every app on the phone, and a page for each Android app with its storage, files, what it
// may do and what it did. The other apps open the same short menu as on home.
Rectangle {
    id: page
    objectName: "phone-apps-settings"
    Accessible.role: Accessible.Pane
    Accessible.name: "Apps"
    color: Theme.c.bg
    property var droid: null
    property var comms: null
    property var apps: []              // every app on the phone: { id, name, icon, glyph, own }
    signal closeRequested()
    signal openRequested(var app)
    signal menuRequested(string id)

    property string pkg: ""            // the app whose page is open
    property var list: []              // Android apps, from the helper
    property var app: null
    property var perms: []
    property var storage: ({ mode: "own", shared: [], write: false })
    property var uses: []              // { id, at }, newest first
    property string wrong: ""
    property string note: ""           // what just changed
    property string restart: ""        // why the app must start again
    property bool busy: false
    property bool straight: false      // opened from elsewhere: Back leaves
    readonly property string name: page.app ? Words.nameOf(page.app) : "App"
    readonly property bool active: page.droid !== null && page.pkg !== "" && page.droid.isRunning(page.pkg)
    readonly property var ours: page.perms.filter(p => p.asked_for !== false && p.id !== "files")

    function bytes(a) { return Words.size((Number(a.app_size) || 0) + (Number(a.data_size) || 0)); }
    readonly property var rows: page.apps.slice().sort((a, b) => String(a.name).localeCompare(String(b.name))).map(a => {
        const id = String(a.id), mine = id.indexOf("android.") === 0 ? page.list.find(x => "android." + x.package === id) || null : null;
        return { id: id, name: Words.clean(a.name, 40), icon: a.icon || "", glyph: a.glyph || "", android: id.indexOf("android.") === 0,
            sub: id.indexOf("android.") === 0 ? "Android" + (mine ? ", " + page.bytes(mine) : "") : a.glyph || a.own ? "Part of OSmund" : "" };
    })

    onVisibleChanged: { if (page.visible) page.refresh(); else { picker.want = null; page.sheet = null; page.sure = null; } }
    Connections { target: page.droid; function onChanged() { if (page.visible) page.refresh(); } }
    function refresh() {
        if (!page.droid) return;
        page.droid.look();
        page.droid.ask({ cmd: "list" }, r => { if (r.ok) page.list = r.apps; });
        if (page.pkg !== "") page.load();
    }
    function show(pkg, straight) { page.pkg = pkg; page.straight = straight; page.app = page.list.find(a => a.package === pkg) || null; page.perms = []; page.uses = []; page.storage = { mode: "own", shared: [], write: false }; page.wrong = ""; page.note = ""; page.restart = ""; scroll.contentY = 0; page.load(); }
    function load() {
        page.droid.ask({ cmd: "app", package: page.pkg }, (r, asked) => {
            if (asked.package !== page.pkg) return;
            if (!r.ok) { page.wrong = Words.wrong(r); return; }
            page.wrong = "";
            page.app = r.app;
            page.storage = r.storage || page.storage;
            page.setPerms(r.permissions || []);
            if (r.log) page.uses = r.log.slice(0, 20).map(x => ({ id: x.id, at: x.at }));
        });
    }
    function setPerms(all) {
        page.perms = all;
        page.uses = all.filter(p => p.last_used > 0).map(p => ({ id: p.id, at: p.last_used })).sort((a, b) => b.at - a.at);
    }
    function goBack() {
        if (picker.goBack()) return true;
        if (people.visible) { people.visible = false; return true; }
        if (page.sheet) { page.sheet = null; return true; }
        if (page.sure) { page.sure = null; return true; }
        if (page.pkg !== "" && !page.straight) { page.pkg = ""; page.app = null; return true; }
        page.pkg = "";
        page.straight = false;
        return false;
    }

    // ---- Changing things. The page says at once what came of it
    function change(request, words, then) {
        if (page.busy) return;
        page.busy = true;
        page.note = "";
        page.droid.ask(Object.assign({ package: page.pkg }, request, { words: words }), (r, asked) => {
            page.busy = false;
            if (asked.package !== page.pkg) return;
            if (!r.ok) { page.note = Words.wrong(r); page.load(); return; }
            page.note = asked.words;
            if (r.permissions) page.setPerms(r.permissions);
            if (r.storage) page.storage = r.storage;
            page.restart = r.restart === true && page.active ? page.name + " sees this after it has started again." : "";
            if (asked.cmd === "clear-data" || asked.cmd === "stop") page.load();
        });
    }
    function setPermission(id, to) {
        const say = Words.ask(id), words = { no: page.name + " can't " + say.wants + " any more.", off: say.name + " is off for " + page.name + ".", on: say.name + " is on for " + page.name + ".", ask: page.name + " asks you each time.",
            "while-using": page.name + " can " + say.wants + " while it is on screen.", always: page.name + " can " + say.wants + " at any time, also when you don't see it.", none: page.name + " sees none of your contacts.", chosen: page.name + " sees only the people you choose." };
        page.change({ cmd: "permission-set", id: id, state: to }, words[to] || "Changed.");
    }
    function setMode(mode, write) {
        page.change({ cmd: "storage-set", mode: mode, write: write }, mode === "own" ? page.name + " sees none of your files any more." : mode === "chosen" ? page.name + " sees only what you choose." : write ? page.name + " can see, change and delete all your files." : page.name + " can see all your files.");
    }
    // Several at once go one after the other
    property var adding: []
    property int added: 0
    property string addWrong: ""
    function share(paths) { page.adding = paths; page.added = 0; page.addWrong = ""; page.note = ""; page.nextShare(); }
    function nextShare() {
        if (page.adding.length === 0) {
            page.busy = false;
            page.note = (page.added > 0 ? page.name + " can now read " + (page.added === 1 ? "1 more thing." : page.added + " more things.") : "") + (page.addWrong !== "" ? (page.added > 0 ? " " : "") + page.addWrong : "");
            return;
        }
        page.busy = true;
        page.droid.ask({ cmd: "storage-share", package: page.pkg, path: page.adding[0], write: false }, (r, asked) => {
            if (asked.package !== page.pkg) { page.busy = false; page.adding = []; return; }
            if (r.ok) { page.added += 1; page.storage = r.storage; if (r.restart === true && page.active) page.restart = page.name + " sees this after it has started again."; }
            else page.addWrong = "“" + Words.clean(Words.lastPart(asked.path), 40) + "” is not shared. " + Words.wrong(r);
            page.adding = page.adding.slice(1);
            page.nextShare();
        });
    }

    property var sheet: null           // { kind, title, note, items }
    property var sure: null            // { words, yes, request, done }
    function pickPermission(p) {
        const say = Words.ask(p.id);
        page.sheet = { kind: "perm", id: p.id, title: say.name, note: say.means, items: (p.choices || []).map(c => ({ id: c, name: Words.stateName(c), icon: c === p.state ? "check" : "" }))
            .concat(p.id === "contacts" && p.state === "chosen" ? [{ id: "people", name: "Choose the people", icon: "user" }] : []) };
    }
    function sheetChosen(what) {
        const s = page.sheet;
        page.sheet = null;
        if (s.kind === "remove") {
            if (what === "no") return;
            page.change({ cmd: "uninstall", keep_data: what === "keep" }, "Uninstalling " + page.name + ".");
        } else if (what === "people") people.visible = true;
        else { page.setPermission(s.id, what); if (s.id === "contacts" && what === "chosen") people.visible = true; }
    }
    // Uninstalled from here or from home: its page has nothing to show any more
    Connections { target: page.droid; function onFinished(job) { if (job.what === "uninstall" && job.state === "done" && job.package === page.pkg) { page.pkg = ""; page.app = null; page.straight = false; } } }

    // ================ What it looks like
    Item {
        id: head
        width: parent.width
        height: 64
        Item {
            width: 52
            height: 64
            objectName: "apps-back"
            Accessible.role: Accessible.Button
            Accessible.name: "Back"
            Accessible.onPressAction: backMa.go()
            Glyph { anchors.centerIn: parent; name: "back"; size: 26; ink: Theme.phoneIos ? Theme.c.accent : Theme.c.fg }
            MouseArea { id: backMa; anchors.fill: parent; function go() { if (!page.goBack()) page.closeRequested(); } onClicked: backMa.go() }
        }
        Text { x: 54; anchors.verticalCenter: parent.verticalCenter; width: parent.width - x - Theme.space4; elide: Text.ElideRight; text: page.pkg === "" ? "Apps" : page.name; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textXl; font.weight: Theme.phoneAndroid ? Font.Medium : Font.Bold }
    }

    // ---- Every app
    Flickable {
        visible: page.pkg === ""
        y: head.height
        width: parent.width
        height: parent.height - y
        contentHeight: every.height + Theme.space5
        clip: true
        Column {
            id: every
            x: Theme.space4
            width: parent.width - 2 * x
            spacing: Theme.space3
            PhoneNotice { visible: page.droid !== null && !page.droid.here && page.droid.system !== ""; objectName: "apps-no-android"; title: Words.MISSING; text: page.droid && page.droid.systemText !== "" ? page.droid.systemText : Words.NEEDED }
            Rectangle {
                width: parent.width
                height: names.height
                radius: Theme.radiusLg
                color: Theme.c.surface
                border.width: Theme.phoneOsmund ? 1 : 0
                border.color: Theme.c.border
                Column {
                    id: names
                    width: parent.width
                    Repeater {
                        model: page.pkg === "" && page.visible ? page.rows : []
                        delegate: Item {
                            id: row
                            required property var modelData
                            required property int index
                            function go() { if (row.modelData.android) page.show(row.modelData.id.slice(8), false); else page.menuRequested(row.modelData.id); }
                            objectName: "approw-" + modelData.id
                            Accessible.role: Accessible.Button
                            Accessible.name: modelData.name + (modelData.sub ? ", " + modelData.sub : "")
                            Accessible.onPressAction: row.go()
                            width: names.width
                            height: 64
                            Rectangle { anchors.fill: parent; anchors.margins: 4; radius: Theme.radius; color: rowMa.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : "transparent" }
                            Rectangle { visible: row.index > 0; x: 68; width: parent.width - x; height: 1; color: Theme.c.border }
                            PhoneAndroidIcon { x: 14; anchors.verticalCenter: parent.verticalCenter; size: 40; name: row.modelData.name; icon: row.modelData.icon; glyph: row.modelData.glyph }
                            Text { x: 68; y: row.modelData.sub ? 12 : Math.round((parent.height - height) / 2); width: parent.width - x - 40; elide: Text.ElideRight; text: row.modelData.name; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.Medium }
                            Text { visible: !!row.modelData.sub; x: 68; y: 35; width: parent.width - x - 40; elide: Text.ElideRight; text: row.modelData.sub; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
                            Glyph { anchors.right: parent.right; anchors.rightMargin: 14; anchors.verticalCenter: parent.verticalCenter; name: row.modelData.android ? "next" : "dots"; stroke: row.modelData.android ? 1.75 : 3; size: Theme.iconSm; ink: Theme.c.muted }
                            MouseArea { id: rowMa; anchors.fill: parent; onClicked: row.go() }
                        }
                    }
                }
            }
        }
    }

    // ---- One app
    Flickable {
        id: scroll
        visible: page.pkg !== ""
        y: head.height
        width: parent.width
        height: parent.height - y
        contentHeight: one.height + Theme.space5
        clip: true
        Column {
            id: one
            x: Theme.space4
            width: parent.width - 2 * x
            spacing: Theme.space3
            Item {
                width: parent.width
                height: 72
                PhoneAndroidIcon { size: 64; y: 4; name: page.name; icon: page.app ? page.app.icon || "" : "" }
                Text { x: 80; y: 14; width: parent.width - x; elide: Text.ElideRight; text: page.app ? "Version " + Words.clean(page.app.version, 24) : ""; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text }
                Text { x: 80; y: 38; width: parent.width - x; elide: Text.ElideMiddle; text: "Android, " + Words.clean(page.pkg, 120); textFormat: Text.PlainText; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
            }
            Row {
                width: parent.width
                spacing: Theme.space2
                readonly property real each: Math.floor((width - Theme.space2) / 2)
                ObButton { semanticId: "app-open"; width: parent.each; height: Theme.controlH; kind: "primary"; text: "Open"; enabled_: page.app !== null; onClicked: page.openRequested({ id: "android." + page.pkg, name: page.name, icon: page.app.icon || "" }) }
                ObButton { semanticId: "app-stop"; width: parent.each; height: Theme.controlH; text: page.active ? "Stop" : "Not running"; enabled_: page.active; onClicked: page.change({ cmd: "stop" }, page.name + " has stopped.") }
            }
            PhoneNotice { visible: page.wrong !== ""; objectName: "app-wrong"; kind: "careful"; text: page.wrong }

            Text { text: "Storage"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
            Item {
                width: parent.width
                height: 52
                Text { y: 4; text: page.app ? Words.size((Number(page.app.app_size) || 0) + (Number(page.app.data_size) || 0)) : ""; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textLg; font.weight: Font.DemiBold }
                Text { y: 30; text: page.app ? "App " + Words.size(page.app.app_size) + ", what it keeps " + Words.size(page.app.data_size) : ""; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
                ObButton { semanticId: "app-clear"; anchors.right: parent.right; y: 2; height: Theme.controlH; text: "Clear data"; enabled_: page.app !== null; onClicked: page.sure = { words: "Clear everything " + page.name + " keeps? You will be signed out, and it forgets what it may do. Your own files stay.", yes: "Clear", request: { cmd: "clear-data" }, done: page.name + " is as new." } }
            }

            Text { text: "Which files it gets"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
            PhoneStorageChoice {
                width: parent.width
                app: page.name
                mode: page.storage.mode
                shared: page.storage.shared || []
                allWrite: page.storage.write === true
                busy: page.busy
                onModePicked: (mode, write) => page.setMode(mode, write)
                onItemChanged: (path, write) => page.change({ cmd: "storage-share", path: path, write: write }, page.name + (write ? " can change “" : " can only read “") + Words.clean(Words.lastPart(path), 40) + "”.")
                onItemRemoved: path => page.change({ cmd: "storage-unshare", path: path }, page.name + " can't see “" + Words.clean(Words.lastPart(path), 40) + "” any more.")
                onAddRequested: picker.want = ({ title: "Choose what to share", many: true, folders: true })
            }

            Text { text: "What it may do"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
            Text { visible: page.ours.length === 0; width: parent.width; text: page.app ? "It asks for nothing that needs your say." : ""; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text }
            Rectangle {
                visible: page.ours.length > 0
                width: parent.width
                height: may.height
                radius: Theme.radiusLg
                color: Theme.c.surface
                border.width: Theme.phoneOsmund ? 1 : 0
                border.color: Theme.c.border
                Column {
                    id: may
                    width: parent.width
                    Repeater {
                        model: page.ours
                        delegate: Item {
                            id: perm
                            required property var modelData
                            required property int index
                            readonly property var say: Words.ask(modelData.id)
                            readonly property bool flip: Words.isSwitch(modelData)
                            function go() { if (page.busy) return; if (perm.flip) page.setPermission(perm.modelData.id, perm.modelData.state === "on" ? "off" : "on"); else page.pickPermission(perm.modelData); }
                            objectName: "perm-" + modelData.id
                            Accessible.role: perm.flip ? Accessible.CheckBox : Accessible.Button
                            Accessible.name: say.name + ", " + Words.stateName(modelData.state)
                            Accessible.checked: modelData.state === "on"
                            Accessible.onPressAction: perm.go()
                            width: may.width
                            height: 64
                            Rectangle { anchors.fill: parent; anchors.margins: 4; radius: Theme.radius; color: permMa.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : "transparent" }
                            Rectangle { visible: perm.index > 0; x: 52; width: parent.width - x; height: 1; color: Theme.c.border }
                            Glyph { x: 16; anchors.verticalCenter: parent.verticalCenter; name: perm.say.icon; size: Theme.iconLg; ink: Theme.c.fg }
                            Text { x: 52; y: 12; width: parent.width - x - 76; elide: Text.ElideRight; text: perm.say.name; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text }
                            Text { x: 52; y: 35; width: parent.width - x - 76; elide: Text.ElideRight; text: Words.stateName(perm.modelData.state); textFormat: Text.PlainText; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
                            ObToggle { visible: perm.flip; anchors.right: parent.right; anchors.rightMargin: 14; anchors.verticalCenter: parent.verticalCenter; width: Theme.phoneSwitchW; height: Theme.phoneSwitchH; checked: perm.modelData.state === "on" }
                            Glyph { visible: !perm.flip; anchors.right: parent.right; anchors.rightMargin: 14; anchors.verticalCenter: parent.verticalCenter; name: "next"; size: Theme.iconSm; ink: Theme.c.muted }
                            MouseArea { id: permMa; anchors.fill: parent; onClicked: perm.go() }
                        }
                    }
                }
            }
            Text { visible: page.ours.length > 0; width: parent.width; wrapMode: Text.WordWrap; text: "The camera, microphone and location switches in quick settings win over all of these."; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd }

            Text { text: "What it used"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
            Text { visible: page.uses.length === 0; text: "Nothing yet"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text }
            Repeater {
                model: page.uses
                delegate: Item {
                    required property var modelData
                    width: one.width
                    height: 32
                    Glyph { x: 2; anchors.verticalCenter: parent.verticalCenter; name: Words.ask(modelData.id).icon; size: Theme.icon; ink: Theme.c.muted }
                    Text { x: 36; anchors.verticalCenter: parent.verticalCenter; text: Words.ask(modelData.id).name; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text }
                    Text { anchors.right: parent.right; anchors.verticalCenter: parent.verticalCenter; text: Words.when(modelData.at, Date.now()); color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd }
                }
            }
            Text { visible: page.app !== null; text: "Who made it"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
            Text { visible: page.app !== null; width: parent.width; wrapMode: Text.Wrap; text: page.app ? "It says “" + (Words.signerName(page.app.signer) || "nothing") + "”\nFingerprint " + Words.fingerprint(page.app.signer) : ""; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textMd }
            ObButton { semanticId: "app-uninstall"; width: parent.width; height: 52; kind: "danger"; text: "Uninstall"; enabled_: page.app !== null; onClicked: page.sheet = { kind: "remove", title: "Uninstall " + page.name + "?", note: "What it keeps in its own storage goes too, unless you keep it for next time. Your own files stay.", items: [{ id: "all", name: "Uninstall", icon: "trash", danger: true }, { id: "keep", name: "Uninstall, keep its files", icon: "folder" }, { id: "no", name: "Don't uninstall", icon: "close" }] } }
            Item { width: 1; height: said.visible ? said.height : 0 }
        }
    }

    // What just changed, where the eye is
    Rectangle {
        id: said
        visible: (page.note !== "" || page.restart !== "") && page.pkg !== ""
        objectName: "app-note"
        x: Theme.space3
        width: parent.width - 2 * x
        height: inside.height + 2 * Theme.space3
        anchors.bottom: parent.bottom
        anchors.bottomMargin: Theme.space3
        radius: Theme.radiusLg
        color: Theme.c.surface
        border.width: 1
        border.color: Theme.c.border
        Accessible.role: Accessible.StaticText
        Accessible.name: page.note + (page.restart !== "" ? " " + page.restart : "")
        MouseArea { anchors.fill: parent; onClicked: { page.note = ""; page.restart = ""; } }
        Column {
            id: inside
            x: Theme.space4
            y: Theme.space3
            width: parent.width - 2 * x
            spacing: Theme.space2
            Text { visible: page.note !== ""; width: parent.width; wrapMode: Text.Wrap; text: page.note; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textMd }
            Text { visible: page.restart !== ""; width: parent.width; wrapMode: Text.Wrap; text: page.restart; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textMd }
            ObButton { visible: page.restart !== ""; semanticId: "app-restart"; width: parent.width; height: Theme.controlH; kind: "primary"; text: "Start it again now"; onClicked: { page.restart = ""; page.droid.ask({ cmd: "stop", package: page.pkg }, null); page.openRequested({ id: "android." + page.pkg, name: page.name, icon: page.app ? page.app.icon || "" : "" }); } }
        }
        Timer { interval: 7000; running: page.note !== "" && page.restart === ""; onTriggered: page.note = "" }
    }

    Rectangle { visible: page.sheet !== null || page.sure !== null; anchors.fill: parent; color: Theme.alpha(Theme.c.bg, 0.6); MouseArea { anchors.fill: parent; onClicked: page.goBack() } }
    PhoneSheet { visible: page.sheet !== null; anchors.fill: parent; title: page.sheet ? page.sheet.title : ""; note: page.sheet ? page.sheet.note : ""; items: page.sheet ? page.sheet.items : []; onChosen: id => page.sheetChosen(id); onCloseRequested: page.sheet = null }
    PhoneConfirm { visible: page.sure !== null; question: page.sure ? page.sure.words : ""; yes: page.sure ? page.sure.yes : ""; onCancelled: page.sure = null; onConfirmed: { const s = page.sure; page.sure = null; page.change(s.request, s.done); } }
    PhonePickPeople {
        id: people
        visible: false
        anchors.fill: parent
        comms: page.comms
        many: true
        title: "Who " + page.name + " sees"
        onPicked: ids => { people.visible = false; page.change({ cmd: "contacts-set", ids: ids }, page.name + " sees " + (ids.length === 1 ? "1 person." : ids.length + " people.")); }
        onClosed: people.visible = false
    }
    PhonePickFiles {
        id: picker
        anchors.fill: parent
        note: page.name + " gets only what you choose. Tap a file, or hold a folder, to choose it."
        onClosed: picker.want = null
        onChosen: (paths, folders) => { picker.want = null; page.share(paths.filter(p => !Words.isMarked(p))); }
    }
}
