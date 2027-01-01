import Quickshell
import Quickshell.Io
import QtQuick
import qs.controls
import qs.theme
import "PhoneMenu.js" as Menu
import "../overlays/SpotlightHelpers.js" as Spot

// The OSmund menu, as Super+Space opens it on a computer: the same file, sections, names and order, for a finger. One
// box searches everything. Sections open as pages, and Back undoes one thing at a time.
Item {
    id: menu
    objectName: "phone-menu"
    Accessible.role: Accessible.Pane
    Accessible.name: "Menu"
    property var home: null            // PhoneHome: the apps, and how to open one
    property var comms: null           // PhoneComms: contacts
    property var settings: []          // the rows of Settings
    property var getter: null          // PhoneGetter
    property var has: ({})             // pages that this phone has, for entries that wait for theirs
    property string file: Quickshell.env("OSMUND_MENU_FILE") || "/usr/share/obuntu/menu/obuntu-menu.json"
    // A live update brings only the shell's folder, so the same file comes in it
    readonly property string spare: Quickshell.env("OSMUND_MENU_SPARE") || "/usr/share/osmund/mobile/quickshell/menu/obuntu-menu.json"
    signal acted(var act)              // page, open, do, web: the session's to do
    signal settingRequested(string id)
    signal personRequested(int id)
    signal fileRequested(string path, bool folder)
    signal searchRequested(string words)
    signal askRequested(string words)
    signal said(string words)
    signal closeRequested()

    // ---- The file
    property var data_: null
    property int missing: 0
    readonly property bool broken: menu.data_ === null && menu.missing > 1
    function take(text) { try { menu.data_ = JSON.parse(text).menus; } catch (e) { menu.missing += 1; } }
    FileView { id: source; path: menu.file; printErrors: false; onLoaded: menu.take(text()); onLoadFailed: menu.missing += 1 }
    FileView { path: menu.spare; printErrors: false; onLoaded: if (menu.data_ === null) menu.take(text()); onLoadFailed: menu.missing += 1 }
    readonly property var tree: menu.data_ ? Menu.shape(menu.data_, menu.has) : ({})
    readonly property var entries: Menu.actions(menu.tree)

    // ---- Where we are
    property var stack: []             // sections, and { get, name } or "remove" at the end
    property bool typing: false
    readonly property var at: menu.stack.length > 0 ? menu.stack[menu.stack.length - 1] : "root"
    readonly property bool getting: typeof menu.at !== "string"
    readonly property bool removing: menu.at === "remove"
    readonly property string typed: find.text.trim()
    readonly property bool searching: menu.typed !== ""
    readonly property string title: menu.getting ? "Get apps" : menu.removing ? "Remove an app" : menu.tree[menu.at] ? menu.tree[menu.at].title : "Menu"

    function show(typing) { menu.stack = []; find.text = ""; menu.typing = typing === true; source.reload(); if (menu.getter) menu.getter.refresh(); list.toTop(); }
    function search(words) { menu.show(true); find.text = words; }
    function section(id) {
        menu.stack = id === "root" || !menu.tree[id] ? [] : [id];
        find.text = "";
        menu.typing = false;
    }
    function go(where) { menu.stack = menu.stack.concat([where]); find.text = ""; menu.typing = false; list.toTop(); }
    function goBack() {
        if (picker.box) { picker.end(); return true; }
        if (menu.typing) { menu.typing = false; return true; }
        if (find.text !== "") { find.text = ""; return true; }
        if (menu.stack.length > 0) { menu.stack = menu.stack.slice(0, -1); list.toTop(); return true; }
        return false;
    }
    onVisibleChanged: if (!menu.visible) { picker.end(); menu.typing = false; }

    // ---- Files, found by the engine of the Files app. It is asked when the typing pauses
    property var files: []
    property real filesStamp: 0
    property int filesPage: 0
    onTypedChanged: { menu.files = []; list.toTop(); if (menu.typed.length >= 2) filesTimer.restart(); else filesTimer.stop(); }
    Timer {
        id: filesTimer
        interval: 260
        onTriggered: { menu.filesPage += 1; filesLink.ask({ cmd: "search", page: menu.filesPage, path: Quickshell.env("HOME") || "", text: menu.typed }); }
    }
    PhoneFilesLink {
        id: filesLink
        page: "menu"
        onSaid: e => {
            if (e.e === "list" && e.page === menu.filesPage) menu.filesStamp = e.v;
            if ((e.e === "list" || e.e === "rows") && e.rows && (e.e === "list" ? e.page === menu.filesPage : e.v === menu.filesStamp && e.from === 0) && menu.typed.length >= 2)
                menu.files = e.rows.slice(0, 5).map(r => ({ name: String(r.n || ""), path: String(r.p || ""), folder: r.d === true, where: String(r.w || "") }));
        }
    }

    // ---- What the list shows
    readonly property var appList: menu.home ? menu.home.allAppsList : []
    readonly property var apps: menu.appList.map(a => ({ id: String(a.id), name: String(a.name), more: String(a.genericName || a.comment || ""), app: a }))
    readonly property var people: menu.comms && menu.searching ? menu.comms.search(menu.typed).slice(0, 4).map(c => ({ id: c.id, name: c.name, sub: c.numbers.length ? c.numbers[0].show : c.email, letter: c.letter === "#" ? c.name.charAt(0) : c.letter })) : []
    readonly property var rows: {
        if (menu.searching) return Menu.found(menu.typed, { apps: menu.apps, contacts: menu.people, settings: menu.settings, actions: menu.entries, files: menu.files, spot: Spot }).map(menu.drawn);
        if (menu.getting) return [];
        if (menu.removing) return menu.appList.filter(a => !a.glyph && !a.own).map(a => ({ key: "gone-" + a.id, kind: "gone", title: String(a.name), app: a, picture: menu.pictureOf(a), glyph: "apps" }));
        const m = menu.tree[menu.at];
        return m ? m.rows.map(r => menu.drawn({ key: "menu-" + r.id, kind: r.go ? "go" : "act", title: r.label, glyph: r.icon, act: r.act || null, go: r.go || "", more: !!r.go })) : [];
    }
    function pictureOf(a) { return a.glyph || !a.icon ? "" : String(a.icon).startsWith("/") ? "file://" + a.icon : (Quickshell.iconPath(a.icon, true) || ""); }
    function drawn(r) {
        if (r.kind === "app") return Object.assign({}, r, { glyph: r.app.glyph || "apps", picture: menu.pictureOf(r.app) });
        if (r.kind === "act" && r.act.kind === "get") {
            const j = menu.getter ? menu.getter.job : null;
            return Object.assign({}, r, { side: j && j.id === r.act.to ? (j.part > 0 ? Math.round(j.part * 100) + "%" : "Busy") : menu.getter && menu.getter.isHere(r.act.to) ? "Installed" : "" });
        }
        return r;
    }
    function open(r) {
        if (!r || r.head) return;
        if (r.kind === "go") menu.go(r.go);
        else if (r.kind === "app") menu.home.launch(r.app);
        else if (r.kind === "person") menu.personRequested(r.id);
        else if (r.kind === "set") menu.settingRequested(r.id);
        else if (r.kind === "file") menu.fileRequested(r.path, r.folder);
        else if (r.kind === "answer") { clip.copy(r.value); menu.said("Copied " + r.value); }
        else if (r.kind === "url") menu.acted({ kind: "web", to: r.url });
        else if (r.kind === "web") menu.searchRequested(r.words);
        else if (r.kind === "ask") menu.askRequested(r.words);
        else if (r.kind === "gone") menu.home.uninstallRequested(String(r.app.id), String(r.app.name));
        else if (r.act.kind === "get") menu.go({ get: r.act.to, name: r.title });
        else if (r.act.kind === "open" && r.act.to === "remove") menu.go("remove");
        else menu.acted(r.act);
    }

    PhoneBackdrop { visible: Theme.phoneIos; y: -Theme.phoneBarH; width: parent.width; height: parent.height + Theme.phoneBarH + Theme.phoneNavH }
    Rectangle { visible: Theme.phoneIos; anchors.fill: parent; color: Theme.phoneVeil }

    PhoneEntry {
        id: find
        x: 16
        y: 10
        width: parent.width - 32 - cancel.width - 10
        radius: Theme.phoneIos ? 14 : height / 2
        icon: "search"
        placeholder: "Search everything"
        active: menu.typing
        marks: picker
        onTapped: menu.typing = true
    }
    ObButton {
        id: cancel
        semanticId: "menu-close"
        anchors.right: parent.right
        anchors.rightMargin: 16
        y: 10
        height: Theme.controlH
        text: Theme.phoneIos ? "Cancel" : "Done"
        onClicked: menu.closeRequested()
    }
    Item {
        id: head
        visible: !menu.searching
        y: 68
        width: parent.width
        height: 56
        ObButton { id: back; semanticId: "menu-back"; visible: menu.stack.length > 0; x: 12; anchors.verticalCenter: parent.verticalCenter; height: Theme.controlH; kind: "ghost"; text: "Back"; onClicked: menu.goBack() }
        Text {
            x: back.visible ? back.x + back.width + 8 : 22
            width: parent.width - x - 20
            anchors.verticalCenter: parent.verticalCenter
            text: menu.title
            elide: Text.ElideRight
            color: Theme.c.fg
            font.family: Theme.font
            font.pixelSize: Theme.textXl
            font.weight: Font.Bold
            Accessible.role: Accessible.Heading
            Accessible.name: text
        }
    }
    PhoneRowList {
        id: list
        visible: !menu.getting || menu.searching
        y: head.visible ? 126 : 70
        width: parent.width
        height: parent.height - y - (menu.typing ? keys.height : 0)
        rowH: 64
        rows: menu.rows
        empty: menu.broken ? "The menu could not be read. All apps and Settings still work." : menu.removing ? "There is nothing to remove" : ""
        onOpened: row => menu.open(row)
        onHeld: row => { if (row.kind === "app") menu.home.menuRequested(String(row.app.id)); }
    }
    PhoneGet {
        id: getPage
        visible: menu.getting && !menu.searching
        y: 130
        width: parent.width
        height: parent.height - y
        getter: menu.getter
        app: menu.getting ? menu.at.get : ""
        name: menu.getting ? menu.at.name : ""
        onOpenRequested: known => { const a = menu.home.appNamed(known.file); if (known.file !== "" && a) menu.home.launch(a); else if (known.file === "") menu.acted({ kind: "open", to: "terminal" }); else menu.said("It will be among your apps in a moment"); }
        onHomeRequested: known => menu.said(menu.home.onHome(known.file) ? getPage.name + " is on home already" : menu.home.add(known.file) ? getPage.name + " is on home" : "Home is full. Remove an app first")
    }
    PhoneClip { id: clip }
    TouchKeyboard {
        id: keys
        visible: menu.typing
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        into: find
        kind: "search"
        onKeyPressed: t => find.type(t)
        onBackspacePressed: find.erase()
        // Enter opens the first one found
        onEnterPressed: { const f = Menu.first(menu.rows); if (menu.searching && f) menu.open(f); else menu.typing = false; }
        onHideRequested: menu.typing = false
    }
    PhoneSelect { id: picker; keysH: keys.visible ? keys.height : 0 }
}
