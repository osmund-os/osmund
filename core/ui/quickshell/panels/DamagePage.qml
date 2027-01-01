import QtQuick
import qs.controls
import qs.theme
import "DamageMarks.js" as Marks

// Where the broken part of a screen is marked: the whole screen in one colour, painted on with a finger, a pen or a mouse.
// It fills its window. Who shows it says how big the screen is and what would be left (`measure`), and does the trying.
Item {
    id: page
    property int screenW: 480
    property int screenH: 1040
    property int topFree: 0            // a camera hole or a bar at the top the controls stay below
    property var measure: null         // (area, reach) => the part that would be left, as DisplaySafeArea works it out
    property bool open: false
    signal tryRequested(var area)
    signal said(string words)
    signal closeRequested()

    property var marks: Marks.blank(page.screenW, page.screenH)
    property var before: []            // for Undo
    property string choice: "clear"    // only what is marked, or all beside the good part
    property string tool: "brush"      // brush | point | line | erase
    property int brush: Theme.phone ? 50 : 24
    property bool upright: false       // the next line
    property string shade: "gray"
    property bool finding: false
    property bool atBottom: false      // where the controls are
    readonly property int reach: Theme.phone ? 36 : 14     // how near a touch has to be to take hold of something
    readonly property var colours: [ { id: "white", name: "White", ink: "white" }, { id: "red", name: "Red", ink: Qt.rgba(1, 0, 0, 1) }, { id: "green", name: "Green", ink: Qt.rgba(0, 1, 0, 1) },
        { id: "blue", name: "Blue", ink: Qt.rgba(0, 0, 1, 1) }, { id: "black", name: "Black", ink: "black" }, { id: "gray", name: "Mid grey", ink: Qt.rgba(0.5, 0.5, 0.5, 1) } ]
    readonly property color ground: page.finding ? "black" : page.colours.find(c => c.id === page.shade).ink
    readonly property var zones: Marks.zones(page.marks)
    readonly property bool empty: page.zones.length === 0
    // Worked out when the finger lifts, not at each move
    property var part: ({ x: 0, y: 0, width: page.screenW, height: page.screenH, clamped: false, kept: [] })
    property var calm: page.part       // where the controls of this page can be, which is never on a mark
    readonly property bool usable: !page.part.clamped
    readonly property int stays: Math.floor(100 * (page.part.width * page.part.height - page.part.kept.reduce((n, k) => n + k.width * k.height, 0)) / (page.screenW * page.screenH))
    readonly property var area: ({ enabled: !page.empty, insets: {}, dead_zones: page.zones, choice: page.choice })

    function start(kept, choice) {
        page.marks = Marks.read(kept, page.screenW, page.screenH);
        page.choice = choice;
        page.before = [];
        page.tool = page.marks.lines.length > 0 ? "line" : page.marks.points.length > 0 ? "point" : "brush";
        page.atBottom = false;
        page.finding = false;
        page.weigh();
    }
    function weigh() {
        if (!page.measure) return;
        const area = { enabled: true, insets: {}, dead_zones: Marks.zones(page.marks), choice: page.choice };
        page.part = page.measure(area, "");
        page.calm = page.measure(area, "spot");
    }
    function change(marks) { page.before = page.before.slice(-29).concat([page.marks]); page.marks = marks; page.weigh(); }
    function undo() {
        if (page.before.length === 0) return;
        page.marks = page.before[page.before.length - 1];
        page.before = page.before.slice(0, -1);
        page.weigh();
    }
    function clear() { page.change(Marks.blank(page.screenW, page.screenH)); }
    function quick(id) {
        const w = page.screenW, h = page.screenH, half = Math.round(h / 2), side = 80, m = Marks.blank(w, h);
        const painted = id === "bottom" ? Marks.paint(m, 0, half, w, h - half, true) : id === "left" ? Marks.paint(m, 0, 0, side, h, true) : id === "right" ? Marks.paint(m, w - side, 0, side, h, true) : Marks.paint(m, 0, 0, w, half, true);
        page.change(Marks.copyOf(painted, { lines: page.marks.lines, points: page.marks.points }));
    }
    function nudge(dx, dy) { page.change(page.tool === "line" ? Marks.moveLine(page.marks, dx, dy) : Marks.movePoint(page.marks, dx, dy)); }
    function resize() { page.change(page.tool === "line" ? Marks.sizeLine(page.marks) : Marks.sizePoint(page.marks)); }
    function tryOut() {
        if (!page.usable) { page.said("Too little of the screen is left. Mark less"); return; }
        page.tryRequested(page.area);
    }

    Accessible.role: Accessible.Pane
    Accessible.name: "Mark the damaged part"
    Rectangle { anchors.fill: parent; color: page.ground }

    // A white band goes slowly over black, down and then across. What stays dark in it, or lit beside it, is broken
    Rectangle {
        id: band
        visible: page.finding
        property real way: 0           // 0 to 1 down, 1 to 2 across
        x: band.way > 1 ? (band.way - 1) * page.width : 0
        y: band.way > 1 ? 0 : band.way * page.height
        width: band.way > 1 ? 24 : page.width
        height: band.way > 1 ? page.height : 24
        color: "white"
        NumberAnimation on way { running: page.finding && page.open; from: 0; to: 2; duration: 24000; loops: Animation.Infinite }
    }
    Repeater {
        model: page.zones
        delegate: Rectangle {
            required property var modelData
            x: modelData.x
            y: modelData.y
            width: modelData.width
            height: modelData.height
            color: page.finding || page.shade !== "red" && page.shade !== "gray" ? Theme.c.red : "black"
            opacity: 0.6
        }
    }
    // What is left to live in
    Rectangle {
        visible: page.usable && !page.empty && !page.finding
        x: page.part.x + 2
        y: page.part.y + 2
        width: page.part.width - 4
        height: page.part.height - 4
        radius: Theme.radiusLg
        color: "transparent"
        border.width: 3
        border.color: page.shade === "green" || page.shade === "white" ? "black" : Theme.c.green
    }
    // A small point is hard to see again: a ring round the one the buttons mean
    Rectangle {
        readonly property var on: page.tool === "point" && page.marks.points.length > 0 ? page.marks.points[page.marks.points.length - 1] : null
        visible: on !== null
        width: on ? on.size + 24 : 0
        height: width
        radius: width / 2
        x: on ? on.x - 12 : 0
        y: on ? on.y - 12 : 0
        color: "transparent"
        border.width: 2
        border.color: page.shade === "red" ? "white" : Theme.c.red
    }
    MouseArea {
        id: canvas
        objectName: "damage-canvas"
        anchors.fill: parent
        hoverEnabled: !Theme.phone
        property real lastX: 0
        property real lastY: 0
        property real goneX: 0         // moved, but less than a whole point so far
        property real goneY: 0
        property var from: null
        onPressed: m => {
            canvas.from = page.marks;
            canvas.lastX = m.x; canvas.lastY = m.y; canvas.goneX = 0; canvas.goneY = 0;
            page.marks = page.tool === "brush" ? Marks.stroke(page.marks, m.x, m.y, m.x, m.y, page.brush, true) : page.tool === "erase" ? Marks.erase(page.marks, m.x, m.y, page.brush, page.reach)
                : page.tool === "line" ? Marks.touchLine(page.marks, m.x, m.y, page.upright, page.reach) : Marks.touchPoint(page.marks, m.x, m.y, page.reach);
        }
        onPositionChanged: m => {
            if (!canvas.pressed) return;
            const dx = m.x - canvas.lastX, dy = m.y - canvas.lastY;
            if (page.tool === "brush") page.marks = Marks.stroke(page.marks, canvas.lastX, canvas.lastY, m.x, m.y, page.brush, true);
            else if (page.tool === "erase") page.marks = Marks.erase(Marks.stroke(page.marks, canvas.lastX, canvas.lastY, m.x, m.y, page.brush, false), m.x, m.y, page.brush, 2);
            else {
                // By as much as the finger moves, so the finger needn't hide it
                canvas.goneX += dx; canvas.goneY += dy;
                const wx = Math.round(canvas.goneX), wy = Math.round(canvas.goneY);
                if (wx !== 0 || wy !== 0) { canvas.goneX -= wx; canvas.goneY -= wy; page.marks = page.tool === "line" ? Marks.moveLine(page.marks, wx, wy) : Marks.movePoint(page.marks, wx, wy); }
            }
            canvas.lastX = m.x; canvas.lastY = m.y;
        }
        onReleased: m => canvas.done()
        onCanceled: canvas.done()
        function done() { if (canvas.from) page.before = page.before.slice(-29).concat([canvas.from]); canvas.from = null; page.weigh(); }
        // The size of the brush, for a mouse: a finger sees what it paints
        Rectangle { visible: canvas.containsMouse && !Theme.phone && (page.tool === "brush" || page.tool === "erase"); x: canvas.mouseX - width / 2; y: canvas.mouseY - height / 2; width: page.brush; height: page.brush; color: "transparent"; border.width: 1; border.color: page.shade === "red" ? "white" : Theme.c.red }
    }

    // The controls, always in the good part, and out of the way of the finger. Fewer while looking for dead pixels
    Rectangle {
        id: card
        readonly property var room: page.usable ? page.calm : { x: 0, y: 0, width: page.screenW, height: page.screenH, kept: [] }
        readonly property var line: { const k = room.kept.find(k => k.kind === "line"); return k ? k.round : null; }
        readonly property int roof: Math.max(room.y + 8, page.topFree)
        readonly property int highY: line && line.y < roof + height && line.y + line.height > roof ? line.y + line.height + 8 : roof
        readonly property int lowY: { const y = room.y + room.height - height - 8; return line && line.y < y + height && line.y + line.height > y ? line.y - height - 8 : y; }
        objectName: "damage-controls"
        width: Math.min(room.width - 16, 456)
        height: tools.height + 16
        x: room.x + Math.round((room.width - width) / 2)
        y: page.atBottom ? lowY : highY
        opacity: canvas.pressed ? 0.3 : 1
        radius: Theme.panelRadius(Theme.radiusLg)
        color: Theme.c.bg
        border.width: 1
        border.color: Theme.panelBorder
        MouseArea { anchors.fill: parent }
        Column {
            id: tools
            x: 8
            y: 8
            width: parent.width - 16
            spacing: 6
            readonly property int third: Math.floor((width - 12) / 3)
            Item {
                width: parent.width
                height: Theme.controlH
                ObButton { semanticId: "damage-cancel"; width: 80; height: Theme.controlH; kind: "ghost"; text: "Cancel"; onClicked: page.closeRequested() }
                Text {
                    x: 82
                    width: parent.width - 164
                    height: parent.height
                    horizontalAlignment: Text.AlignHCenter
                    verticalAlignment: Text.AlignVCenter
                    wrapMode: Text.WordWrap
                    maximumLineCount: 2
                    text: !page.usable ? "Too little is left" : page.empty ? "Mark what is broken" : page.stays + "% stays in use"
                    color: page.usable ? Theme.c.fg : Theme.redText
                    font.family: Theme.font
                    font.pixelSize: Theme.textMd
                    font.weight: Font.DemiBold
                }
                ObButton { semanticId: "damage-try"; anchors.right: parent.right; width: 80; height: Theme.controlH; kind: "primary"; enabled_: page.usable; text: "Try it"; onClicked: page.tryOut() }
            }
            PhoneChoice { name: "Tool"; width: parent.width; options: [ { id: "brush", name: "Brush" }, { id: "point", name: "Point" }, { id: "line", name: "Line" }, { id: "erase", name: "Erase" } ]; chosen: page.tool; onPicked: id => page.tool = id }
            Row {
                width: parent.width
                spacing: 6
                ObButton { semanticId: "damage-undo"; width: tools.third; height: Theme.controlH; enabled_: page.before.length > 0; text: "Undo"; onClicked: page.undo() }
                ObButton { semanticId: "damage-clear"; width: tools.third; height: Theme.controlH; enabled_: !page.empty; text: "Clear"; onClicked: page.clear() }
                ObButton { semanticId: "damage-move"; width: tools.third; height: Theme.controlH; text: page.atBottom ? "Move up" : "Move down"; onClicked: page.atBottom = !page.atBottom }
            }
            Row {
                id: swatches
                width: parent.width
                Repeater {
                    model: page.colours
                    delegate: Item {
                        id: swatch
                        required property var modelData
                        objectName: "damage-colour-" + modelData.id
                        Accessible.role: Accessible.RadioButton
                        Accessible.name: "Test colour, " + modelData.name
                        Accessible.checked: page.shade === modelData.id && !page.finding
                        Accessible.onPressAction: swatch.pick()
                        function pick() { page.shade = swatch.modelData.id; page.finding = false; }
                        width: Math.floor(swatches.width / 7)
                        height: Theme.controlH
                        Rectangle { anchors.centerIn: parent; width: Math.min(44, swatch.width - 6); height: Theme.controlH - 8; radius: Theme.radiusMd; color: swatch.modelData.ink; border.width: page.shade === swatch.modelData.id && !page.finding ? 4 : 1; border.color: page.shade === swatch.modelData.id && !page.finding ? Theme.focusRing : Theme.c.muted }
                        MouseArea { anchors.fill: parent; onClicked: swatch.pick() }
                    }
                }
                ObButton { semanticId: "damage-find"; width: Math.floor(swatches.width / 7); height: Theme.controlH; kind: page.finding ? "primary" : "secondary"; text: "Find"; accessibleName: "Find dead pixels: a white band goes over black"; onClicked: page.finding = !page.finding }
            }
            PhoneChoice {
                visible: page.tool === "brush" || page.tool === "erase"
                name: "Size"
                width: parent.width
                options: [ { id: 4, name: "Fine" }, { id: 12, name: "Thin" }, { id: 24, name: "Medium" }, { id: 50, name: "Wide" } ]
                chosen: page.brush
                onPicked: id => page.brush = id
            }
            // Halves and sides at one tap
            Grid {
                id: quicks
                visible: page.tool === "brush" && !page.finding
                width: parent.width
                columns: Theme.phone ? 2 : 4
                spacing: 6
                Repeater {
                    model: [ { id: "bottom", name: "Bottom half" }, { id: "top", name: "Top half" }, { id: "left", name: "Left side" }, { id: "right", name: "Right side" } ]
                    delegate: ObButton { required property var modelData; semanticId: "damage-" + modelData.id; width: Math.floor((quicks.width - (quicks.columns - 1) * 6) / quicks.columns); height: Theme.controlH; text: modelData.name; onClicked: page.quick(modelData.id) }
                }
            }
            ObButton { visible: Theme.phone && page.tool === "brush" && !page.finding; semanticId: "damage-onehand"; width: parent.width; height: Theme.controlH; text: "One-handed: lower half"; onClicked: page.quick("onehand") }
            PhoneChoice { visible: page.tool === "line"; name: "Direction"; width: parent.width; options: [ { id: false, name: "Across" }, { id: true, name: "Up and down" } ]; chosen: page.upright; onPicked: id => page.upright = id }
            // A line or a point, to the point
            Row {
                visible: page.tool === "line" || page.tool === "point"
                width: parent.width
                spacing: 6
                readonly property bool there: page.tool === "line" ? page.marks.lines.length > 0 : page.marks.points.length > 0
                readonly property int each: Math.floor((width - 24) / 5)
                id: steps
                ObButton { semanticId: "damage-line-left"; width: steps.each; height: Theme.controlH; enabled_: steps.there; text: "Left"; onClicked: page.nudge(-1, 0) }
                ObButton { semanticId: "damage-line-up"; width: steps.each; height: Theme.controlH; enabled_: steps.there; text: "Up"; onClicked: page.nudge(0, -1) }
                ObButton { semanticId: "damage-line-down"; width: steps.each; height: Theme.controlH; enabled_: steps.there; text: "Down"; onClicked: page.nudge(0, 1) }
                ObButton { semanticId: "damage-line-right"; width: steps.each; height: Theme.controlH; enabled_: steps.there; text: "Right"; onClicked: page.nudge(1, 0) }
                ObButton { semanticId: "damage-line-thicker"; width: steps.each; height: Theme.controlH; enabled_: steps.there; text: "Size"; onClicked: page.resize() }
            }
            Text {
                visible: page.tool === "line" || page.tool === "point"
                width: parent.width
                height: 34
                verticalAlignment: Text.AlignVCenter
                text: {
                    const l = page.marks.lines[page.marks.lines.length - 1], p = page.marks.points[page.marks.points.length - 1];
                    if (page.tool === "line") return l ? "At " + l.at + ", " + l.thick + " thick. Move it until it covers the line." : "Touch the screen where the line is, then move it.";
                    return p ? p.size + " wide. Move it until it covers the dead pixel." : "Touch near the dead pixel, then move the point onto it.";
                }
                color: Theme.c.muted
                font.family: Theme.font
                font.pixelSize: Theme.textSm
                wrapMode: Text.WordWrap
            }
            // Jordan: "We should be able to just sort the dead pixel, not half"
            PhoneChoice {
                visible: !page.empty && !page.finding
                name: "Lose"
                width: parent.width
                options: [ { id: "clear", name: "Just what is marked" }, { id: "beside", name: "All beside the good part" } ]
                chosen: page.choice
                onPicked: id => { page.choice = id; page.weigh(); }
            }
            Text {
                visible: !page.empty && !page.finding && page.choice === "clear" && page.stays < 75 && page.part.kept.length > 0
                width: parent.width
                text: "A lot is marked. Apps can't move round it: using only the good part may be easier."
                color: Theme.c.muted
                font.family: Theme.font
                font.pixelSize: Theme.textSm
                wrapMode: Text.WordWrap
            }
        }
    }
}
