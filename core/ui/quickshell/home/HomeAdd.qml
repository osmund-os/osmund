import QtQuick
import qs.controls
import qs.theme
import "GridModel.js" as Rules
import "Widgets.js" as Widgets

// What can go on home: every widget, and the apps that aren't there yet.
Item {
    id: sheet
    required property var home
    readonly property var rows: {
        const out = [];
        if (!sheet.visible) return out;
        const said = field.text.toLowerCase();
        for (let i = 0; i < Widgets.LIST.length && sheet.only !== "app"; i++) {
            const w = Widgets.LIST[i];
            if (w.needs === "proc" && !HomeStore.canMeasure) continue;
            if (w.name.toLowerCase().indexOf(said) >= 0) out.push({ kind: "widget", id: w.id, name: w.name, glyph: w.glyph, note: "Widget" });
        }
        const apps = sheet.home.apps;
        for (let i = 0; i < apps.length && sheet.only !== "widget"; i++) {
            const a = apps[i];
            if (String(a.name).toLowerCase().indexOf(said) >= 0 && !sheet.home.isOnHome(String(a.id))) out.push({ kind: "app", id: String(a.id), name: a.name, icon: a.icon || "", glyph: a.glyph || "", note: "App" });
        }
        return out;
    }
    property string said: ""           // what came of the last one
    visible: false
    property string only: ""           // "app" or "widget"
    function show(only) { sheet.only = only || ""; field.text = ""; sheet.said = ""; sheet.visible = true; field.input.forceActiveFocus(); }
    function close() { sheet.visible = false; sheet.home.takeKeys(); }
    function add(row) {
        const done = row.kind === "widget" ? sheet.home.addWidget(row.id) : sheet.home.addApp(row.id);
        sheet.said = done ? row.name + " is on home" : "Home is full";
    }
    Rectangle { anchors.fill: parent; color: Theme.scrim }
    MouseArea { anchors.fill: parent; onClicked: sheet.close() }
    Rectangle {
        id: card
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        anchors.bottomMargin: sheet.home.overBottom + Theme.space3
        width: Math.min(parent.width - Theme.space4, Theme.panelWide)
        height: Math.min(parent.height - sheet.home.overTop - sheet.home.overBottom - Theme.space5, 560)
        radius: Theme.panelRadius(Theme.radiusLg)
        color: Theme.sheetBg
        border.width: 1
        border.color: Theme.c.border
        objectName: "home-add"
        Accessible.role: Accessible.Dialog
        Accessible.name: "Add to home"
        Keys.onEscapePressed: sheet.close()
        MouseArea { anchors.fill: parent }
        ObField { id: field; x: Theme.pad; y: Theme.pad; width: parent.width - 2 * Theme.pad; placeholder: sheet.only === "app" ? "Find an app" : sheet.only === "widget" ? "Find a widget" : "Find an app or widget"; semanticId: "home-add-search" }
        Flickable {
            id: scroll
            anchors.fill: parent
            anchors.margins: Theme.pad
            anchors.topMargin: Theme.pad + field.height + Theme.space2
            anchors.bottomMargin: Theme.pad + foot.height + Theme.space2
            contentHeight: col.height + Rules.roomUnder({ x: card.x + scroll.x, y: card.y + scroll.y, width: scroll.width, height: scroll.height }, sheet.home.pageHoles)
            clip: true
            Column {
                id: col
                width: scroll.width
                Repeater {
                    model: sheet.rows
                    delegate: Rectangle {
                        id: row
                        required property var modelData
                        width: col.width
                        height: Theme.rowH
                        radius: Theme.radiusMd
                        color: ma.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : ma.containsMouse ? Theme.alpha(Theme.c.fg, Theme.hoverAlpha) : "transparent"
                        activeFocusOnTab: true
                        Keys.onPressed: ev => { if (Theme.isActivate(ev)) { sheet.add(row.modelData); ev.accepted = true; } }
                        objectName: "home-add-" + row.modelData.kind + "-" + row.modelData.id
                        Accessible.role: Accessible.Button
                        Accessible.name: "Add " + row.modelData.name + ", " + row.modelData.note.toLowerCase()
                        Accessible.onPressAction: sheet.add(row.modelData)
                        FocusRing { gap: -Theme.focusWidth }
                        HomeIcon { id: pic; x: Theme.space2; anchors.verticalCenter: parent.verticalCenter; app: row.modelData; size: Theme.phone ? 34 : 24 }
                        Text { anchors.left: pic.right; anchors.leftMargin: Theme.space3; anchors.right: note.left; anchors.verticalCenter: parent.verticalCenter; elide: Text.ElideRight; text: row.modelData.name; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text }
                        Text { id: note; anchors.right: parent.right; anchors.rightMargin: Theme.space2; anchors.verticalCenter: parent.verticalCenter; text: row.modelData.note; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
                        MouseArea { id: ma; anchors.fill: parent; hoverEnabled: true; onClicked: sheet.add(row.modelData) }
                    }
                }
            }
        }
        Item {
            id: foot
            x: Theme.pad
            anchors.bottom: parent.bottom
            anchors.bottomMargin: Theme.pad
            width: parent.width - 2 * Theme.pad
            height: done.height
            Text { anchors.verticalCenter: parent.verticalCenter; anchors.left: parent.left; anchors.right: done.left; elide: Text.ElideRight; text: sheet.said; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd; Accessible.role: Accessible.StaticText; Accessible.name: sheet.said }
            ObButton { id: done; anchors.right: parent.right; text: "Done"; kind: "primary"; semanticId: "home-add-done"; onClicked: sheet.close() }
        }
    }
}
