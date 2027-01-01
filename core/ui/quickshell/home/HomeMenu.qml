import QtQuick
import qs.controls
import qs.theme
import "GridModel.js" as Rules

// What holding a tile offers: open, another size, move, take off home, uninstall. On an empty part: add things.
// Uninstall only asks the page, which has the confirmation.
Item {
    id: menu
    required property var home
    property string key: ""
    property bool sizes: false         // the sizes are showing instead
    property bool partners: false      // or what an app can share a folder with
    property int at: 0
    property real spotX: 0
    property real spotY: 0
    readonly property bool inDock: menu.key.indexOf("dock:") === 0
    readonly property var item: menu.inDock ? { kind: "app", id: menu.key.slice(5) } : menu.key !== "" ? menu.home.tileNamed(menu.key) : null
    readonly property var rows: {
        const out = [];
        const it = menu.item;
        if (!it) return [{ id: "add", name: "Add apps" }, { id: "widgets", name: "Widgets" }, { id: "screen", name: "Add a screen" }, { id: "screens", name: "All screens" }, { id: "grids", name: "Grid size" }].concat(menu.home.emptyRows, [{ id: "usual", name: "Put the usual apps back" }]);
        if (menu.sizes) {
            const all = Rules.sizesFor(menu.home.across, menu.home.rows);
            for (let i = 0; i < all.length; i++) out.push({ id: "size-" + all[i].id, name: all[i].name + "  " + all[i].w + " × " + all[i].h, on: all[i].w === it.w && all[i].h === it.h });
            return out;
        }
        if (menu.partners) {
            const all = Rules.partners(menu.home.items, menu.key);
            for (let i = 0; i < all.length; i++) out.push({ id: "join-" + all[i].key, name: (all[i].kind === "folder" ? "Into " : "With ") + menu.home.nameOf(all[i]) });
            return out;
        }
        out.push({ id: "open", name: it.kind === "widget" ? "Open or edit" : "Open" });
        if (!menu.inDock) out.push({ id: "sizes", name: "Change size" });
        if (menu.inDock) out.push({ id: "undock", name: "Move to the page" });
        else {
            out.push({ id: "move", name: "Move" });
            if (Rules.partners(menu.home.items, menu.key).length > 0) out.push({ id: "partners", name: "Put in a folder" });
            if (it.kind === "app" && menu.home.dock.length < menu.home.dockRoom) out.push({ id: "dock", name: "Move to the dock" });
        }
        out.push({ id: "remove", name: "Remove from home" });
        if (it.kind === "app" && menu.home.canUninstall && menu.home.appNamed(it.id) && !menu.home.appNamed(it.id).glyph && !menu.home.appNamed(it.id).own) out.push({ id: "uninstall", name: "Uninstall…", danger: true });
        return out;
    }
    visible: false
    function show(key, x, y) {
        menu.key = key; menu.spotX = x + menu.home.pageX; menu.spotY = y + menu.home.pageY;
        menu.sizes = false; menu.partners = false; menu.at = 0;
        menu.visible = true;
        list.forceActiveFocus();
    }
    function close() { if (!menu.visible) return; menu.hide(); menu.home.handles.key = ""; menu.home.takeKeys(); }
    // Away, but the tile keeps its handles
    function hide() { menu.visible = false; }
    function choose(id) {
        const key = menu.key, it = menu.item, home = menu.home, inDock = menu.inDock;
        if (id === "sizes") { menu.sizes = true; menu.at = 0; return; }
        if (id === "partners") { menu.partners = true; menu.at = 0; return; }
        menu.close();
        if (id === "add") home.chooser.show("app");
        else if (id === "widgets") home.chooser.show("widget");
        else if (id === "screen") home.addScreen();
        else if (id === "screens") home.screens.show();
        else if (id === "grids") home.sizes.show();
        else if (id === "usual") home.putUsualBack();
        else if (!it) home.emptyChosen(id);
        else if (id.indexOf("join-") === 0) { if (home.keep(Rules.join(home.items, key, id.slice(5), "Folder"))) home.selected = id.slice(5); }
        else if (id === "open") home.openKey(key);
        else if (id === "move") home.startMoving(key);
        else if (id === "dock") home.keep(Rules.remove(home.items, key), Rules.dockPut(home.dock, it.id, 99, home.dockRoom));
        else if (id === "undock") home.keep(Rules.add(home.items, { kind: "app", id: it.id, w: 1, h: 1 }, home.across, home.rows, home.page, home.blocked), Rules.dockTake(home.dock, it.id));
        else if (id === "remove" && inDock) home.keep(home.items, Rules.dockTake(home.dock, it.id));
        else if (id === "remove") home.removeTile(key);
        else if (id === "uninstall") home.uninstallRequested(home.appNamed(it.id));
        else for (let i = 0; i < Rules.SIZES.length; i++) {
            const s = Rules.SIZES[i];
            if (id === "size-" + s.id) home.keep(Rules.resize(home.items, key, s.w, s.h, home.across, home.rows, home.blocked));
        }
    }
    function describe(): string {
        if (!menu.visible) return "closed";
        const out = [];
        for (let i = 0; i < menu.rows.length; i++) out.push(menu.rows[i].name);
        return out.join("; ");
    }

    MouseArea { anchors.fill: parent; acceptedButtons: Qt.LeftButton | Qt.RightButton; onClicked: menu.close() }
    Rectangle {
        id: list
        width: Math.min(menu.width - Theme.space4, Theme.phone ? 260 : 220)
        // Clear of dead patches too; when it's too high for that it scrolls
        readonly property int want: Math.min(rowsCol.height + Theme.space2, menu.home.pageArea.height)
        readonly property var spot: Rules.clearSpot(list.width, list.want, Math.max(Theme.space2, Math.min(menu.width - width - Theme.space2, menu.spotX - width / 2)), list.bestY, menu.home.pageHoles, { x: Theme.space2, y: menu.home.pageArea.y, width: menu.width - 2 * Theme.space2, height: menu.home.pageArea.height })
        height: list.spot.height
        x: list.spot.x
        y: list.spot.y
        // Under a tile, above it when there is no room, and clear of its handles either way
        readonly property var tile: menu.key !== "" && !menu.inDock ? menu.item : null
        readonly property int knob: Theme.phone ? 22 : 10
        readonly property int lowest: menu.height - menu.home.overBottom - list.want - Theme.space2
        readonly property int under: list.tile ? menu.home.pageY + menu.home.topY + (list.tile.y + list.tile.h) * menu.home.cellHigh + list.knob : menu.spotY + Theme.space3
        readonly property int above: list.tile ? menu.home.pageY + menu.home.topY + list.tile.y * menu.home.cellHigh - list.knob - list.want : list.lowest
        readonly property int bestY: Math.max(menu.home.overTop + Theme.space2, list.under <= list.lowest ? list.under : list.tile && list.above >= menu.home.overTop ? list.above : list.lowest)
        radius: Theme.menuRadius(Theme.radiusLg)
        color: Theme.sheetBg
        border.width: 1
        border.color: Theme.c.border
        objectName: "home-menu"
        Accessible.role: Accessible.PopupMenu
        Accessible.name: menu.item ? menu.home.nameOf(menu.item) : "Home"
        Keys.onPressed: ev => {
            const n = menu.rows.length;
            if (ev.key === Qt.Key_Down) menu.at = (menu.at + 1) % n;
            else if (ev.key === Qt.Key_Up) menu.at = (menu.at + n - 1) % n;
            else if (Theme.isActivate(ev)) { const row = menu.rows[menu.at]; if (row) menu.choose(row.id); }
            else if (ev.key === Qt.Key_Escape) menu.close();
            else return;
            ev.accepted = true;
        }
        MouseArea { anchors.fill: parent }
        Flickable {
            id: scroll
            anchors.fill: parent
            anchors.margins: Theme.space1
            contentHeight: rowsCol.height
            boundsBehavior: Flickable.StopAtBounds
            clip: true
            // The row the arrow keys are on stays in sight
            readonly property int atY: menu.at * Theme.rowH
            onAtYChanged: scroll.contentY = Math.max(0, Math.min(scroll.atY, Math.max(scroll.contentY, scroll.atY + Theme.rowH - scroll.height)))
        Column {
            id: rowsCol
            width: scroll.width
            Repeater {
                model: menu.rows
                delegate: Rectangle {
                    id: row
                    required property var modelData
                    required property int index
                    width: rowsCol.width
                    height: Theme.rowH
                    radius: Theme.radiusMd
                    color: rowMa.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : menu.at === row.index || rowMa.containsMouse ? Theme.alpha(Theme.c.fg, Theme.hoverAlpha) : "transparent"
                    objectName: "home-menu-" + row.modelData.id
                    Accessible.role: Accessible.MenuItem
                    Accessible.name: row.modelData.name + (row.modelData.on ? ", now" : "")
                    Accessible.onPressAction: menu.choose(row.modelData.id)
                    Text { anchors.verticalCenter: parent.verticalCenter; x: Theme.space3; text: row.modelData.name; color: row.modelData.danger ? Theme.c.red : Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text }
                    Glyph { visible: !!row.modelData.on; anchors.verticalCenter: parent.verticalCenter; anchors.right: parent.right; anchors.rightMargin: Theme.space3; name: "check"; size: Theme.icon }
                    MouseArea { id: rowMa; anchors.fill: parent; hoverEnabled: true; onClicked: menu.choose(row.modelData.id) }
                }
            }
        }
        }
    }
}
