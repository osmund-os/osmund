import QtQuick
import qs.controls
import qs.theme
import "GridModel.js" as Rules

// How many cells the grid has. Each size shows on the page at once, above this low bar; only "Keep" keeps it,
// a tap beside the bar or Back brings the old one back.
Item {
    id: sheet
    required property var home
    readonly property var sizes: sheet.visible ? Rules.gridsFor(sheet.home.width, sheet.home.fullHeight - sheet.home.extras, sheet.home.usualSize) : []
    visible: false
    function show() { sheet.visible = true; bar.forceActiveFocus(); }
    function close() { if (!sheet.visible) return; sheet.visible = false; sheet.home.trySize(null); sheet.home.takeKeys(); }
    function choose(i) { if (sheet.sizes[i]) sheet.home.trySize(sheet.sizes[i]); }
    function keep() { sheet.home.keepSize(); sheet.close(); }
    function isNow(s) { return s.columns === sheet.home.across && s.rows === sheet.home.rows; }
    function step(by) { for (let i = 0; i < sheet.sizes.length; i++) if (sheet.isNow(sheet.sizes[i])) { sheet.choose(Math.max(0, Math.min(sheet.sizes.length - 1, i + by))); return; } }
    MouseArea { anchors.fill: parent; onClicked: sheet.close() }
    Rectangle {
        id: bar
        // As low as it goes, clear of dead patches
        readonly property var spot: Rules.clearSpot(bar.width, bar.height, (sheet.width - bar.width) / 2, sheet.height, sheet.home.pageHoles, sheet.home.pageArea)
        x: bar.spot.x
        y: bar.spot.y
        width: Math.min(parent.width - Theme.space4, Theme.panelWide)
        height: inside.height + 2 * Theme.space3
        radius: Theme.panelRadius(Theme.radiusLg)
        color: Theme.sheetBg
        border.width: 1
        border.color: Theme.c.border
        objectName: "home-sizes"
        Accessible.role: Accessible.Dialog
        Accessible.name: "Grid size"
        Keys.onPressed: ev => {
            if (ev.key === Qt.Key_Left) sheet.step(-1);
            else if (ev.key === Qt.Key_Right) sheet.step(1);
            else if (ev.key === Qt.Key_Escape) sheet.close();
            else if (Theme.isActivate(ev)) sheet.keep();
            else return;
            ev.accepted = true;
        }
        MouseArea { anchors.fill: parent }
        Column {
            id: inside
            x: Theme.space3
            y: Theme.space3
            width: parent.width - 2 * Theme.space3
            spacing: Theme.space2
            Flow {
                width: parent.width
                spacing: Theme.space2
                Repeater {
                    model: sheet.sizes
                    delegate: ObButton {
                        required property var modelData
                        required property int index
                        text: modelData.columns + " × " + modelData.rows
                        accessibleName: modelData.columns + " columns, " + modelData.rows + " rows" + (sheet.isNow(modelData) ? ", now" : "")
                        kind: sheet.isNow(modelData) ? "primary" : "secondary"
                        semanticId: "home-size-" + modelData.columns + "x" + modelData.rows
                        onClicked: sheet.choose(index)
                    }
                }
            }
            ObButton { anchors.right: parent.right; text: "Keep this size"; semanticId: "home-size-keep"; onClicked: sheet.keep() }
        }
    }
}
