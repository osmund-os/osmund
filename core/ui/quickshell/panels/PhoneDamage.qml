import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import QtQuick
import qs.controls
import qs.theme
import "GesturePhysics.js" as GesturePhysics

// A screen that is broken in part. This holds the black windows over what is broken; the page where the bad part is marked with a finger; and the question that takes a
// change back unless someone says they can see it. What is marked is kept by DisplaySafeArea.
Scope {
    id: damage
    property bool locked: false
    property bool open: false
    property bool asking: false
    signal said(string words)
    signal home()
    signal back()
    onLockedChanged: if (damage.locked) damage.open = false
    onOpenChanged: damage.tellButtons()
    onAskingChanged: damage.tellButtons()

    // ---- What is marked, in squares of ten points: a row of "0" and "1" for each, and thin lines to the point
    readonly property int cell: 10
    readonly property int across: Math.ceil(DisplaySafeArea.screenW / damage.cell)
    readonly property int down: Math.ceil(DisplaySafeArea.screenH / damage.cell)
    property var rows: []
    property var lines: []             // { y, height }
    property var before: []            // for Undo
    property string lineChoice: "clear"
    property string tool: "brush"      // brush | line | erase
    property string shade: "gray"
    property bool atBottom: false      // where the controls are
    readonly property var colours: [ { id: "white", name: "White", ink: "white" }, { id: "red", name: "Red", ink: Qt.rgba(1, 0, 0, 1) }, { id: "green", name: "Green", ink: Qt.rgba(0, 1, 0, 1) },
        { id: "blue", name: "Blue", ink: Qt.rgba(0, 0, 1, 1) }, { id: "black", name: "Black", ink: "black" }, { id: "gray", name: "Mid grey", ink: Qt.rgba(0.5, 0.5, 0.5, 1) } ]
    readonly property color ground: damage.colours.find(c => c.id === damage.shade).ink
    readonly property var boxes: damage.boxesOf(damage.rows)
    readonly property var zones: damage.boxes.concat(damage.lines.map(l => ({ x: 0, y: l.y, width: DisplaySafeArea.screenW, height: l.height })))
    // Worked out when the finger lifts, not at each move
    property var part: ({ x: 0, y: 0, width: DisplaySafeArea.screenW, height: DisplaySafeArea.screenH, clamped: false, kept: [] })
    // Where the controls of this page can be, which is never on a patch
    property var calm: damage.part
    readonly property int left_: Math.floor(100 * (damage.part.width * damage.part.height - damage.part.kept.reduce((n, k) => n + k.width * k.height, 0)) / (DisplaySafeArea.screenW * DisplaySafeArea.screenH))

    function row(from, to) { return "0".repeat(from) + "1".repeat(to - from) + "0".repeat(damage.across - to); }
    function fill(x, y, wide, tall) {
        const a = Math.max(0, Math.floor(x / damage.cell)), b = Math.min(damage.across, Math.ceil((x + wide) / damage.cell));
        const out = [];
        for (let r = 0; r < damage.down; r++) out.push(r >= Math.floor(y / damage.cell) && r < Math.ceil((y + tall) / damage.cell) ? damage.row(a, b) : damage.row(0, 0));
        return out;
    }
    // Rows that are the same become one box
    function boxesOf(rows) {
        const out = [];
        let from = 0;
        for (let r = 1; r <= rows.length; r++) {
            if (r < rows.length && rows[r] === rows[from]) continue;
            let a = rows[from].indexOf("1");
            while (a >= 0) {
                let b = rows[from].indexOf("0", a);
                if (b < 0) b = damage.across;
                const x = a * damage.cell, y = from * damage.cell;
                out.push({ x: x, y: y, width: Math.min(DisplaySafeArea.screenW, b * damage.cell) - x, height: Math.min(DisplaySafeArea.screenH, r * damage.cell) - y });
                a = rows[from].indexOf("1", b);
            }
            from = r;
        }
        return out;
    }
    function start() {
        const s = DisplaySafeArea.saved, thin = z => z.x === 0 && z.width >= DisplaySafeArea.screenW && z.height <= 40;
        let rows = damage.fill(0, 0, 0, 0);
        for (let i = 0; i < s.dead_zones.length; i++) {
            const z = s.dead_zones[i];
            if (!thin(z)) rows = damage.joined(rows, damage.fill(z.x, z.y, z.width, z.height));
        }
        damage.rows = rows;
        damage.lines = s.dead_zones.filter(thin).map(z => ({ y: z.y, height: z.height }));
        damage.lineChoice = s.choice;
        damage.before = [];
        damage.tool = damage.lines.length > 0 ? "line" : "brush";
        damage.atBottom = false;
        damage.weigh();
        damage.open = true;
    }
    function joined(a, b) { return a.map((r, i) => { if (b[i].indexOf("1") < 0) return r; const f = b[i].indexOf("1"), t = b[i].lastIndexOf("1") + 1; return r.slice(0, f) + "1".repeat(t - f) + r.slice(t); }); }
    function weigh() {
        const area = { enabled: true, insets: {}, dead_zones: damage.zones, choice: damage.lineChoice };
        damage.part = DisplaySafeArea.measure(area, "", 0);
        damage.calm = DisplaySafeArea.measure(area, "spot", 0);
    }
    function remember() { damage.before = damage.before.slice(-29).concat([{ rows: damage.rows, lines: damage.lines }]); }
    function undo() {
        if (damage.before.length === 0) return;
        const b = damage.before[damage.before.length - 1];
        damage.before = damage.before.slice(0, -1);
        damage.rows = b.rows;
        damage.lines = b.lines;
        damage.weigh();
    }
    function clear() { damage.remember(); damage.rows = damage.fill(0, 0, 0, 0); damage.lines = []; damage.weigh(); }
    function quick(id) {
        const w = DisplaySafeArea.screenW, h = DisplaySafeArea.screenH, half = Math.round(h / 2), side = 80;
        damage.remember();
        damage.rows = id === "bottom" ? damage.fill(0, half, w, h - half) : id === "left" ? damage.fill(0, 0, side, h) : id === "right" ? damage.fill(w - side, 0, side, h) : damage.fill(0, 0, w, half);
        damage.weigh();
    }
    // Five squares across: about a fingertip
    function dab(x, y, on) {
        const a = Math.max(0, Math.floor(x / damage.cell) - 2), b = Math.min(damage.across, a + 5), mid = Math.floor(y / damage.cell);
        if (b <= a) return;
        damage.rows = damage.rows.map((r, i) => i < mid - 2 || i > mid + 2 ? r : r.slice(0, a) + (on ? "1" : "0").repeat(b - a) + r.slice(b));
    }
    property int held: -1              // the line under the finger
    function lineAt(y) { return damage.lines.findIndex(l => Math.abs(l.y + l.height / 2 - y) < 36); }
    function moveLine(which, y) { damage.lines = damage.lines.map((l, i) => i === which ? { y: Math.max(0, Math.min(DisplaySafeArea.screenH - l.height, Math.round(y))), height: l.height } : l); }
    // Up, Down and Thicker mean the line put down last
    function nudge(by) { damage.remember(); damage.moveLine(damage.lines.length - 1, damage.lines[damage.lines.length - 1].y + by); damage.weigh(); }
    function thicker() { damage.remember(); damage.lines = damage.lines.map((l, i) => i === damage.lines.length - 1 ? { y: l.y, height: l.height >= 20 ? 4 : l.height + 4 } : l); damage.weigh(); }

    // ---- Trying it out
    readonly property bool usable: !damage.part.clamped
    property real until: 0
    property int seconds: 15
    function tryOut() {
        if (!damage.usable) { damage.said("Too little of the screen is left. Mark less"); return; }
        DisplaySafeArea.trying = { enabled: damage.zones.length > 0, insets: {}, dead_zones: damage.zones, choice: damage.lineChoice, touch_works: DisplaySafeArea.saved.touch_works };
        damage.until = Date.now() + 15000;
        damage.seconds = 15;
        damage.asking = true;
        damage.open = false;
    }
    function yes() {
        if (!damage.asking) return;
        const kept = DisplaySafeArea.trying;
        damage.asking = false;
        DisplaySafeArea.trying = null;
        if (kept) DisplaySafeArea.keep(kept);
        damage.said("Kept. The pull-down turns it on and off");
    }
    function no() {
        if (!damage.asking) return;
        damage.asking = false;
        DisplaySafeArea.trying = null;
        damage.said("The screen is as it was");
    }
    Timer {
        interval: 200
        running: damage.asking
        repeat: true
        onTriggered: { damage.seconds = Math.max(0, Math.ceil((damage.until - Date.now()) / 1000)); if (damage.seconds === 0) damage.no(); }
    }
    // One press, from the pull-down or a side button
    function flip() {
        damage.asking = false;
        damage.open = false;
        DisplaySafeArea.flip();
        damage.said(!DisplaySafeArea.saved.enabled ? "The whole screen is in use" : DisplaySafeArea.part.clamped ? "Too little of the screen is left. Mark less" : "Only the good part is in use");
    }

    // ---- The side buttons answer too, for when the broken part is where the controls are. osmund-mobile-keys looks
    // at this file; it only counts for a few seconds, so a shell that ends never leaves the power button without its job
    function tellButtons() { askFile.setText(JSON.stringify({ until: damage.open || damage.asking ? Date.now() + 5000 : 0 }) + "\n"); nudgeFile.reload(); }
    FileView { id: askFile; path: Quickshell.env("XDG_RUNTIME_DIR") + "/ask.json"; printErrors: false }
    FileView { id: nudgeFile; path: "/dev/null"; printErrors: false }
    Timer { interval: 2000; running: damage.open || damage.asking; repeat: true; onTriggered: damage.tellButtons() }
    function button(name) {
        if (damage.asking) { if (name === "power") damage.no(); else damage.yes(); }
        else if (!damage.open) return;
        else if (name === "power") damage.open = false;
        else if (name === "up") damage.tryOut();
        else damage.atBottom = !damage.atBottom;
    }

    // ---- The bad part, in black
    Variants {
        model: ["top", "bottom", "left", "right"]
        PanelWindow {
            id: mask
            required property string modelData
            readonly property int deep: modelData === "top" ? DisplaySafeArea.top : modelData === "bottom" ? DisplaySafeArea.bottom : modelData === "left" ? DisplaySafeArea.left : DisplaySafeArea.right
            visible: deep > 0
            anchors { top: modelData !== "bottom"; bottom: modelData !== "top"; left: modelData !== "right"; right: modelData !== "left" }
            implicitWidth: Math.max(1, deep)
            implicitHeight: Math.max(1, deep)
            exclusionMode: ExclusionMode.Ignore
            WlrLayershell.namespace: "osmund-dead-zone"
            WlrLayershell.layer: WlrLayer.Overlay
            color: "black"
            // Nothing here opens or presses anything. Where touch still works it can be let do the gestures
            MouseArea {
                objectName: "dead-zone-" + mask.modelData
                Accessible.role: Accessible.Pane
                Accessible.name: "Broken part of the screen"
                anchors.fill: parent
                preventStealing: true
                property real fromX: 0
                property real fromY: 0
                onPressed: m => { fromX = m.x; fromY = m.y; }
                onReleased: m => {
                    if (!DisplaySafeArea.now.touch_works || damage.locked) return;
                    const up = fromY - m.y, side = Math.abs(m.x - fromX);
                    if (up > 60 && up > side) damage.home();
                    else if (side > 60 && side > Math.abs(up)) damage.back();
                }
            }
        }
    }

    // A patch, a line or a spot inside the part: black just where it was painted, over everything, and out of the way of
    // the finger. Small ones let a tap through, or one dead pixel would swallow it
    Variants {
        model: DisplaySafeArea.pieces
        PanelWindow {
            id: patch
            required property var modelData
            anchors { top: true; left: true }
            margins { left: modelData.round.x; top: modelData.round.y }
            implicitWidth: modelData.round.width
            implicitHeight: modelData.round.height
            exclusionMode: ExclusionMode.Ignore
            WlrLayershell.namespace: "osmund-dead-patch"
            WlrLayershell.layer: WlrLayer.Overlay
            color: "transparent"
            mask: Region {}
            Item {
                objectName: "dead-patch-" + patch.modelData.kind
                Accessible.role: Accessible.Pane
                Accessible.name: "Broken part of the screen"
                anchors.fill: parent
                Repeater {
                    model: patch.modelData.rects
                    delegate: Rectangle { required property var modelData; x: modelData.x - patch.modelData.round.x; y: modelData.y - patch.modelData.round.y; width: modelData.width; height: modelData.height; color: "black" }
                }
            }
        }
    }
    // What takes the taps on a patch: nothing to see, and no more than a few for each
    Variants {
        model: DisplaySafeArea.pieces.filter(p => p.kind === "patch").reduce((all, p) => all.concat(damage.covers(p)), [])
        PanelWindow {
            id: cover
            required property var modelData
            anchors { top: true; left: true }
            margins { left: modelData.x; top: modelData.y }
            implicitWidth: modelData.width
            implicitHeight: modelData.height
            exclusionMode: ExclusionMode.Ignore
            WlrLayershell.namespace: "osmund-dead-patch"
            WlrLayershell.layer: WlrLayer.Overlay
            color: "transparent"
            MouseArea { objectName: "dead-zone-patch"; Accessible.role: Accessible.Pane; Accessible.name: "Broken part of the screen"; anchors.fill: parent; preventStealing: true }
        }
    }
    // A painted shape as at most eight rectangles: its own when it has no more, or else one for each slice of it
    function covers(piece) {
        if (piece.rects.length <= 8) return piece.rects;
        const out = [], tall = piece.round.height / 8;
        for (let i = 0; i < 8; i++) {
            const from = Math.floor(piece.round.y + i * tall), to = Math.floor(piece.round.y + (i + 1) * tall), here = piece.rects.filter(r => r.y < to && r.y + r.height > from);
            if (here.length === 0 || to <= from) continue;
            const x = Math.min.apply(null, here.map(r => r.x)), x1 = Math.max.apply(null, here.map(r => r.x + r.width));
            out.push({ x: x, y: from, width: x1 - x, height: to - from });
        }
        return out;
    }

    // The bars keep apps out of the top and the bottom. This does it for the sides, behind everything, where it is no
    // concern of the bars
    Variants {
        model: ["left", "right"]
        PanelWindow {
            required property string modelData
            readonly property int deep: modelData === "left" ? DisplaySafeArea.left : DisplaySafeArea.right
            visible: deep > 0
            anchors { top: true; bottom: true; left: modelData === "left"; right: modelData === "right" }
            implicitWidth: Math.max(1, deep)
            exclusiveZone: deep
            WlrLayershell.namespace: "osmund-dead-zone"
            WlrLayershell.layer: WlrLayer.Background
            color: "black"
        }
    }

    // ---- The page: the whole screen in one colour, painted on with a finger
    PanelWindow {
        id: page
        visible: damage.open
        anchors { top: true; bottom: true; left: true; right: true }
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.namespace: "osmund-phone-damage"
        WlrLayershell.layer: WlrLayer.Overlay
        color: damage.ground
        Item {
            anchors.fill: parent
            Accessible.role: Accessible.Pane
            Accessible.name: "Mark the damaged part"
            Repeater {
                model: damage.zones
                delegate: Rectangle {
                    required property var modelData
                    x: modelData.x
                    y: modelData.y
                    width: modelData.width
                    height: modelData.height
                    color: damage.shade === "red" || damage.shade === "gray" ? "black" : Theme.c.red
                    opacity: 0.6
                }
            }
            // What is left to live in
            Rectangle {
                visible: damage.usable && damage.zones.length > 0
                x: damage.part.x + 2
                y: damage.part.y + 2
                width: damage.part.width - 4
                height: damage.part.height - 4
                radius: Theme.radiusLg
                color: "transparent"
                border.width: 3
                border.color: damage.shade === "green" || damage.shade === "white" ? "black" : Theme.c.green
            }
            MouseArea {
                id: canvas
                objectName: "damage-canvas"
                anchors.fill: parent
                property real lastX: 0
                property real lastY: 0
                property real grab: 0
                onPressed: m => {
                    damage.remember();
                    lastX = m.x;
                    lastY = m.y;
                    if (damage.tool === "brush") { damage.dab(m.x, m.y, true); return; }
                    const at = damage.lineAt(m.y);
                    if (damage.tool === "erase") { if (at >= 0) damage.lines = damage.lines.filter((l, i) => i !== at); damage.dab(m.x, m.y, false); return; }
                    // A line is moved by as much as the finger moves, so the finger needn't hide it. It goes last: the buttons mean it
                    damage.lines = at < 0 ? damage.lines.concat([{ y: Math.max(0, Math.round(m.y) - 4), height: 8 }]) : damage.lines.filter((l, i) => i !== at).concat([damage.lines[at]]);
                    damage.held = damage.lines.length - 1;
                    grab = damage.lines[damage.held].y - m.y;
                }
                onPositionChanged: m => {
                    if (!canvas.pressed) return;
                    if (damage.tool === "line") { damage.moveLine(damage.held, m.y + canvas.grab); return; }
                    const far = Math.max(Math.abs(m.x - lastX), Math.abs(m.y - lastY)), steps = Math.max(1, Math.ceil(far / 25));
                    for (let k = 1; k <= steps; k++) damage.dab(lastX + (m.x - lastX) * k / steps, lastY + (m.y - lastY) * k / steps, damage.tool === "brush");
                    lastX = m.x;
                    lastY = m.y;
                }
                onReleased: m => damage.weigh()
                onCanceled: damage.weigh()
            }
        }
        // The controls, always in the good part, and out of the way of the finger
        Rectangle {
            id: card
            readonly property var room: damage.usable ? damage.calm : { x: 0, y: 0, width: DisplaySafeArea.screenW, height: DisplaySafeArea.screenH, kept: [] }
            readonly property var line: room.kept.find(k => k.kind === "line") || null
            readonly property int roof: Math.max(room.y + 8, Theme.phoneBarH)
            readonly property int highY: line && line.y < roof + height && line.y + line.height > roof ? line.y + line.height + 8 : roof
            readonly property int lowY: { const y = room.y + room.height - height - 8; return line && line.y < y + height && line.y + line.height > y ? line.y - height - 8 : y; }
            objectName: "damage-controls"
            width: Math.min(room.width - 16, 456)
            height: tools.height + 16
            x: room.x + Math.round((room.width - width) / 2)
            y: damage.atBottom ? lowY : highY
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
                Item {
                    width: parent.width
                    height: Theme.controlH
                    ObButton { semanticId: "damage-cancel"; width: 80; height: Theme.controlH; kind: "ghost"; text: "Cancel"; onClicked: damage.open = false }
                    Text {
                        x: 82
                        width: parent.width - 164
                        height: parent.height
                        horizontalAlignment: Text.AlignHCenter
                        verticalAlignment: Text.AlignVCenter
                        wrapMode: Text.WordWrap
                        maximumLineCount: 2
                        text: !damage.usable ? "Too little is left" : damage.zones.length === 0 ? "Paint what is broken" : damage.left_ + "% stays in use"
                        color: damage.usable ? Theme.c.fg : Theme.redText
                        font.family: Theme.font
                        font.pixelSize: Theme.textMd
                        font.weight: Font.DemiBold
                    }
                    ObButton { semanticId: "damage-try"; anchors.right: parent.right; width: 80; height: Theme.controlH; kind: "primary"; enabled_: damage.usable; text: "Try it"; onClicked: damage.tryOut() }
                }
                PhoneChoice { name: "Tool"; width: parent.width; options: [ { id: "brush", name: "Brush" }, { id: "line", name: "Line" }, { id: "erase", name: "Erase" } ]; chosen: damage.tool; onPicked: id => damage.tool = id }
                Row {
                    id: acts
                    width: parent.width
                    spacing: 6
                    readonly property int each: Math.floor((width - 12) / 3)
                    ObButton { semanticId: "damage-undo"; width: acts.each; height: Theme.controlH; enabled_: damage.before.length > 0; text: "Undo"; onClicked: damage.undo() }
                    ObButton { semanticId: "damage-clear"; width: acts.each; height: Theme.controlH; enabled_: damage.zones.length > 0; text: "Clear"; onClicked: damage.clear() }
                    ObButton { semanticId: "damage-move"; width: acts.each; height: Theme.controlH; text: damage.atBottom ? "Move up" : "Move down"; onClicked: damage.atBottom = !damage.atBottom }
                }
                Row {
                    id: swatches
                    width: parent.width
                    Repeater {
                        model: damage.colours
                        delegate: Item {
                            id: swatch
                            required property var modelData
                            objectName: "damage-colour-" + modelData.id
                            Accessible.role: Accessible.RadioButton
                            Accessible.name: "Test colour, " + modelData.name
                            Accessible.checked: damage.shade === modelData.id
                            Accessible.onPressAction: damage.shade = modelData.id
                            width: Math.floor(swatches.width / 6)
                            height: Theme.controlH
                            Rectangle { anchors.centerIn: parent; width: 44; height: 40; radius: Theme.radiusMd; color: swatch.modelData.ink; border.width: damage.shade === swatch.modelData.id ? 4 : 1; border.color: damage.shade === swatch.modelData.id ? Theme.focusRing : Theme.c.muted }
                            MouseArea { anchors.fill: parent; onClicked: damage.shade = swatch.modelData.id }
                        }
                    }
                }
                // Halves and sides at one tap
                Grid {
                    id: quicks
                    visible: damage.tool !== "line"
                    width: parent.width
                    columns: 2
                    spacing: 6
                    Repeater {
                        model: [ { id: "bottom", name: "Bottom half" }, { id: "top", name: "Top half" }, { id: "left", name: "Left side" }, { id: "right", name: "Right side" } ]
                        delegate: ObButton { required property var modelData; semanticId: "damage-" + modelData.id; width: Math.floor((quicks.width - 6) / 2); height: Theme.controlH; text: modelData.name; onClicked: damage.quick(modelData.id) }
                    }
                }
                Text {
                    visible: damage.zones.length > 0 && damage.lineChoice === "clear" && damage.left_ < 75 && damage.part.kept.length > 0
                    width: parent.width
                    text: "A lot is marked. Apps can't move round it: using only the good part may be easier."
                    color: Theme.c.muted
                    font.family: Theme.font
                    font.pixelSize: Theme.textSm
                    wrapMode: Text.WordWrap
                }
                ObButton { visible: damage.tool !== "line"; semanticId: "damage-onehand"; width: parent.width; height: Theme.controlH; text: "One-handed: lower half"; onClicked: damage.quick("onehand") }
                // A thin line, to the point
                Row {
                    visible: damage.tool === "line"
                    width: parent.width
                    spacing: 6
                    ObButton { semanticId: "damage-line-up"; width: acts.each; height: Theme.controlH; enabled_: damage.lines.length > 0; text: "Up"; onClicked: damage.nudge(-1) }
                    ObButton { semanticId: "damage-line-down"; width: acts.each; height: Theme.controlH; enabled_: damage.lines.length > 0; text: "Down"; onClicked: damage.nudge(1) }
                    ObButton { semanticId: "damage-line-thicker"; width: acts.each; height: Theme.controlH; enabled_: damage.lines.length > 0; text: "Thicker"; onClicked: damage.thicker() }
                }
                Text {
                    visible: damage.tool === "line"
                    width: parent.width
                    height: 34
                    verticalAlignment: Text.AlignVCenter
                    text: damage.lines.length === 0 ? "Touch the screen where the line is, then move it with your finger." : "At " + damage.lines[damage.lines.length - 1].y + ", " + damage.lines[damage.lines.length - 1].height + " high. Use Up and Down until it covers the line."
                    color: Theme.c.muted
                    font.family: Theme.font
                    font.pixelSize: Theme.textSm
                    wrapMode: Text.WordWrap
                }
                // Jordan: "We should be able to just sort the dead pixel, not half"
                PhoneChoice {
                    visible: damage.zones.length > 0
                    name: "Lose"
                    width: parent.width
                    options: [ { id: "clear", name: "Just what is marked" }, { id: "beside", name: "All beside the good part" } ]
                    chosen: damage.lineChoice
                    onPicked: id => { damage.lineChoice = id; damage.weigh(); }
                }
            }
        }
    }

    // ---- Can you see this?
    PanelWindow {
        id: ask
        readonly property int wide: Math.min(DisplaySafeArea.partW - 16, 456)
        visible: damage.asking && !damage.locked
        anchors { top: true; left: true }
        margins { left: DisplaySafeArea.left + Math.round((DisplaySafeArea.partW - ask.wide) / 2); top: DisplaySafeArea.top + DisplaySafeArea.beside(Math.round((DisplaySafeArea.partH - 188) / 2), 188, 44, DisplaySafeArea.partH) }
        implicitWidth: ask.wide
        implicitHeight: 188
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.namespace: "osmund-phone-damage-ask"
        WlrLayershell.layer: WlrLayer.Overlay
        color: "transparent"
        Rectangle {
            anchors.fill: parent
            radius: Theme.radiusLg
            color: Theme.c.surface
            border.width: 2
            border.color: Theme.c.accent
            MouseArea { anchors.fill: parent }
            Column {
                x: 16
                y: 14
                width: parent.width - 32
                spacing: 6
                Text { width: parent.width; text: "Is everything in the good part?"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textLg; font.weight: Font.Bold; elide: Text.ElideRight }
                Text { width: parent.width; height: 60; wrapMode: Text.WordWrap; maximumLineCount: 3; text: "It goes back in " + damage.seconds + (damage.seconds === 1 ? " second" : " seconds") + ". The volume buttons keep it too, and the power button takes it back."; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd }
            }
            ObButton { semanticId: "damage-no"; x: 16; anchors.bottom: parent.bottom; anchors.bottomMargin: 14; width: Math.floor((parent.width - 44) / 2); height: Theme.controlH; text: "Take it back"; onClicked: damage.no() }
            ObButton { semanticId: "damage-yes"; anchors.right: parent.right; anchors.rightMargin: 16; anchors.bottom: parent.bottom; anchors.bottomMargin: 14; width: Math.floor((parent.width - 44) / 2); height: Theme.controlH; kind: "primary"; text: "Keep it"; onClicked: damage.yes() }
        }
    }
}
