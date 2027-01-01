import Quickshell
import QtQuick
import qs.panels
import qs.theme

// What the panels need to pick text: how wide letters are, the clipboard, and /usr/lib/osmund/text
// (osmund-text), which says what a piece of text is and what can be done with it. The session makes one and
// puts it in Theme.words. Without it, as during setup, boxes still type; only picking is missing.
Item {
    id: words
    visible: false
    // What a person tapped: { id, value, ... }. The session does it, and asks first where that is due
    signal acted(var act)
    signal said(string text)
    function act(a) {
        if (a.id !== "copy") { words.acted(a); return; }
        words.copy(a.value, false);
        words.said("Copied");
    }

    // ---- The clipboard
    PhoneClip { id: clip }
    function copy(text, secret) { clip.copy(text, secret); }
    function clipText() { return clip.held; }
    function clipLook() { clip.look(); }

    // ---- What a text is
    PhoneAsk { id: reader; helper: Quickshell.env("OSMUND_TEXT_HELPER") || "/usr/lib/osmund/text" }
    function ask(request, done) { reader.ask(request, done); }
    // The links and numbers in a text, or null while they are looked for: then Theme.wordsLinked() says so.
    // Many texts that come at once are asked about at once
    property var links: ({})
    property var wanted: []
    property int kept: 0
    function linksOf(text) {
        const had = words.links["t" + text];
        if (had !== undefined) return had;
        if (words.wanted.indexOf(text) < 0) { words.wanted = words.wanted.concat([text]); soon.restart(); }
        return null;
    }
    Timer {
        id: soon
        interval: 15
        onTriggered: {
            const texts = words.wanted;
            words.wanted = [];
            if (texts.length === 0) return;
            words.ask({ cmd: "links", texts: texts }, (r, asked) => {
                if (!r.ok) return;
                const texts = asked.texts;
                if (words.kept > 1000) { words.links = {}; words.kept = 0; }
                for (let i = 0; i < texts.length; i++) words.links["t" + texts[i]] = r.links[i];
                words.kept += texts.length;
                Theme.wordsLinked();
            });
        }
    }

    // ---- How wide letters are, for each face: r regular, s semibold, b bold, m the one-width face.
    // Measured once each, 32 at a time and large, so that the rounding is lost
    readonly property var faces: ({ r: { family: Theme.font, weight: Font.Normal }, s: { family: Theme.font, weight: Font.DemiBold }, b: { family: Theme.font, weight: Font.Bold }, m: { family: Theme.mono, weight: Font.Normal } })
    property var wide: ({})
    property var measured: []
    property var due: ({})             // every letter that was ever asked about
    function em(face, c) {
        if (face === "m" && c < "\u007f") return 0.6;
        const w = words.wide[face + c];
        return w === undefined ? 0.6 : w;
    }
    // True when every letter is known. Otherwise Theme.wordsMeasured() follows in a moment
    function learn(face, text) {
        const fresh = [];
        let known = true;
        for (let i = 0; i < text.length;) {
            const c = text.charAt(i);
            if (c === "") { i += 1; continue; }
            i += c.length;
            if (c === "\n" || face === "m" && c < "\u007f") continue;
            const key = face + c;
            if (words.wide[key] === undefined) known = false;
            if (words.due[key]) continue;
            words.due[key] = true;
            fresh.push({ face: face, c: c });
        }
        if (fresh.length > 0) words.measured = words.measured.concat(fresh);
        return known;
    }
    Repeater {
        model: words.measured
        delegate: Text {
            required property var modelData
            visible: false
            text: modelData.c.repeat(32)
            textFormat: Text.PlainText
            font.family: words.faces[modelData.face].family
            font.weight: words.faces[modelData.face].weight
            font.pixelSize: 160
            readonly property real em: implicitWidth / 5120
            onEmChanged: { words.wide[modelData.face + modelData.c] = em; told.restart(); }
        }
    }
    Timer { id: told; interval: 20; onTriggered: Theme.wordsMeasured() }
}
