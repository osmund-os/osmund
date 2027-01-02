import Quickshell
import QtQuick
import qs.controls
import qs.panels
import qs.theme

// Calculator: the sum as it is typed, its answer below it while it grows, and the keys at the thumb. A swipe
// over the keys brings the scientific ones; on a page wider than it is tall both are there. The sums are worked
// out by osmund-everyday, exactly: this page only shows them.
Item {
    id: calc
    objectName: "phone-calculator"
    Accessible.role: Accessible.Pane
    Accessible.name: "Calculator"

    function asked(what) {}
    property string typed: ""
    property string shown: ""          // the answer so far
    property string held: ""           // and what it is exactly
    property bool sum: false           // more than a number: its answer is worth showing
    property string wrong: ""
    property var last: ({ shown: "", held: "" })        // the answer this sum goes on from
    property string above: ""          // the sum that gave it
    property bool fresh: false         // it was just worked out: a digit begins a new sum
    property bool science: false
    property bool radians: false
    property var sums: []
    property bool looking: false       // at the history
    property bool sure: false
    readonly property bool wide: calc.width > calc.height * 1.4

    function goBack() {
        if (picker.box) { picker.end(); return true; }
        if (calc.sure) { calc.sure = false; return true; }
        if (calc.looking) { calc.looking = false; return true; }
        if (calc.science && !calc.wide) { calc.science = false; return true; }
        return false;
    }
    onVisibleChanged: { picker.end(); calc.load(); }
    Component.onCompleted: calc.load()
    property bool loaded: false
    function load() { if (calc.visible && !calc.loaded) { calc.loaded = true; line.ask({ app: "calc", cmd: "history" }, r => calc.heard(r)); } }
    function heard(r) { if (!r.ok) { calc.wrong = r.error; return; } calc.sums = r.sums; calc.radians = r.radians === true; }

    // ---- Asking. One at a time, and always about what is there now
    PhoneAsk { id: line; helper: Quickshell.env("OSMUND_EVERYDAY_HELPER") || "/usr/lib/osmund/everyday" }
    PhoneAsk { id: worker; helper: line.helper }
    property bool equals: false        // = was pressed before the answer was there
    property bool stale: false
    onTypedChanged: { calc.wrong = ""; calc.look(); }
    onRadiansChanged: calc.look()
    function look() {
        if (calc.typed === "") { calc.shown = ""; calc.held = ""; calc.sum = false; calc.equals = false; calc.stale = false; return; }
        if (worker.busy) { calc.stale = true; return; }
        calc.stale = false;
        worker.ask({ app: "calc", cmd: "work", text: calc.typed, last: calc.last.shown, held: calc.last.held, radians: calc.radians }, (r, asked) => calc.came(r, asked));
    }
    function came(r, asked) {
        if (calc.stale || asked.text !== calc.typed) { calc.look(); return; }
        calc.shown = r.ok ? r.shown : "";
        calc.held = r.ok ? r.held : "";
        calc.sum = r.ok && r.sum === true;
        if (!calc.equals) return;
        calc.equals = false;
        if (!r.ok) { calc.wrong = r.error; return; }
        calc.finish();
    }
    function finish() {
        if (!calc.sum) return;
        const had = calc.typed;
        line.ask({ app: "calc", cmd: "keep", text: had, shown: calc.shown, held: calc.held }, r => calc.heard(r));
        calc.last = { shown: calc.shown, held: calc.held };
        calc.above = had + " =";
        calc.typed = calc.last.shown;
        calc.fresh = true;
    }

    // ---- Keys
    readonly property string digits: "0123456789."
    readonly property string signs: "+−×÷"
    // "+ − × ÷" after another of them takes its place, but a minus may follow × and ÷
    function press(k) {
        if (picker.box && k !== "erase") picker.end();
        if (k === "swap") { calc.science = !calc.science; return; }
        if (k === "angle") { calc.radians = !calc.radians; line.ask({ app: "calc", cmd: "angle", radians: calc.radians }, r => calc.heard(r)); return; }
        if (k === "clear") { calc.typed = ""; calc.above = ""; calc.last = { shown: "", held: "" }; calc.fresh = false; return; }
        if (k === "=") { if (calc.typed === "" || calc.fresh) return; calc.equals = true; if (!worker.busy) calc.look(); return; }
        if (k === "erase") { if (calc.fresh) { calc.press("clear"); return; } entry.erase(); return; }
        const digit = calc.digits.indexOf(k) >= 0 || k === "π" || k === "e" || k.length > 2 && k.slice(-1) === "(" || k === "√";
        if (calc.fresh) {
            calc.fresh = false;
            if (digit || k === "()" && calc.typed !== "") { calc.above = ""; calc.typed = ""; }
            entry.cursor = calc.typed.length;
        }
        if (k === "()") { entry.type(calc.bracket()); return; }
        const before = calc.typed.slice(0, entry.cursor), one = before.slice(Theme.letterBack(before, before.length));
        if (calc.signs.indexOf(k) >= 0) {
            if (before === "" && k !== "−") return;
            if (calc.signs.indexOf(one) >= 0 && !(k === "−" && (one === "×" || one === "÷"))) {
                entry.erase();
                // "2×−" and then +: both go
                const more = calc.typed.slice(0, entry.cursor), prev = more.slice(Theme.letterBack(more, more.length));
                if (prev !== "" && calc.signs.indexOf(prev) >= 0) entry.erase();
                if (entry.cursor === 0 && k !== "−") return;
            }
        }
        entry.type(k);
    }
    // Opens one, or closes the one that is open once there is something in it
    function bracket() {
        const before = calc.typed.slice(0, entry.cursor);
        let open = 0;
        for (let i = 0; i < before.length; i++) { const c = before.charAt(i); if (c === "(") open += 1; else if (c === ")") open -= 1; }
        const one = before.slice(Theme.letterBack(before, before.length));
        return open > 0 && "0123456789.)%!πe".indexOf(one) >= 0 && one !== "" ? ")" : "(";
    }

    // ---- What was typed, and the answer
    // Half a screen, or a phone on its side: the buttons go beside the answer, and the keys get the room
    readonly property bool low: calc.height < 560
    readonly property int padH: Math.min(calc.height - (calc.low ? 108 : 176), calc.wide ? 400 : 480)
    Item {
        id: head
        width: parent.width
        height: calc.height - calc.padH
        Repeater {
            model: [ { id: "history", name: "History", glyph: "clock" }, { id: "swap", name: calc.science ? "Ordinary keys" : "Scientific keys", glyph: "" }, { id: "angle", name: calc.radians ? "Angles in radians" : "Angles in degrees", glyph: "" } ]
            delegate: Item {
                id: tool
                required property var modelData
                required property int index
                visible: modelData.id === "history" || modelData.id === "swap" && !calc.wide || modelData.id === "angle" && (calc.science || calc.wide)
                x: tool.index === 0 ? 4 : tool.modelData.id === "swap" ? 64 : calc.wide ? 64 : 164
                y: calc.low ? head.height - 50 : 4
                width: tool.index === 0 ? 56 : 92
                height: 52
                objectName: "calc-" + modelData.id
                Accessible.role: Accessible.Button
                Accessible.name: modelData.name
                Accessible.onPressAction: tool.go()
                function go() { if (tool.modelData.id === "history") { picker.end(); calc.looking = true; } else calc.press(tool.modelData.id); }
                Rectangle { visible: tool.index > 0; anchors.centerIn: parent; width: 84; height: 36; radius: 18; color: toolMa.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : "transparent"; border.width: 1; border.color: Theme.c.border }
                Glyph { visible: tool.index === 0; anchors.centerIn: parent; name: tool.modelData.glyph; size: Theme.iconLg; ink: toolMa.pressed ? Theme.c.muted : Theme.c.fg }
                Text { visible: tool.index > 0; anchors.centerIn: parent; text: tool.modelData.id === "swap" ? (calc.science ? "1 2 3" : "sin √ π") : calc.radians ? "Radians" : "Degrees"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textMd; font.weight: Font.DemiBold }
                MouseArea { id: toolMa; anchors.fill: parent; onClicked: tool.go() }
            }
        }
        // The sum before this one, when there is room for it
        Text {
            visible: calc.above !== "" && calc.fresh && head.height > 200
            anchors.right: parent.right
            anchors.rightMargin: 24
            anchors.bottom: entry.top
            width: parent.width - 48
            horizontalAlignment: Text.AlignRight
            elide: Text.ElideLeft
            text: calc.above
            textFormat: Text.PlainText
            color: Theme.c.muted
            font.family: Theme.font
            font.pixelSize: Theme.textLg
        }
        PhoneEntry {
            id: entry
            anchors.bottom: under.top
            x: 8
            width: parent.width - 16
            height: calc.low ? 52 : 60
            color: "transparent"
            border.width: 0
            atEnd: true
            given: true
            most: 300
            text: calc.typed
            placeholder: ""
            onEdited: next => { calc.fresh = false; calc.typed = next; }
            size: calc.typed.length < 14 ? 42 : calc.typed.length < 20 ? Theme.textDisplay : Theme.textXl
            active: true
            marks: picker
            Accessible.name: calc.typed === "" ? "Nothing typed" : calc.typed
        }
        Item {
            id: under
            anchors.bottom: parent.bottom
            anchors.bottomMargin: Theme.space2
            readonly property int from: !calc.low ? 24 : calc.science || calc.wide ? (calc.wide ? 164 : 264) : 164
            width: parent.width
            height: calc.low ? 36 : 44
            PhoneText {
                visible: calc.wrong === "" && calc.sum && !calc.fresh
                x: under.from
                width: parent.width - 24 - x
                align: Text.AlignRight
                most: 1
                size: Theme.textXl
                color: Theme.c.muted
                text: calc.shown === "" ? "" : "= " + calc.shown
                reach: 8
                marks: picker
            }
            Text { visible: calc.wrong !== ""; x: under.from; width: parent.width - 24 - x; horizontalAlignment: Text.AlignRight; wrapMode: Text.WordWrap; maximumLineCount: 2; text: calc.wrong; textFormat: Text.PlainText; color: Theme.redText; font.family: Theme.font; font.pixelSize: Theme.text }
        }
    }

    readonly property var plainKeys: [
        { k: "clear", t: "C", n: "Clear", c: 1 }, { k: "()", t: "( )", n: "Brackets", c: 1 }, { k: "%", t: "%", n: "Percent", c: 1 }, { k: "÷", t: "÷", n: "Divided by", c: 2 },
        { k: "7", t: "7" }, { k: "8", t: "8" }, { k: "9", t: "9" }, { k: "×", t: "×", n: "Times", c: 2 },
        { k: "4", t: "4" }, { k: "5", t: "5" }, { k: "6", t: "6" }, { k: "−", t: "−", n: "Minus", c: 2 },
        { k: "1", t: "1" }, { k: "2", t: "2" }, { k: "3", t: "3" }, { k: "+", t: "+", n: "Plus", c: 2 },
        { k: "0", t: "0" }, { k: ".", t: ".", n: "Point" }, { k: "erase", t: "", n: "Delete", g: "erase" }, { k: "=", t: "=", n: "Equals", c: 3 }
    ]
    readonly property var scienceKeys: [
        { k: "sin(", t: "sin", n: "Sine", c: 1 }, { k: "cos(", t: "cos", n: "Cosine", c: 1 }, { k: "tan(", t: "tan", n: "Tangent", c: 1 }, { k: "√", t: "√", n: "Square root", c: 1 },
        { k: "asin(", t: "sin⁻¹", n: "Inverse sine", c: 1 }, { k: "acos(", t: "cos⁻¹", n: "Inverse cosine", c: 1 }, { k: "atan(", t: "tan⁻¹", n: "Inverse tangent", c: 1 }, { k: "³√(", t: "³√", n: "Cube root", c: 1 },
        { k: "log(", t: "log", n: "Logarithm to base 10", c: 1 }, { k: "ln(", t: "ln", n: "Natural logarithm", c: 1 }, { k: "e^", t: "eˣ", n: "e to the power", c: 1 }, { k: "E", t: "EXP", n: "Times ten to the power", c: 1 },
        { k: "^2", t: "x²", n: "Squared", c: 1 }, { k: "^", t: "xʸ", n: "To the power", c: 1 }, { k: "^−1", t: "1/x", n: "One over", c: 1 }, { k: "!", t: "x!", n: "Factorial", c: 1 },
        { k: "π", t: "π", n: "Pi", c: 1 }, { k: "e", t: "e", n: "e", c: 1 }, { k: "erase", t: "", n: "Delete", g: "erase", c: 1 }, { k: "=", t: "=", n: "Equals", c: 3 }
    ]
    component Keys: Item {
        id: pad
        property var keys: []
        readonly property int gap: pad.height < 330 ? 6 : 10
        readonly property real keyW: (pad.width - 3 * pad.gap) / 4
        readonly property real keyH: (pad.height - 4 * pad.gap) / 5
        property int lit: -1
        function at(x, y) {
            const c = Math.max(0, Math.min(3, Math.floor((x + pad.gap / 2) / (pad.keyW + pad.gap)))), r = Math.max(0, Math.min(4, Math.floor((y + pad.gap / 2) / (pad.keyH + pad.gap))));
            return r * 4 + c;
        }
        Repeater {
            model: pad.keys
            delegate: Rectangle {
                id: key
                required property var modelData
                required property int index
                readonly property int kind: modelData.c || 0
                x: Math.round((key.index % 4) * (pad.keyW + pad.gap))
                y: Math.round(Math.floor(key.index / 4) * (pad.keyH + pad.gap))
                width: Math.round(pad.keyW)
                height: Math.round(pad.keyH)
                // OSmund: cards. iOS and Android: as round as they can be
                radius: Theme.phoneOsmund ? Theme.radiusLg : Math.min(width, height) / 2
                color: pad.lit === key.index ? Theme.alpha(Theme.c.accent, 0.5) : key.kind === 3 ? Theme.c.accent : key.kind === 2 ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : key.kind === 1 ? Theme.alpha(Theme.c.fg, 0.14) : Theme.c.surface
                border.width: Theme.phoneOsmund && key.kind !== 3 ? 1 : 0
                border.color: Theme.c.border
                objectName: "calc-key-" + modelData.k
                Accessible.role: Accessible.Button
                Accessible.name: modelData.n || modelData.t
                Accessible.onPressAction: calc.press(key.modelData.k)
                Text { anchors.centerIn: parent; text: key.modelData.t; color: key.kind === 3 ? Theme.onAccent : Theme.c.fg; font.family: Theme.font; font.pixelSize: key.modelData.t.length > 2 ? (pad.keyH < 50 ? Theme.text : Theme.textLg) : pad.keyH < 50 ? Theme.textXl : 30; font.weight: Font.Medium }
                Glyph { visible: !!key.modelData.g; anchors.centerIn: parent; name: key.modelData.g || ""; size: 28 }
            }
        }
        // One area over all of them: no gaps to miss, and a swipe turns them over
        MouseArea {
            id: finger
            objectName: "calc-finger"
            anchors.fill: parent
            property real fromX: 0
            property real fromY: 0
            property int began: -1
            property bool wasHeld: false
            onPressed: m => { finger.fromX = m.x; finger.fromY = m.y; finger.wasHeld = false; finger.began = pad.at(m.x, m.y); pad.lit = finger.began; }
            onPositionChanged: m => { if (finger.pressed && Math.abs(m.x - finger.fromX) + Math.abs(m.y - finger.fromY) > 30) pad.lit = -1; }
            onCanceled: pad.lit = -1
            onReleased: m => {
                const across = m.x - finger.fromX, lit = pad.lit;
                pad.lit = -1;
                if (finger.wasHeld) return;
                if (!calc.wide && Math.abs(across) > 60 && Math.abs(across) > Math.abs(m.y - finger.fromY)) { calc.science = across < 0; return; }
                if (lit >= 0) calc.press(pad.keys[lit].k);
            }
        }
        // Delete held down clears everything
        Timer { interval: 600; running: finger.pressed && pad.lit >= 0 && pad.keys[pad.lit].k === "erase"; onTriggered: { finger.wasHeld = true; calc.press("clear"); } }
    }
    Keys {
        visible: calc.science || calc.wide
        x: 12
        y: head.height
        width: calc.wide ? (calc.width - 40) / 2 : calc.width - 24
        height: calc.padH - 12
        keys: calc.scienceKeys
    }
    Keys {
        visible: !calc.science || calc.wide
        x: calc.wide ? 28 + (calc.width - 40) / 2 : 12
        y: head.height
        width: calc.wide ? (calc.width - 40) / 2 : calc.width - 24
        height: calc.padH - 12
        keys: calc.plainKeys
    }

    // ---- What was worked out before. A tap takes the answer
    Rectangle {
        visible: calc.looking
        anchors.fill: parent
        color: Theme.c.bg
        MouseArea { anchors.fill: parent }
        ObButton { semanticId: "calc-history-close"; x: Theme.space2; y: Theme.space2; kind: "ghost"; text: "Close"; onClicked: calc.looking = false }
        Text { anchors.horizontalCenter: parent.horizontalCenter; y: 20; text: "History"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textLg; font.weight: Font.Bold }
        ObButton { visible: calc.sums.length > 0; semanticId: "calc-history-clear"; anchors.right: parent.right; anchors.rightMargin: Theme.space2; y: Theme.space2; kind: "ghost"; text: "Clear"; onClicked: calc.sure = true }
        PhoneRowList {
            y: 64
            width: parent.width
            height: parent.height - 64
            rows: calc.looking ? calc.sums.map((s, i) => ({ key: String(i), title: s.shown, sub: s.sum, glyph: "calculator", shown: s.shown, held: s.held, action: "copy", actionName: "Copy" })) : []
            empty: "Sums you finish with = are kept here, on this phone only."
            onActed: r => { if (Theme.words) { Theme.words.copy(r.shown, false); Theme.words.said("Copied"); } }
            onOpened: r => {
                calc.looking = false;
                if (calc.typed === "" || calc.fresh) { calc.last = { shown: r.shown, held: r.held }; calc.above = r.sub + " ="; calc.typed = r.shown; calc.fresh = true; }
                else entry.type(r.shown);
            }
        }
        PhoneConfirm { visible: calc.sure; question: "Clear the history? The sums are deleted for good."; yes: "Clear"; onCancelled: calc.sure = false; onConfirmed: { calc.sure = false; line.ask({ app: "calc", cmd: "clear" }, r => calc.heard(r)); } }
    }
    PhoneSelect { id: picker }
}
