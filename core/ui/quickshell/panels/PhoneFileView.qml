import Quickshell
import QtQuick
import qs.controls
import qs.theme

// One file, looked at: a picture, text or sound. Two fingers, or a double tap, make a picture bigger and a finger
// moves it. Our engine passes on one finger only so far: there, tapping twice and sliding up or down without letting
// go does what two fingers do.
Rectangle {
    id: view
    objectName: "file-view"
    Accessible.role: Accessible.Pane
    Accessible.name: view.name
    property var link: null            // PhoneFilesLink
    property var file: null            // { as, path, name }
    property string wrong: ""
    readonly property string path: view.file ? view.file.path : ""
    readonly property string shownAs: view.file ? view.file.as : ""
    readonly property string name: view.file ? view.file.name : ""
    readonly property int dots: Quickshell.screens.length ? Quickshell.screens[0].devicePixelRatio || 1 : 1
    signal closeRequested()
    property var tools: [ { id: "share", name: "Share" }, { id: "trash", name: "Delete" } ]
    signal toolPressed(string id)      // one that isn't Share or Delete
    signal shareRequested()
    signal deleteRequested()
    signal otherRequested(int step)    // the picture before or after
    color: view.shownAs === "picture" ? "#000000" : Theme.c.bg       // lint-ok: pictures are looked at on black
    readonly property color ink: view.shownAs === "picture" ? "#ffffff" : Theme.c.fg       // lint-ok: over a picture
    MouseArea { anchors.fill: parent }

    // From the file itself: what is worked out from it may not be yet
    onFileChanged: {
        const f = view.file;
        view.wrong = "";
        view.source = "";
        view.small();
        view.bars = true;
        view.lines = [];
        view.lineFrom = 0;
        view.lineCount = 0;
        view.lineAsked = -1;
        paper.go(0);
        view.sound = null;
        if (!f || !view.link) return;
        if (f.as === "picture") view.link.ask({ cmd: "picture", path: f.path, wide: Math.round(view.width * view.dots), high: Math.round(view.height * view.dots) });
        else if (f.as === "text") view.link.ask({ cmd: "text", path: f.path, columns: Math.floor((view.width - 32) / view.cell) });
        else if (f.as === "sound") view.link.ask({ cmd: "sound", "do": "start", path: f.path });
    }
    function heard(e) {
        if (e.path !== undefined && e.path !== view.path) return;
        if (e.e === "picture") { view.wide = e.w / view.dots; view.high = e.h / view.dots; view.source = "file://" + e.file; }
        else if (e.e === "part") { if (view.zoom > 1 && e.path === view.path) view.part = "file://" + e.file; }
        else if (e.e === "text") { view.lineCount = e.n; view.cut = e.cut; view.lines = e.lines; view.lineFrom = 0; }
        else if (e.e === "lines") { view.lineFrom = e.from; view.lines = e.lines; view.lineAsked = -1; }
        else if (e.e === "sound") { if (!slide.pressed) view.sound = e; }
        else if (e.e === "cannot") view.wrong = e.text;
    }
    // Back makes a picture small again first
    function goBack() { if (view.zoom > 1) { view.small(); return true; } return false; }

    // ---- A picture
    property string source: ""
    property string part: ""           // what is in view while it is big, sharp
    property bool bars: true
    property real zoom: 1
    property real wide: 0              // how big it is when all of it shows
    property real high: 0
    property real midX: 0.5            // which spot of it is in the middle
    property real midY: 0.5
    property real slid: 0              // a finger on its way to the picture beside this one
    readonly property real picX: view.width / 2 - view.midX * view.wide * view.zoom + view.slid
    readonly property real picY: view.height / 2 - view.midY * view.high * view.zoom
    function keep(mid, all, box) { const half = box / 2 / all; return half >= 0.5 ? 0.5 : Math.max(half, Math.min(1 - half, mid)); }
    function small() { view.zoom = 1; view.midX = 0.5; view.midY = 0.5; view.part = ""; }
    function big(x, y) { view.zoomTo(Math.max(2.5, view.width / Math.max(1, view.wide), Math.min(4, view.height / Math.max(1, view.high))), x, y); }
    // What is under x and y stays there
    function zoomTo(to, x, y) {
        const z = Math.max(1, Math.min(8, to));
        view.part = "";
        const mx = (x - view.picX) / view.wide, my = (y - view.picY) / view.high;
        view.zoom = z;
        view.midX = view.keep(mx + (view.width / 2 - x) / view.wide / z, view.wide * z, view.width);
        view.midY = view.keep(my + (view.height / 2 - y) / view.high / z, view.high * z, view.height);
        sharp.restart();
    }
    // Once the finger rests
    Timer {
        id: sharp
        interval: 160
        onTriggered: {
            if (view.zoom <= 1) return;
            const w = view.wide * view.zoom, h = view.high * view.zoom;
            const pw = Math.min(view.width, w), ph = Math.min(view.height, h);
            view.link.ask({ cmd: "part", path: view.path, x: Math.max(0, -view.picX) / w, y: Math.max(0, -view.picY) / h, w: pw / w, h: ph / h, wide: Math.round(pw * view.dots), high: Math.round(ph * view.dots) });
        }
    }
    Item {
        visible: view.shownAs === "picture"
        anchors.fill: parent
        clip: true
        Image {
            visible: view.source !== ""
            x: Math.round(view.picX)
            y: Math.round(view.picY)
            width: Math.round(view.wide * view.zoom)
            height: Math.round(view.high * view.zoom)
            source: view.source
            cache: false
        }
        Image { visible: view.part !== ""; anchors.centerIn: parent; width: Math.min(view.width, Math.round(view.wide * view.zoom)); height: Math.min(view.height, Math.round(view.high * view.zoom)); source: view.part; cache: false }
        Text { visible: view.source === "" && view.wrong === ""; anchors.centerIn: parent; text: "Opening"; color: view.ink; font.family: Theme.font; font.pixelSize: Theme.text }
        MouseArea {
            id: finger
            objectName: "picture-finger"
            anchors.fill: parent
            enabled: view.shownAs === "picture"
            property real fromX: 0
            property real fromY: 0
            property real midX: 0
            property real midY: 0
            property bool moved: false
            property bool zooms: false     // the second of two taps, still down
            property real zoomFrom: 1
            onPressed: m => { fromX = m.x; fromY = m.y; midX = view.midX; midY = view.midY; moved = false; zooms = tapped.running && view.source !== ""; zoomFrom = view.zoom; }
            onPositionChanged: m => {
                if (!finger.pressed || (!moved && Math.abs(m.x - fromX) + Math.abs(m.y - fromY) < 12)) return;
                moved = true;
                if (zooms) { tapped.stop(); view.zoomTo(zoomFrom * Math.exp((m.y - fromY) / 160), fromX, fromY); return; }
                if (pinch.active) return;
                if (view.zoom <= 1) { view.slid = Math.abs(m.x - fromX) > Math.abs(m.y - fromY) ? Math.round(m.x - fromX) : 0; return; }
                view.part = "";
                view.midX = view.keep(midX - (m.x - fromX) / view.wide / view.zoom, view.wide * view.zoom, view.width);
                view.midY = view.keep(midY - (m.y - fromY) / view.high / view.zoom, view.high * view.zoom, view.height);
            }
            onReleased: m => {
                const across = m.x - fromX, down = m.y - fromY;
                view.slid = 0;
                if (moved && zooms) { if (view.zoom < 1.08) view.small(); else sharp.restart(); return; }
                if (moved && view.zoom > 1) { sharp.restart(); return; }
                if (moved) {
                    if (Math.abs(across) > 60 && Math.abs(across) > Math.abs(down)) view.otherRequested(across < 0 ? 1 : -1);
                    else if (down > 120) view.closeRequested();
                    return;
                }
                // One tap shows and hides the bars, two make it bigger
                if (tapped.running) { tapped.stop(); if (view.zoom > 1) view.small(); else if (view.source !== "") view.big(m.x, m.y); }
                else tapped.restart();
            }
        }
        PinchHandler {
            id: pinch
            target: null
            enabled: view.shownAs === "picture" && view.source !== ""
            property real from: 1
            onActiveChanged: { if (pinch.active) { pinch.from = view.zoom; view.slid = 0; } else if (view.zoom < 1.08) view.small(); else sharp.restart(); }
            onActiveScaleChanged: if (pinch.active) view.zoomTo(pinch.from * pinch.activeScale, pinch.centroid.position.x, pinch.centroid.position.y)
        }
        Timer { id: tapped; interval: 280; onTriggered: view.bars = !view.bars }
    }

    // ---- Text. Only the lines in view are there.
    readonly property int textSize: Theme.textMd
    readonly property real cell: view.textSize * 0.6
    readonly property int lineH: 21
    property var lines: []
    property int lineFrom: 0
    property int lineCount: 0
    property int lineAsked: -1
    property bool cut: false
    readonly property int lineTop: Math.max(0, Math.floor(paper.at / view.lineH))
    onLineTopChanged: {
        const want = Math.max(0, view.lineTop - 70), end = view.lineFrom + view.lines.length;
        if (view.shownAs !== "text" || view.lineAsked >= 0) return;
        if ((view.lineTop + 60 > end && end < view.lineCount) || view.lineTop < view.lineFrom) { view.lineAsked = want; view.link.ask({ cmd: "lines", from: want }); }
    }
    Item {
        visible: view.shownAs === "text"
        y: 64
        width: parent.width
        height: parent.height - 64
        clip: true
        Repeater {
            model: view.shownAs === "text" ? Math.ceil((view.height - 64) / view.lineH) + 1 : 0
            delegate: Text {
                required property int index
                x: 16
                y: index * view.lineH - (paper.at > 0 ? paper.at % view.lineH : paper.at)
                height: view.lineH
                text: view.lines[view.lineTop + index - view.lineFrom] || ""
                textFormat: Text.PlainText
                color: Theme.c.fg
                font.family: Theme.mono
                font.pixelSize: view.textSize
            }
        }
        PhoneGlide { id: paper; objectName: "text-glide"; enabled: view.shownAs === "text"; anchors.fill: parent; most: Math.max(0, view.lineCount * view.lineH + 80 - height) }
        Text { visible: view.cut && paper.at > paper.most - 60; anchors.horizontalCenter: parent.horizontalCenter; anchors.bottom: parent.bottom; anchors.bottomMargin: 20; text: "The file goes on. Only its start is shown"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
    }

    // ---- Sound
    property var sound: null           // { on, at, length, seeks }
    function clock(s) { const n = Math.floor(s), m = Math.floor(n / 60); return m + ":" + String(n % 60).padStart(2, "0"); }
    function seek(to) { view.sound = Object.assign({}, view.sound, { at: to }); view.link.ask({ cmd: "sound", "do": "seek", path: view.path, at: to }); }
    Item {
        visible: view.shownAs === "sound" && view.wrong === ""
        anchors.fill: parent
        Rectangle {
            anchors.horizontalCenter: parent.horizontalCenter
            y: Math.round(parent.height * 0.18)
            width: 200
            height: 200
            radius: Theme.phoneAndroid ? 100 : Theme.radiusLg
            color: Theme.phoneAndroid ? Theme.c.accent2 : Theme.c.surface
            border.width: Theme.phoneOsmund ? 1 : 0
            border.color: Theme.c.border
            Glyph { anchors.centerIn: parent; name: "sound"; size: 96; stroke: 1.25; ink: Theme.phoneAndroid ? Theme.onColor(Theme.c.accent2) : Theme.c.fg }
        }
        Text {
            y: Math.round(parent.height * 0.18) + 232
            x: 24
            width: parent.width - 48
            horizontalAlignment: Text.AlignHCenter
            elide: Text.ElideRight
            text: view.name
            textFormat: Text.PlainText
            color: Theme.c.fg
            font.family: Theme.font
            font.pixelSize: Theme.textLg
            font.weight: Font.DemiBold
        }
        Item {
            id: way
            visible: view.sound !== null && view.sound.length > 0
            x: 32
            width: parent.width - 64
            height: 64
            anchors.bottom: buttons.top
            anchors.bottomMargin: 20
            property real pick: 0
            readonly property real share: slide.pressed ? way.pick : view.sound && view.sound.length > 0 ? view.sound.at / view.sound.length : 0
            objectName: "sound-place"
            Accessible.role: Accessible.Slider
            Accessible.name: "Place in the sound, " + place.text
            Rectangle { y: 13; width: parent.width; height: 6; radius: 3; color: Theme.c.border }
            Rectangle { y: 13; width: Math.round(parent.width * way.share); height: 6; radius: 3; color: Theme.c.accent }
            Rectangle { x: Math.round(parent.width * way.share) - 9; y: 7; width: 18; height: 18; radius: 9; color: Theme.c.accent }
            Text { id: place; y: 36; text: view.sound ? view.clock(way.share * view.sound.length) : ""; color: Theme.c.muted; font.family: Theme.mono; font.pixelSize: Theme.textSm }
            Text { y: 36; anchors.right: parent.right; text: view.sound ? view.clock(view.sound.length) : ""; color: Theme.c.muted; font.family: Theme.mono; font.pixelSize: Theme.textSm }
            MouseArea {
                id: slide
                anchors.fill: parent
                function to(x) { way.pick = Math.max(0, Math.min(1, x / width)); }
                onPressed: m => slide.to(m.x)
                onPositionChanged: m => { if (slide.pressed) slide.to(m.x); }
                onReleased: m => view.seek(way.pick * view.sound.length)
            }
        }
        Text { visible: view.sound !== null && view.sound.length === 0; anchors.horizontalCenter: parent.horizontalCenter; anchors.bottom: buttons.top; anchors.bottomMargin: 44; text: view.sound ? view.clock(view.sound.at) : ""; color: Theme.c.muted; font.family: Theme.mono; font.pixelSize: Theme.textLg }
        Row {
            id: buttons
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.bottom: parent.bottom
            anchors.bottomMargin: 110
            spacing: 24
            ObButton { opacity: view.sound && view.sound.seeks ? 1 : 0; enabled_: opacity > 0; height: Theme.controlH; semanticId: "sound-back"; anchors.verticalCenter: parent.verticalCenter; width: 88; text: "− 15 s"; accessibleName: "Back 15 seconds"; onClicked: view.seek(Math.max(0, view.sound.at - 15)) }
            Rectangle {
                width: 80
                height: 80
                radius: 40
                color: playMa.pressed ? Qt.darker(Theme.c.accent, 1.18) : Theme.c.accent
                readonly property bool on: view.sound !== null && view.sound.on
                function press() { view.link.ask({ cmd: "sound", "do": view.sound === null ? "start" : on ? "pause" : "play", path: view.path }); }
                objectName: "sound-play"
                Accessible.role: Accessible.Button
                Accessible.name: on ? "Pause" : "Play"
                Accessible.onPressAction: press()
                Glyph { anchors.centerIn: parent; name: parent.on ? "pause" : "play"; size: 38; stroke: 2.5; ink: Theme.onAccent }
                MouseArea { id: playMa; anchors.fill: parent; onClicked: parent.press() }
            }
            ObButton { opacity: view.sound && view.sound.seeks ? 1 : 0; enabled_: opacity > 0; height: Theme.controlH; semanticId: "sound-on"; anchors.verticalCenter: parent.verticalCenter; width: 88; text: "+ 15 s"; accessibleName: "On 15 seconds"; onClicked: view.seek(Math.min(view.sound.length, view.sound.at + 15)) }
        }
    }

    Text { visible: view.wrong !== ""; x: 40; width: parent.width - 80; anchors.verticalCenter: parent.verticalCenter; horizontalAlignment: Text.AlignHCenter; wrapMode: Text.WordWrap; text: view.wrong; color: view.ink; font.family: Theme.font; font.pixelSize: Theme.text }

    // ---- The bars
    Rectangle {
        visible: view.shownAs !== "picture" || view.bars
        width: parent.width
        height: 64
        color: view.shownAs === "picture" ? "#8c000000" : Theme.c.bg       // lint-ok: over a picture
        Item {
            width: 60
            height: 64
            objectName: "view-close"
            Accessible.role: Accessible.Button
            Accessible.name: "Close"
            Accessible.onPressAction: view.closeRequested()
            Glyph { anchors.centerIn: parent; name: "back"; size: 26; ink: view.ink }
            MouseArea { anchors.fill: parent; onClicked: view.closeRequested() }
        }
        Text { x: 60; width: parent.width - 68 - view.tools.length * 56; anchors.verticalCenter: parent.verticalCenter; elide: Text.ElideRight; text: view.shownAs === "sound" ? "" : view.name; textFormat: Text.PlainText; color: view.ink; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold }
        Row {
            anchors.right: parent.right
            anchors.rightMargin: 4
            Repeater {
                model: view.tools
                delegate: Item {
                    id: tool
                    required property var modelData
                    width: 56
                    height: 64
                    objectName: "view-" + modelData.id
                    Accessible.role: Accessible.Button
                    Accessible.name: modelData.name
                    Accessible.onPressAction: tool.go()
                    function go() { if (tool.modelData.id === "share") view.shareRequested(); else if (tool.modelData.id === "trash") view.deleteRequested(); else view.toolPressed(tool.modelData.id); }
                    Glyph { anchors.centerIn: parent; name: tool.modelData.id; size: Theme.iconLg; ink: view.ink }
                    MouseArea { anchors.fill: parent; onClicked: tool.go() }
                }
            }
        }
    }
}
