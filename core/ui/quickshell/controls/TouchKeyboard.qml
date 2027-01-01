import QtQuick
import qs.theme

// The keyboard, the same one everywhere: under apps (the session gives it a window of its own) and inside
// OSmund's own panels. It only draws and listens to fingers; KeyLink's program types, guesses and corrects.
// One touch area lies over all keys, so there are no gaps to miss, and a press changes only the lit key
// and the letter above it.
Rectangle {
    id: kbd
    objectName: "virtual-keyboard"
    Accessible.role: Accessible.Pane
    Accessible.name: "Keyboard"

    // ---- What it is for
    property bool apps: false              // types into programs
    property var into: null                // or into this box, which has `text` and `cursor`
    property string kind: "text"           // text, name, search, email, url, number, phone, pin, password, terminal
    property string enter: ""              // go, search, send, next, done
    property bool lines: false
    property bool secret: false            // nothing is guessed or learned
    property bool terminal: false          // a terminal is in front: its keys take the strip's place
    property bool claude: false            // and Claude Code runs in it
    property int page: 0                   // 0 letters, 1 numbers and symbols, 2 more symbols, 3 number pad
    property bool shifted: false           // capitals, when nobody else decides

    signal keyPressed(string text)
    signal backspacePressed()
    signal enterPressed()
    signal hideRequested()
    signal settingsRequested()
    property string code: ""              // the one-time code in the newest text, while it may be offered
    signal codeUsed()

    // ---- Its program. A secret box in a panel never leaves this file.
    readonly property bool quiet: kbd.secret || kbd.kind === "password" || kbd.kind === "pin"
    readonly property bool helped: kbd.apps || (kbd.into !== null && !kbd.quiet && kbd.linked)
    property bool linked: false
    function tell(op) { if (Theme.keys) Theme.keys.send(op); }
    // Copied from it when it says so
    property real size: 1
    property string hand: ""
    property string layout: "gb"
    property bool digits: true
    property var clips: []
    property bool canPaste: false
    property bool auto: false              // the next letter starts a sentence
    property var words: []
    property bool fixing: false
    property bool ours: false              // the box changed because of a key
    Connections {
        target: Theme
        function onKeysHeard() { kbd.look(); }
        function onKeysClips() { kbd.clips = Theme.keys.clips; kbd.canPaste = Theme.keys.clip !== ""; }
        function onKeysEdited(erase, text) {
            if (kbd.apps || !kbd.visible || !kbd.into) return;
            kbd.ours = true;
            // What is picked goes first, and a Delete on its own means only that
            if (kbd.into.markB > kbd.into.markA) { kbd.into.put(kbd.into.markA, kbd.into.markB, ""); if (text === "") { kbd.ours = false; kbd.moved(); return; } }
            for (let i = 0; i < erase; i++) kbd.backspacePressed();
            if (text !== "") kbd.keyPressed(text);
            kbd.ours = false;
        }
        function onKeysPressed(key) {
            if (kbd.apps || !kbd.visible || !kbd.into) return;
            kbd.ours = true;
            if (key === "erase") kbd.backspacePressed();
            else if (key === "enter") kbd.enterPressed();
            else if (key === "left" || key === "right") kbd.step(key);
            kbd.ours = false;
        }
    }
    function look() {
        const link = Theme.keys, was = kbd.linked;
        if (!link) return;
        const mine = kbd.apps ? !link.local : link.local;
        kbd.linked = link.ready;
        if (kbd.size !== link.size) kbd.size = link.size;
        if (kbd.hand !== link.hand) kbd.hand = link.hand;
        if (kbd.layout !== link.layout) kbd.layout = link.layout;
        if (kbd.digits !== link.digits) kbd.digits = link.digits;
        if (!was && kbd.linked) kbd.take();
        if (!mine || !kbd.apps && !kbd.visible) { if (kbd.words.length > 0) kbd.words = []; return; }
        kbd.auto = link.caps;
        kbd.fixing = link.fixing;
        if (kbd.words !== link.words) kbd.words = link.words;
    }
    // Tells the program about the box in a panel
    function take() {
        if (kbd.apps || !kbd.visible || !kbd.linked) return;
        if (kbd.into === null || kbd.quiet) { kbd.tell({ op: "away" }); return; }
        kbd.tell({ op: "local", field: { kind: kbd.kind, enter: kbd.enter, lines: kbd.lines }, before: kbd.before(), after: kbd.after() });
    }
    function step(key) { kbd.into.cursor = key === "left" ? Theme.letterBefore(kbd.into.text, kbd.into.cursor) : Theme.letterAfter(kbd.into.text, kbd.into.cursor); }
    function before() { return kbd.into.text.slice(Math.max(0, kbd.into.cursor - 300), kbd.into.cursor); }
    function after() { return kbd.into.text.slice(kbd.into.cursor, kbd.into.cursor + 1); }
    function moved() { if (!kbd.ours && kbd.helped && !kbd.apps && kbd.visible) kbd.tell({ op: "here", before: kbd.before(), after: kbd.after() }); }
    Connections {
        target: kbd.into
        function onTextChanged() { kbd.moved(); }
        function onCursorChanged() { kbd.moved(); }
    }
    onIntoChanged: { kbd.reset(); kbd.take(); }
    onKindChanged: { kbd.reset(); kbd.take(); }
    onVisibleChanged: { kbd.letGo(); toolRepeat.stop(); kbd.ctrl = false; kbd.alt = false; if (kbd.visible) { kbd.look(); kbd.reset(); kbd.take(); } else if (!kbd.apps && kbd.linked) kbd.tell({ op: "away" }); }
    Component.onCompleted: { kbd.look(); kbd.reset(); }
    // A fresh box: the page that suits it, and no shift left from the last one
    function reset() {
        kbd.over = -1;
        kbd.shifted = kbd.kind === "name";
        kbd.ctrl = false;
        kbd.alt = false;
        kbd.sheet = "";
        kbd.toolsOpen = false;
        kbd.marking = false;
        kbd.page = ["number", "phone", "pin", "date"].indexOf(kbd.kind) >= 0 ? 3 : 0;
    }

    // ---- Shift. -1 leaves it to the text, 0 small, 1 one capital, 2 capitals until pressed again
    property int over: -1
    property real shiftAt: 0
    readonly property bool up: kbd.over === -1 ? (kbd.helped ? kbd.auto : kbd.shifted) : kbd.over > 0
    property bool ctrl: false
    property bool alt: false
    // Held for one key, and let go by itself when none comes
    onCtrlChanged: if (kbd.ctrl) unhold.restart()
    onAltChanged: if (kbd.alt) unhold.restart()
    Timer { id: unhold; interval: 6000; onTriggered: { kbd.ctrl = false; kbd.alt = false; } }

    // ---- Measures
    readonly property bool pad: kbd.page === 3
    readonly property bool numbered: kbd.digits && !kbd.pad
    readonly property int digitH: kbd.digits ? Math.round(46 * kbd.size) : 0
    readonly property int keysH: kbd.digitH + 4 * Math.round((kbd.digits ? 56 : 60) * kbd.size)
    readonly property int pitch: (kbd.keysH - (kbd.numbered ? kbd.digitH : 0)) / 4
    readonly property bool tools: kbd.terminal || kbd.termOn || kbd.kind === "terminal"
    property bool termOn: false            // asked for in another program, such as a terminal on a web page
    readonly property int stripH: kbd.tools ? 84 : 46
    property bool toolsOpen: false
    property string sheet: ""              // clips or edit, in place of the keys
    property bool marking: false           // moving the cursor marks text
    readonly property int foot: 8
    readonly property int side: kbd.hand === "" ? 0 : Math.round(kbd.width * 0.18)
    readonly property real x0: kbd.hand === "right" ? kbd.side : 0
    readonly property real wide: kbd.width - kbd.side
    readonly property int gapX: 6
    readonly property int gapY: 10
    implicitHeight: kbd.stripH + kbd.keysH + kbd.foot
    height: implicitHeight
    color: Theme.dark ? Theme.c.surface : Theme.c.border
    readonly property color plain: Theme.dark ? Theme.alpha(Theme.c.fg, 0.12) : Theme.c.bg
    readonly property int corner: Theme.phoneIos ? Theme.radiusSm : Theme.phoneAndroid ? 12 : Theme.radiusMd
    // iOS keeps a plain return key grey, and colours one that does something
    readonly property bool calls: !Theme.phoneIos || kbd.enterPic !== "enter"
    readonly property color other: Theme.dark ? Theme.alpha(Theme.c.fg, 0.05) : Theme.alpha(Theme.c.fg, 0.1)

    // ---- Layouts. A key is what it types, or a name with its share of the row in tenths
    // Written with spaces between, as our engine counts the bytes of a letter and not letters
    readonly property var letters: ({
        gb: ["q w e r t y u i o p", "a s d f g h j k l", "z x c v b n m"],
        us: ["q w e r t y u i o p", "a s d f g h j k l", "z x c v b n m"],
        de: ["q w e r t z u i o p ü", "a s d f g h j k l ö ä", "y x c v b n m ß"],
        fr: ["a z e r t y u i o p", "q s d f g h j k l m", "w x c v b n '"],
        es: ["q w e r t y u i o p", "a s d f g h j k l ñ", "z x c v b n m"],
        dvorak: ["' , . p y f g c r l", "a o e u i d h t n s", "q j k x b m w v z"]
    })
    readonly property string money: kbd.layout === "gb" ? "£" : kbd.layout === "us" ? "$" : "€"
    readonly property var symbols: [
        ["1 2 3 4 5 6 7 8 9 0", "@ # " + kbd.money + " _ & - + ( ) /", "* \" ' : ; ! ?"],
        ["~ ` | • √ π ÷ × ¶ ∆", (kbd.money === "£" ? "€ $" : kbd.money === "$" ? "£ €" : "£ $") + " ¢ ^ ° = { } \\ %", "© ® ™ ✓ [ ] < >"]
    ]
    // With the numbers in a row of their own there is room for more
    readonly property var moreSymbols: [
        ["@ # " + kbd.money + " _ & - + ( ) /", "= % < > [ ] { } |", "* \" ' : ; ! ?"],
        ["~ ` • √ π ÷ × ¶ ∆ \\", (kbd.money === "£" ? "€ $" : kbd.money === "$" ? "£ €" : "£ $") + " ¢ ¥ ^ ° © ® ™", "« » “ ” – — …"]
    ]
    readonly property var pads: ({
        number: [["1", "2", "3", "-"], ["4", "5", "6", "space"], ["7", "8", "9", "erase"], ["mode", "0", ".", "enter"]],
        phone: [["1", "2", "3", "-"], ["4", "5", "6", "+"], ["7", "8", "9", "erase"], ["*", "0", "#", "enter"]],
        pin: [["1", "2", "3", ""], ["4", "5", "6", ""], ["7", "8", "9", "erase"], ["mode", "0", "", "enter"]],
        date: [["1", "2", "3", "/"], ["4", "5", "6", "-"], ["7", "8", "9", "erase"], ["mode", "0", ":", "enter"]]
    })
    function rowsNow() {
        if (kbd.page === 3) return (kbd.pads[kbd.kind] || kbd.pads.number).map(r => r.map(k => ({ id: k, share: 2.5 })));
        const from = (kbd.page === 0 ? (kbd.letters[kbd.layout] || kbd.letters.gb) : (kbd.digits ? kbd.moreSymbols : kbd.symbols)[kbd.page - 1]).map(r => r.split(" "));
        const most = Math.max(10, from[0].length, from[1].length);
        const one = row => row.map(k => ({ id: k, share: 10 / most }));
        const edge = (10 - from[2].length * 10 / most) / 2;
        const foot = kbd.kind === "email" ? [["mode", 1.5], ["@", 1], ["space", 4], [".", 1], [".com", 1], ["enter", 1.5]]
            : kbd.kind === "url" ? [["mode", 1.5], ["/", 1], ["space", 2.7], [".", 1], [".co.uk", 1.3], [".com", 1], ["enter", 1.5]]
            : [["mode", 1.5], [",", 1], ["space", 5], [".", 1], ["enter", 1.5]];
        const top = kbd.digits ? [["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"].map(k => ({ id: k, share: 1 }))] : [];
        return top.concat([one(from[0]), one(from[1]), [{ id: kbd.page === 0 ? "shift" : "more", share: edge }].concat(one(from[2]), [{ id: "erase", share: edge }]), foot.map(f => ({ id: f[0], share: f[1] }))]);
    }
    // Where every key is, worked out once for a page. `x` and `w` are what is drawn; a finger may land anywhere up
    // to `to`, half way to the next key
    readonly property var cells: {
        const out = [], unit = kbd.wide / 10, rows = kbd.rowsNow();
        for (let r = 0; r < rows.length; r++) {
            let all = 0;
            for (const k of rows[r]) all += k.share;
            let x = kbd.x0 + (kbd.wide - all * unit) / 2;
            for (const k of rows[r]) {
                const w = k.share * unit;
                if (k.id !== "") out.push({ id: k.id, row: r, x: Math.round(x + kbd.gapX / 2), w: Math.round(w - kbd.gapX), y: kbd.stripH + kbd.rowTop(r) + kbd.gapY / 2, h: kbd.rowTop(r + 1) - kbd.rowTop(r) - kbd.gapY, to: x + w,
                    hint: r === 0 && kbd.page === 0 && !kbd.digits && out.length < 10 ? String((out.length + 1) % 10) : "", pic: ["shift", "erase", "enter"].indexOf(k.id) >= 0 });
                x += w;
            }
        }
        return out;
    }
    // Where a row begins, under the strip
    function rowTop(r) { return kbd.numbered ? (r === 0 ? 0 : kbd.digitH + (r - 1) * kbd.pitch) : r * kbd.pitch; }
    function keyAt(x, y) {
        const rows = kbd.numbered ? 4 : 3;
        let r = 0;
        while (r < rows && y - kbd.stripH >= kbd.rowTop(r + 1)) r++;
        let last = null;
        for (const c of kbd.cells) {
            if (c.row !== r) continue;
            last = c;
            if (x < c.to) return c;
        }
        return last;
    }
    function face(id) {
        if (id === "space") return kbd.page === 3 ? "space" : ({ gb: "English (UK)", us: "English (US)", de: "Deutsch", fr: "Fran\u00e7ais", es: "Espa\u00f1ol", dvorak: "Dvorak" })[kbd.layout] || "";
        if (id === "mode") return kbd.page === 0 ? "?123" : "ABC";
        if (id === "more") return kbd.page === 1 ? "=\\<" : "?123";
        return id;
    }
    readonly property string enterPic: ({ go: "go", search: "search", send: "send", next: "go", done: "check" })[kbd.enter || (kbd.kind === "search" ? "search" : kbd.kind === "url" ? "go" : "")] || "enter"
    readonly property var names: ["shift", "erase", "more", "mode", "space", "enter", ".com", ".co.uk"]
    function named(k) { return kbd.names.indexOf(k) >= 0; }
    function say(k) { return { shift: "Shift", erase: "Delete", more: kbd.page === 1 ? "More symbols" : "Numbers", mode: kbd.page === 0 ? "Numbers and symbols" : "Letters", space: "Space", enter: "Enter" }[k] || k; }

    // What a held key offers, the likeliest first
    readonly property var holds: ({
        "a": "à á â ä æ ã å", "c": "ç ć", "d": "ð", "e": "é è ê ë ē", "g": "ğ", "i": "í ì î ï",
        "l": "ł", "n": "ñ ń", "o": "ó ò ô ö œ ø õ", "r": "ř", "s": "ß ś š", "t": "þ",
        "u": "ú ù û ü", "w": "ŵ", "y": "ý ÿ ŷ", "z": "ž ż", ".": ", ? ! : ; ' \" -", ",": "! ? ' \" ; :",
        "-": "– — ·", "\"": "“ ” « »", "'": "‘ ’", "?": "¿", "!": "¡", "£": "€ $ ¥ ₹",
        "$": "£ € ¥ ₹", "€": "£ $ ¥", "0": "°", "1": "¹ ½ ¼", "2": "²", "3": "³ ¾",
        "/": "\\ |", "+": "±", "%": "‰", "(": "[ { <", ")": "] } >", "&": "§"
    })
    // Large letters of those: our engine only knows how to make plain ones large
    readonly property var large: ({ "à": "À", "á": "Á", "â": "Â", "ä": "Ä", "æ": "Æ", "ã": "Ã", "å": "Å", "ç": "Ç", "ć": "Ć", "ð": "Ð", "é": "É", "è": "È", "ê": "Ê", "ë": "Ë", "ē": "Ē", "ğ": "Ğ", "í": "Í", "ì": "Ì", "î": "Î", "ï": "Ï", "ł": "Ł", "ñ": "Ñ", "ń": "Ń", "ó": "Ó", "ò": "Ò", "ô": "Ô", "ö": "Ö", "œ": "Œ", "ø": "Ø", "õ": "Õ", "ř": "Ř", "ß": "ẞ", "ś": "Ś", "š": "Š", "þ": "Þ", "ú": "Ú", "ù": "Ù", "û": "Û", "ü": "Ü", "ŵ": "Ŵ", "ý": "Ý", "ÿ": "Ÿ", "ŷ": "Ŷ", "ž": "Ž", "ż": "Ż" })
    function big(k) { return kbd.large[k] || k.toUpperCase(); }
    function offers(c) {
        if (c.id === ".com") return [".com", ".co.uk", ".org", ".net", ".uk"];
        if (c.id === ".co.uk") return [".co.uk", ".uk", ".org.uk", ".gov.uk", ".ac.uk"];
        if (kbd.named(c.id) || kbd.page === 3) return c.id === "0" && kbd.kind === "phone" ? ["+"] : [];
        const more = (c.hint !== "" ? [c.hint] : []).concat(kbd.holds[c.id] ? kbd.holds[c.id].split(" ") : []);
        return kbd.wasUp ? more.map(k => kbd.big(k)) : more;
    }

    // ---- Typing
    function type(t) {
        if (kbd.ctrl || kbd.alt) {
            kbd.tell({ op: "press", key: t.toLowerCase(), ctrl: kbd.ctrl, alt: kbd.alt });
            kbd.ctrl = false;
            kbd.alt = false;
            return;
        }
        if (kbd.helped) kbd.tell({ op: "text", text: t }); else kbd.keyPressed(t);
        // Straight away, so a quick second letter isn't a capital too
        if (kbd.over === 1 || kbd.over === 0) kbd.over = -1;
        if (kbd.auto) kbd.auto = false;
        if (kbd.shifted && !kbd.helped) kbd.shifted = false;
        if (kbd.page > 0 && kbd.page < 3 && t === " ") kbd.page = 0;
        kbd.toolsOpen = false;
    }
    function key(name) {
        if (kbd.helped) kbd.tell({ op: "press", key: name, ctrl: kbd.ctrl, alt: kbd.alt });
        else if (name === "erase" || name === "word") kbd.backspacePressed();
        else if (name === "enter") kbd.enterPressed();
        else if (kbd.into && (name === "left" || name === "right")) kbd.step(name);
        kbd.ctrl = false;
        kbd.alt = false;
    }
    function press(k) {
        if (k === "shift") {
            const now = Date.now(), twice = now - kbd.shiftAt < 320;
            kbd.shiftAt = now;
            kbd.over = twice ? 2 : kbd.up ? 0 : 1;
        } else if (k === "erase" || k === "enter") kbd.key(k);
        else if (k === "more") kbd.page = kbd.page === 1 ? 2 : 1;
        else if (k === "mode") kbd.page = kbd.page === 0 ? 1 : 0;
        else if (k === "space") kbd.type(" ");
        else kbd.type(kbd.up && k !== ".com" && k !== ".co.uk" ? kbd.big(k) : k);
    }

    // Put in whole, so it is neither learned nor changed
    function useCode() { if (kbd.code === "") return; kbd.felt(); kbd.tell({ op: "put", text: kbd.code }); kbd.codeUsed(); }

    // ---- Fingers. Two at once come one after the other: the second lets go of the first
    property var held: null
    property var offered: []               // what the held key offers, and which of it the finger is on
    property int offerAt: 0
    property bool wasUp: false
    property real fromX: 0
    property real slidX: 0
    property bool sliding: false
    property int erased: 0
    function felt() { if (kbd.linked && Theme.keys && Theme.keys.feel) kbd.tell({ op: "down" }); }
    function down(x, y) {
        const c = kbd.keyAt(x, y);
        if (!c) return;
        kbd.held = c;
        kbd.wasUp = kbd.up;
        kbd.fromX = x;
        kbd.slidX = x;
        kbd.sliding = false;
        lit.x = c.x; lit.y = c.y; lit.width = c.w; lit.height = c.h;
        lit.visible = true;
        kbd.felt();
        const shows = !kbd.named(c.id) && kbd.page !== 3;
        if (shows) {
            shown.text = kbd.up ? kbd.big(c.id) : c.id;
            bubble.x = Math.max(2, Math.min(kbd.width - 62, c.x + c.w / 2 - 30));
            bubble.y = Math.max(0, c.y - 62);
        }
        bubble.visible = shows;
        // A space waits for the finger to lift, as it may turn out to move the cursor
        if (c.id !== "space") kbd.press(c.id);
        hold.interval = c.id === "erase" ? 380 : 330;
        hold.restart();
    }
    function drag(x, y) {
        const c = kbd.held;
        if (!c) return;
        if (kbd.offered.length > 0) {
            kbd.offerAt = Math.max(0, Math.min(kbd.offered.length - 1, Math.floor((x - more.x - 4) / more.each)));
        } else if (c.id === "space") {
            if (!kbd.sliding && Math.abs(x - kbd.fromX) > 14) { kbd.sliding = true; kbd.slidX = x; hold.stop(); }
            while (kbd.sliding && Math.abs(x - kbd.slidX) >= 11) {
                const right = x > kbd.slidX;
                kbd.slidX += right ? 11 : -11;
                kbd.key(right ? "right" : "left");
            }
        }
    }
    function lift() {
        const c = kbd.held;
        if (!c) return;
        if (kbd.offered.length > 0) {
            const t = kbd.offered[kbd.offerAt];
            if (t !== kbd.was) { if (kbd.helped) kbd.tell({ op: "swap", text: t }); else { kbd.backspacePressed(); kbd.keyPressed(t); } }
        } else if (c.id === "space" && !kbd.sliding) kbd.press("space");
        kbd.letGo();
    }
    function letGo() {
        hold.stop();
        repeat.stop();
        kbd.held = null;
        lit.visible = false;
        bubble.visible = false;
        if (kbd.offered.length > 0) kbd.offered = [];
    }
    property string was: ""
    Timer {
        id: hold
        onTriggered: {
            const c = kbd.held;
            if (!c) return;
            if (c.id === "erase") { kbd.erased = 0; repeat.interval = 70; repeat.start(); return; }
            const o = kbd.offers(c);
            if (o.length === 0) return;
            kbd.was = shown.text;
            more.each = kbd.named(c.id) ? 74 : 44;
            const w = o.length * more.each + 8;
            more.x = Math.max(4, Math.min(kbd.width - w - 4, c.x + c.w / 2 - more.each / 2 - 4));
            more.y = Math.max(0, c.y - 60);
            more.width = w;
            kbd.offerAt = Math.max(0, Math.min(o.length - 1, Math.floor((c.x + c.w / 2 - more.x - 4) / more.each)));
            kbd.offered = o;
            bubble.visible = false;
        }
    }
    // Delete held down: letters first, then whole words
    Timer { id: repeat; repeat: true; onTriggered: { kbd.erased += 1; if (kbd.erased === 14) repeat.interval = 220; kbd.key(kbd.erased >= 14 && kbd.helped ? "word" : "erase"); } }

    // ---- What is drawn
    MouseArea { anchors.fill: parent }                   // nothing behind gets a tap
    Repeater {
        model: kbd.cells
        delegate: Rectangle {
            id: cap
            visible: kbd.sheet === ""
            required property var modelData
            readonly property bool wordy: kbd.named(modelData.id)
            readonly property bool go: modelData.id === "enter"
            objectName: "key-" + modelData.id
            Accessible.role: Accessible.Button
            Accessible.name: kbd.say(modelData.id)
            Accessible.onPressAction: kbd.press(modelData.id)
            x: modelData.x
            y: modelData.y
            width: modelData.w
            height: modelData.h
            radius: cap.go && !Theme.phoneIos ? height / 2 : kbd.corner
            color: cap.go && kbd.calls ? Theme.c.accent : cap.wordy && modelData.id !== "space" ? kbd.other : kbd.plain
            Text {
                visible: !cap.modelData.pic
                anchors.centerIn: parent
                text: cap.modelData.pic ? "" : !cap.wordy && kbd.up ? kbd.big(cap.modelData.id) : kbd.face(cap.modelData.id)
                color: cap.modelData.id === "space" ? Theme.c.muted : Theme.c.fg
                font.family: Theme.font
                font.pixelSize: cap.modelData.id === "space" ? Theme.textSm : cap.wordy ? Theme.textMd : kbd.page === 3 ? 26 : 23
            }
            Text {
                visible: cap.modelData.hint !== ""
                anchors.right: parent.right
                anchors.rightMargin: 4
                y: 1
                text: cap.modelData.hint
                color: Theme.c.muted
                font.family: Theme.font
                font.pixelSize: Theme.textXs
            }
        }
    }
    Repeater {
        model: kbd.cells.filter(c => c.pic)
        delegate: Glyph {
            visible: kbd.sheet === ""
            required property var modelData
            readonly property bool shift: modelData.id === "shift"
            x: modelData.x + (modelData.w - size) / 2
            y: modelData.y + (modelData.h - size) / 2
            name: shift ? (kbd.over === 2 ? "capslock" : "shift") : modelData.id === "enter" ? kbd.enterPic : "erase"
            size: Theme.iconLg
            stroke: shift && kbd.up ? 2.6 : 1.75
            ink: modelData.id === "enter" ? (kbd.calls ? Theme.onAccent : Theme.c.fg) : shift && kbd.up ? Theme.redText : Theme.c.fg
        }
    }
    Rectangle { id: lit; visible: false; radius: kbd.corner; color: Theme.alpha(Theme.c.fg, 0.2) }
    MouseArea {
        objectName: "keyboard-keys"
        visible: kbd.sheet === ""
        y: kbd.stripH
        width: parent.width
        height: parent.height - y
        onPressed: m => kbd.down(m.x, m.y + kbd.stripH)
        onPositionChanged: m => { if (pressed) kbd.drag(m.x, m.y + kbd.stripH); }
        onReleased: kbd.lift()
    }

    // ---- The strip: words, or tools, or why there is nothing
    readonly property bool wordsShown: !kbd.tools && !kbd.toolsOpen && kbd.words.length > 0 && !kbd.quiet
    Item {
        objectName: "keyboard-tools"
        Accessible.role: Accessible.Button
        Accessible.name: "Keyboard tools"
        visible: !kbd.tools
        x: kbd.x0
        width: 42
        height: kbd.stripH
        Glyph { anchors.centerIn: parent; name: kbd.toolsOpen || !kbd.wordsShown ? "next" : "dots"; size: Theme.icon; ink: kbd.wordsShown ? Theme.c.muted : Theme.alpha(Theme.c.muted, 0.4) }
        MouseArea { anchors.fill: parent; onClicked: kbd.toolsOpen = !kbd.toolsOpen }
    }
    Row {
        visible: kbd.wordsShown
        x: kbd.x0 + 42
        height: kbd.stripH
        Repeater {
            model: 3
            delegate: Item {
                id: word
                required property int index
                // The best one is in the middle
                readonly property int which: index === 1 ? 0 : index === 0 ? 1 : 2
                readonly property string says: kbd.words[which] || ""
                objectName: "word-" + which
                Accessible.role: Accessible.Button
                Accessible.name: says
                Accessible.onPressAction: kbd.tell({ op: "pick", text: word.says })
                width: (kbd.wide - 48) / 3
                height: kbd.stripH
                Text {
                    anchors.centerIn: parent
                    width: parent.width - 10
                    horizontalAlignment: Text.AlignHCenter
                    elide: Text.ElideRight
                    text: word.says
                    textFormat: Text.PlainText
                    color: Theme.c.fg
                    font.family: Theme.font
                    font.pixelSize: 17
                    font.weight: word.index === 1 && kbd.fixing ? Font.Bold : Font.Normal
                }
                Rectangle { visible: word.index > 0; width: 1; height: 20; anchors.verticalCenter: parent.verticalCenter; color: Theme.alpha(Theme.c.fg, 0.15) }
                Rectangle { anchors.fill: parent; anchors.margins: 3; radius: Theme.radiusMd; visible: wordMa.pressed && word.says !== ""; color: Theme.alpha(Theme.c.fg, 0.14) }
                MouseArea { id: wordMa; anchors.fill: parent; onClicked: { if (word.says !== "") kbd.tell({ op: "pick", text: word.says }); } }
            }
        }
    }
    Row {
        visible: !kbd.tools && !kbd.wordsShown
        x: kbd.x0 + 46
        height: kbd.stripH
        spacing: 12
        Repeater {
            model: kbd.linked ? [{ id: "clips", name: "Clipboard", pic: "clipboard" }, { id: "edit", name: "Edit text", pic: "textedit" }].concat(kbd.apps ? [{ id: "term", name: "Terminal keys", pic: "terminal" }, { id: "settings", name: "Keyboard settings", pic: "settings" }] : []) : []
            delegate: Rectangle {
                id: tool
                required property var modelData
                readonly property bool on: kbd.sheet === modelData.id
                objectName: "tool-" + modelData.id
                Accessible.role: Accessible.Button
                Accessible.name: modelData.name
                Accessible.onPressAction: tool.act()
                function act() {
                    if (modelData.id === "settings") kbd.settingsRequested();
                    else if (modelData.id === "term") { kbd.sheet = ""; kbd.termOn = true; }
                    else { kbd.sheet = kbd.sheet === modelData.id ? "" : modelData.id; kbd.toolsOpen = true; }
                }
                anchors.verticalCenter: parent.verticalCenter
                width: 46
                height: 38
                radius: 19
                color: tool.on ? Theme.c.accent : toolMa.pressed ? Theme.alpha(Theme.c.fg, 0.24) : kbd.other
                Glyph { anchors.centerIn: parent; name: tool.modelData.pic; size: 22; ink: tool.on ? Theme.onAccent : Theme.c.fg }
                MouseArea { id: toolMa; anchors.fill: parent; anchors.margins: -4; onClicked: tool.act() }
            }
        }
        Rectangle {
            objectName: "tool-code"
            readonly property bool offered: kbd.code !== "" && kbd.apps && (kbd.kind === "number" || kbd.kind === "pin" || kbd.kind === "code")
            Accessible.role: Accessible.Button
            Accessible.name: "Code from your newest text"
            Accessible.onPressAction: kbd.useCode()
            visible: offered
            anchors.verticalCenter: parent.verticalCenter
            width: offered ? 176 : 0
            height: 38
            radius: 19
            color: codeMa.pressed ? Qt.darker(Theme.c.accent, 1.18) : Theme.c.accent
            Row {
                anchors.centerIn: parent
                spacing: 6
                Glyph { anchors.verticalCenter: parent.verticalCenter; name: "chat"; size: Theme.icon; ink: Theme.onAccent }
                Text { anchors.verticalCenter: parent.verticalCenter; text: kbd.code; color: Theme.onAccent; font.family: Theme.font; font.pixelSize: 17; font.weight: Font.DemiBold }
            }
            MouseArea { id: codeMa; anchors.fill: parent; anchors.margins: -4; onClicked: kbd.useCode() }
        }
        Rectangle {
            objectName: "tool-paste"
            Accessible.role: Accessible.Button
            Accessible.name: "Paste"
            Accessible.onPressAction: Theme.keys.paste()
            visible: kbd.canPaste && kbd.code === "" && kbd.linked && (kbd.apps || kbd.helped)
            anchors.verticalCenter: parent.verticalCenter
            width: 84
            height: 38
            radius: 19
            color: pasteMa.pressed ? Theme.alpha(Theme.c.fg, 0.24) : kbd.other
            Text { anchors.centerIn: parent; text: "Paste"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text }
            MouseArea { id: pasteMa; anchors.fill: parent; anchors.margins: -4; onClicked: Theme.keys.paste() }
        }
        Text {
            visible: kbd.quiet && !kbd.canPaste
            height: kbd.stripH
            verticalAlignment: Text.AlignVCenter
            text: "Nothing here is suggested or kept"
            color: Theme.c.muted
            font.family: Theme.font
            font.pixelSize: Theme.textSm
        }
    }

    // ---- A terminal's keys, in two rows. Ctrl and Alt stay down for one key; arrows repeat while held
    readonly property var toolRows: kbd.claude
        ? [["Esc", "Esc Esc", "Mode", "^C", "^R", "^O", "newline", "clipboard"], ["Tab", "Ctrl", "Alt", "/", "@", "#", "!", "left", "down", "up", "right"]]
        : [["Esc", "Tab", "S-Tab", "Ctrl", "Alt"].concat(kbd.kind === "terminal" || kbd.terminal ? ["clipboard"] : ["close"], ["left", "down", "up", "right"]), ["/", "|", "-", "~", "_", "`", "$", "&", "*", ">", "="]]
    readonly property var toolNames: ({ "Mode": "Change mode, Shift and Tab", "S-Tab": "Shift and Tab", "^C": "Stop, Control and C", "^R": "Search earlier prompts", "^O": "Show the details", newline: "New line", clipboard: "Paste", close: "Back to words" })
    readonly property var toolPics: ({ left: "back", right: "next", up: "upward", down: "down", clipboard: "clipboard", close: "close" })
    function toolPress(k) {
        if (k === "Ctrl") kbd.ctrl = !kbd.ctrl;
        else if (k === "Alt") kbd.alt = !kbd.alt;
        else if (k === "Esc Esc") { kbd.tell({ op: "press", key: "esc" }); kbd.tell({ op: "press", key: "esc" }); }
        else if (k === "Mode" || k === "S-Tab") kbd.tell({ op: "press", key: "tab", shift: true });
        else if (k === "^C" || k === "^R" || k === "^O") kbd.tell({ op: "press", key: k === "^C" ? "c" : k === "^R" ? "r" : "o", ctrl: true });
        else if (k === "newline") kbd.tell({ op: "press", key: "j", ctrl: true });      // works in Claude Code in any terminal
        else if (k === "clipboard") Theme.keys.paste();
        else if (k === "close") kbd.termOn = false;
        else if (["Esc", "Tab", "left", "right", "up", "down"].indexOf(k) >= 0) kbd.key(k.toLowerCase());
        else kbd.type(k);
    }
    property string toolHeld: ""
    Timer { id: toolRepeat; repeat: true; onTriggered: { toolRepeat.interval = 60; kbd.toolPress(kbd.toolHeld); } }
    Column {
        visible: kbd.tools
        x: kbd.x0 + 2
        y: 3
        Repeater {
            model: kbd.tools ? kbd.toolRows : []
            delegate: Row {
                id: toolRow
                required property var modelData
                Repeater {
                    model: toolRow.modelData
                    delegate: Item {
                        id: termKey
                        required property string modelData
                        readonly property bool on: modelData === "Ctrl" && kbd.ctrl || modelData === "Alt" && kbd.alt
                        readonly property string pic: kbd.toolPics[modelData] || ""
                        objectName: "term-" + modelData
                        Accessible.role: Accessible.Button
                        Accessible.name: kbd.toolNames[modelData] || modelData
                        Accessible.onPressAction: kbd.toolPress(modelData)
                        width: (kbd.wide - 4) / toolRow.modelData.length
                        height: 40
                        Rectangle { anchors.fill: parent; anchors.margins: 2; radius: kbd.corner; color: termKey.on ? Theme.c.accent : termMa.pressed ? Theme.alpha(Theme.c.fg, 0.26) : kbd.other }
                        Text { visible: termKey.pic === ""; anchors.centerIn: parent; text: termKey.pic !== "" ? "" : termKey.modelData === "newline" ? "Line" : termKey.modelData === "S-Tab" ? "\u21e7Tab" : termKey.modelData; color: termKey.on ? Theme.onAccent : Theme.c.fg; font.family: Theme.font; font.pixelSize: termKey.modelData.length > 1 ? Theme.textSm : 18 }
                        Glyph { visible: termKey.pic !== ""; anchors.centerIn: parent; name: termKey.pic; size: Theme.icon; ink: Theme.c.fg }
                        MouseArea {
                            id: termMa
                            anchors.fill: parent
                            onPressed: {
                                kbd.felt();
                                kbd.toolPress(termKey.modelData);
                                if (["left", "right", "up", "down"].indexOf(termKey.modelData) >= 0) { kbd.toolHeld = termKey.modelData; toolRepeat.interval = 380; toolRepeat.restart(); }
                            }
                            onReleased: toolRepeat.stop()
                        }
                    }
                }
            }
        }
    }

    // ---- Recent copies
    Item {
        visible: kbd.sheet === "clips"
        x: kbd.x0 + 8
        y: kbd.stripH
        width: kbd.wide - 16
        height: kbd.keysH
        Text {
            visible: kbd.clips.length === 0
            anchors.centerIn: parent
            width: parent.width - 40
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.WordWrap
            text: "What you copy shows here for an hour. It is never saved, and nothing from a password box is shown."
            color: Theme.c.muted
            font.family: Theme.font
            font.pixelSize: Theme.text
        }
        Repeater {
            model: kbd.sheet === "clips" ? kbd.clips.slice(0, 6) : []
            delegate: Rectangle {
                id: copied
                required property int index
                required property string modelData
                objectName: "clip-" + index
                Accessible.role: Accessible.Button
                Accessible.name: modelData
                Accessible.onPressAction: Theme.keys.paste(modelData)
                readonly property int tall: (kbd.keysH - 52) / 3
                width: parent.width / 2 - 4
                height: tall - 8
                x: index % 2 * (parent.width / 2 + 4)
                y: Math.floor(index / 2) * tall + 4
                radius: kbd.corner
                color: copiedMa.pressed ? Theme.alpha(Theme.c.fg, 0.24) : kbd.plain
                clip: true
                Text { x: 10; y: 8; width: parent.width - 20; height: parent.height - 14; wrapMode: Text.WordWrap; maximumLineCount: 3; elide: Text.ElideRight; text: copied.modelData.slice(0, 160).replace(/\n/g, " "); textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textMd }
                MouseArea { id: copiedMa; anchors.fill: parent; onClicked: Theme.keys.paste(copied.modelData) }
            }
        }
        ObButton { visible: kbd.clips.length > 0; semanticId: "clips-forget"; anchors.right: parent.right; anchors.bottom: parent.bottom; anchors.bottomMargin: 4; height: 40; kind: "ghost"; text: "Forget all"; onClicked: kbd.tell({ op: "unclip" }) }
        ObButton { semanticId: "clips-back"; anchors.left: parent.left; anchors.bottom: parent.bottom; anchors.bottomMargin: 4; height: 40; kind: "ghost"; text: "Keys"; onClicked: { kbd.sheet = ""; kbd.toolsOpen = false; } }
    }

    // ---- Moving around in text, marking it, and what can be done with it
    readonly property var edits: [
        { id: "home", text: "Start" }, { id: "up", pic: "upward" }, { id: "end", text: "End" }, { id: "all", text: "Select all" },
        { id: "left", pic: "back" }, { id: "mark", text: "Select" }, { id: "right", pic: "next" }, { id: "copy", text: "Copy" },
        { id: "wordleft", text: "Word left" }, { id: "down", pic: "down" }, { id: "wordright", text: "Word right" }, { id: "cut", text: "Cut" },
        { id: "keys", text: "Keys" }, { id: "erase", pic: "erase" }, { id: "undo", text: "Undo" }, { id: "paste", text: "Paste" }
    ]
    function editPress(k) {
        const inTerminal = kbd.kind === "terminal" || kbd.terminal;
        const send = (key, ctrl, shift) => { if (kbd.apps) kbd.tell({ op: "press", key: key, ctrl: ctrl, shift: shift }); };
        if (k === "keys") { kbd.sheet = ""; kbd.toolsOpen = false; kbd.marking = false; }
        else if (k === "mark") kbd.marking = !kbd.marking;
        else if (k === "paste") { Theme.keys.paste(); kbd.marking = false; }
        else if (k === "copy" || k === "cut") { send(k === "copy" ? "c" : "x", true, inTerminal); kbd.marking = false; }
        else if (k === "all") send("a", true, false);
        else if (k === "undo") send("z", true, false);
        else if (k === "wordleft" || k === "wordright") send(k.slice(4), true, kbd.marking);
        else if (!kbd.apps) kbd.key(k);
        else send(k, false, kbd.marking);
    }
    Repeater {
        model: kbd.sheet === "edit" ? kbd.edits : []
        delegate: Rectangle {
            id: editKey
            required property int index
            required property var modelData
            readonly property bool on: modelData.id === "mark" && kbd.marking
            // A box in a panel has its own way of marking text: press and hold in it
            readonly property bool can: kbd.apps || ["left", "right", "keys", "erase", "paste"].indexOf(modelData.id) >= 0
            objectName: "edit-" + modelData.id
            Accessible.role: Accessible.Button
            Accessible.name: modelData.text || modelData.id
            Accessible.onPressAction: kbd.editPress(modelData.id)
            readonly property int tall: kbd.keysH / 4
            x: kbd.x0 + index % 4 * kbd.wide / 4 + 4
            y: kbd.stripH + Math.floor(index / 4) * tall + 4
            width: kbd.wide / 4 - 8
            height: tall - 8
            radius: kbd.corner
            opacity: can ? 1 : Theme.disabledOpacity
            color: on ? Theme.c.accent : editMa.pressed ? Theme.alpha(Theme.c.fg, 0.26) : index % 4 === 3 || index > 11 ? kbd.other : kbd.plain
            Text { visible: !editKey.modelData.pic; anchors.centerIn: parent; text: editKey.modelData.text || ""; color: editKey.on ? Theme.onAccent : Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textMd }
            Glyph { visible: !!editKey.modelData.pic; anchors.centerIn: parent; name: editKey.modelData.pic || ""; size: Theme.iconLg; ink: Theme.c.fg }
            Timer { id: editRepeat; repeat: true; onTriggered: { editRepeat.interval = 70; kbd.editPress(editKey.modelData.id); } }
            MouseArea {
                id: editMa
                anchors.fill: parent
                enabled: editKey.can
                onPressed: { kbd.felt(); kbd.editPress(editKey.modelData.id); if (["left", "right", "up", "down", "erase", "wordleft", "wordright"].indexOf(editKey.modelData.id) >= 0) { editRepeat.interval = 380; editRepeat.restart(); } }
                onReleased: editRepeat.stop()
            }
        }
    }

    // Our engine doesn't draw again when the compositor has made the window taller, so something has to change then
    onImplicitHeightChanged: { grown.left = 4; grown.restart(); }
    Timer { id: grown; property int left: 0; interval: 50; repeat: true; onTriggered: { grown.left -= 1; speck.width = 1 + grown.left % 2; if (grown.left <= 0) grown.stop(); } }
    Rectangle { id: speck; anchors.bottom: parent.bottom; width: 1; height: 1; color: kbd.color }

    // ---- Above the finger
    Rectangle {
        id: bubble
        visible: false
        width: 60
        height: 66
        radius: Theme.radiusLg
        color: Theme.dark ? Theme.c.border : Theme.c.bg
        border.width: Theme.dark ? 0 : 1
        border.color: Theme.c.border
        Text { id: shown; anchors.horizontalCenter: parent.horizontalCenter; y: 8; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: 34 }
    }
    Rectangle {
        id: more
        property int each: 44
        visible: kbd.offered.length > 0
        height: 58
        radius: Theme.radiusLg
        color: Theme.dark ? Theme.c.border : Theme.c.bg
        border.width: 1
        border.color: Theme.c.border
        Repeater {
            model: kbd.offered
            delegate: Rectangle {
                required property int index
                required property string modelData
                x: 4 + index * more.each
                y: 4
                width: more.each
                height: 50
                radius: Theme.radius
                color: index === kbd.offerAt ? Theme.c.accent : "transparent"
                Text { anchors.centerIn: parent; text: parent.modelData; color: parent.index === kbd.offerAt ? Theme.onAccent : Theme.c.fg; font.family: Theme.font; font.pixelSize: more.each > 50 ? Theme.textMd : 24 }
            }
        }
    }
}
