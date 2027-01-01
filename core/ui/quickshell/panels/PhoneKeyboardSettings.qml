import QtQuick
import qs.controls
import qs.theme

// Settings, Keyboard. KeyLink keeps what is chosen in ~/.config/osmund/keyboard.json, and the keys and the program
// that types follow at once.
Column {
    id: page
    property var apps: []              // open apps, to give one a terminal's keys
    property var set: ({})
    property bool forgot: false
    signal termKeysRequested()
    spacing: 10
    function look() { if (Theme.keys) page.set = Theme.keys.set; }
    function choose(what) { if (!Theme.keys) return; Theme.keys.choose(what); page.look(); }
    onVisibleChanged: { page.forgot = false; page.look(); }
    Component.onCompleted: page.look()
    Connections { target: Theme; function onKeysHeard() { if (page.visible) page.look(); } }

    component Head: Text { color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
    component Words: Text { width: page.width; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; wrapMode: Text.WordWrap }

    Head { text: "Height" }
    PhoneChoice { width: page.width; name: "Height"; options: [{ id: 0.88, name: "Low" }, { id: 1, name: "Usual" }, { id: 1.12, name: "High" }]; chosen: page.set.size || 1; onPicked: id => page.choose({ size: id }) }
    Head { text: "Which hand" }
    PhoneChoice { width: page.width; name: "Which hand"; options: [{ id: "left", name: "Left" }, { id: "", name: "Both" }, { id: "right", name: "Right" }]; chosen: page.set.hand || ""; onPicked: id => page.choose({ hand: id }) }
    Head { text: "Layout" }
    PhoneChoice { width: page.width; name: "Layout"; options: [{ id: "gb", name: "UK" }, { id: "us", name: "US" }, { id: "dvorak", name: "Dvorak" }]; chosen: page.set.layout || "gb"; onPicked: id => page.choose({ layout: id }) }
    PhoneChoice { width: page.width; name: "Other layouts"; options: [{ id: "de", name: "German" }, { id: "fr", name: "French" }, { id: "es", name: "Spanish" }]; chosen: page.set.layout || "gb"; onPicked: id => page.choose({ layout: id }) }
    Head { text: "Vibration when a key is pressed" }
    PhoneChoice { width: page.width; name: "Vibration"; options: [{ id: 0, name: "Off" }, { id: 15, name: "Light" }, { id: 30, name: "Usual" }, { id: 50, name: "Firm" }]; chosen: page.set.vibration === false ? 0 : page.set.strength || 30
        onPicked: id => { page.choose(id === 0 ? { vibration: false } : { vibration: true, strength: id }); tryOut.restart(); } }
    // Once the program has read the choice, so it can be felt
    Timer { id: tryOut; interval: 150; onTriggered: if (Theme.keys) Theme.keys.send({ op: "down" }) }
    PhoneSwitch { width: page.width; label: "Key sound"; checked: page.set.sound === true; onToggled: { page.choose({ sound: page.set.sound !== true }); tryOut.restart(); } }
    PhoneSwitch { width: page.width; label: "Swipe across letters to write (trial)"; checked: page.set.swipe === true; onToggled: page.choose({ swipe: page.set.swipe !== true }) }
    Repeater {
        model: [
            { id: "digits", name: "Row of numbers" }, { id: "suggestions", name: "Suggest words" }, { id: "correction", name: "Put slips right" },
            { id: "capitals", name: "Capital at the start of a sentence" }, { id: "full_stop", name: "Two spaces make a full stop" }, { id: "learning", name: "Learn the words you use" }
        ]
        delegate: PhoneSwitch {
            required property var modelData
            width: page.width
            label: modelData.name
            checked: page.set[modelData.id] !== false
            onToggled: { const what = {}; what[modelData.id] = page.set[modelData.id] === false; page.choose(what); }
        }
    }
    ObButton { semanticId: "keyboard-forget"; width: page.width; text: page.forgot ? "Forgotten" : "Forget learned words"; onClicked: { if (Theme.keys) Theme.keys.send({ op: "forget" }); page.forgot = true; } }
    Words { text: "Key sounds are as loud as the ringer, and Silent silences them." }
    Words { text: "Words are guessed on this phone and never sent anywhere. Nothing is learned or suggested in password boxes, addresses, numbers or terminals. Slips are put right in British English only." }
    ObButton { semanticId: "keyboard-termkeys"; width: page.width; text: "Choose the terminal keys"; onClicked: page.termKeysRequested() }
    Head { visible: page.apps.length > 0; text: "Terminal keys in open apps" }
    Repeater {
        model: page.apps.filter(a => !a.terminal && a.app !== "")
        delegate: PhoneSwitch {
            required property var modelData
            width: page.width
            label: modelData.title || modelData.app
            checked: (page.set.terminals || []).indexOf(modelData.app) >= 0
            onToggled: { const had = page.set.terminals || []; page.choose({ terminals: had.indexOf(modelData.app) >= 0 ? had.filter(a => a !== modelData.app) : had.concat([modelData.app]) }); }
        }
    }
    Words { text: "Every terminal has them already. In any other app they are in the strip above the keys." }
}
