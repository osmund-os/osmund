import QtQuick
import qs.controls
import qs.theme

// Settings, Bluetooth: on or off, what others see this phone as, the devices it knows, those near, and where sound
// goes. Every pairing is a question here, and there is no other place for one.
Rectangle {
    id: blu
    objectName: "phone-bluetooth"
    Accessible.role: Accessible.Pane
    Accessible.name: "Bluetooth"
    property var radio: null           // PhoneBluez, to ask things
    property var now: ({ present: false, on: false, name: "", searching: false, devices: [], near: [], ask: null, note: { id: 0, text: "" }, outputs: [], set: {} })
    readonly property var question: blu.now.ask
    readonly property bool asking: blu.question !== null || blu.leaving !== null
    property string chosen: ""         // the device that is open in the list
    property var leaving: null         // one that is about to be forgotten
    property bool naming: false
    property string trouble: ""        // why something asked for here didn't work

    function ask(request) { blu.trouble = ""; if (blu.radio) blu.radio.ask(request, r => { blu.trouble = r.ok ? "" : r.error; }); }
    onVisibleChanged: { blu.chosen = ""; blu.leaving = null; blu.trouble = ""; blu.stopNaming(); picker.end(); }
    readonly property int askId: blu.question ? blu.question.id : 0
    onAskIdChanged: { codeBox.text = ""; blu.trouble = ""; blu.stopNaming(); blu.leaving = null; picker.end(); }
    function stopNaming() { blu.naming = false; }
    function startNaming() { nameBox.text = blu.now.name; blu.naming = true; }
    function keepName() { blu.stopNaming(); if (nameBox.text.trim() !== blu.now.name) blu.ask({ cmd: "name", name: nameBox.text }); }
    function answer(yes) { if (blu.question) blu.ask({ cmd: "answer", ask: blu.question.id, yes: yes, code: codeBox.text }); }
    // Back, one step at a time. A question counts as no. False when there is nothing left to go back from
    function goBack() {
        if (picker.box) picker.end();
        else if (blu.question) blu.answer(false);
        else if (blu.leaving) blu.leaving = null;
        else if (blu.naming) blu.stopNaming();
        else if (blu.chosen !== "") blu.chosen = "";
        else return false;
        return true;
    }
    readonly property var glyphs: ({ headphones: "headphones", speaker: "sound", car: "car", keyboard: "keyboard", mouse: "mouse", watch: "watch", phone: "phone", computer: "computer", game: "gamepad" })
    function glyph(kind) { return blu.glyphs[kind] || "bluetooth"; }
    function kindName(kind) { return ({ headphones: "Headphones", speaker: "Speaker", car: "Car", keyboard: "Keyboard", mouse: "Mouse", watch: "Watch", phone: "Phone", computer: "Computer", game: "Game controller" })[kind] || "Other device"; }
    function how(d) {
        if (d.doing === "pairing") return "Pairing…";
        if (d.doing === "connecting") return "Connecting…";
        if (d.doing === "disconnecting") return "Disconnecting…";
        return [d.twin !== "" ? "ends in " + d.twin : "", !d.known ? blu.kindName(d.kind) : d.connected ? "Connected" : "Not connected", d.battery !== null ? "Battery " + d.battery + "%" : ""].filter(t => t !== "").join(" · ");
    }
    color: Theme.c.bg

    component Head: Text { color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textLg; font.weight: Font.DemiBold }
    component Words: Text { width: col.width; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; wrapMode: Text.WordWrap; textFormat: Text.PlainText }
    component Card: Rectangle { width: col.width; radius: Theme.panelRadius(Theme.radiusLg); color: Theme.c.surface; border.width: Theme.phoneOsmund ? 1 : 0; border.color: Theme.c.border }

    Flickable {
        id: scroller
        anchors.fill: parent
        anchors.bottomMargin: blu.naming ? keys.height : 0
        contentHeight: col.height + 32
        clip: true
        Column {
            id: col
            x: 16
            width: parent.width - 32
            spacing: 14
            Item {
                width: parent.width
                height: DisplaySafeArea.low ? 48 : 64
                Text { anchors.verticalCenter: parent.verticalCenter; text: "Bluetooth"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: 28; font.weight: Font.Bold }
            }
            Card {
                height: power.height + 16
                visible: blu.now.present
                PhoneSwitch { id: power; objectName: "bluetooth-power"; x: 16; y: 8; width: parent.width - 32; label: blu.now.on ? "On" : "Off"; checked: blu.now.on; onToggled: if (blu.radio) blu.radio.power(!blu.now.on) }
            }
            Words { visible: !blu.now.present; text: "This phone's Bluetooth isn't there. If it stays like this, restart the phone." }
            Words { visible: text !== ""; color: Theme.c.fg; font.pixelSize: Theme.text; text: blu.trouble !== "" && !blu.question ? blu.trouble : blu.now.note.text }

            // ---- Devices this phone is paired with
            Head { visible: blu.now.devices.length > 0; text: "Your devices" }
            Card {
                visible: blu.now.devices.length > 0
                height: list.height
                Column {
                    id: list
                    width: parent.width
                    Repeater {
                        model: blu.now.devices
                        delegate: Item {
                            id: row
                            required property var modelData
                            required property int index
                            readonly property bool open: blu.chosen === modelData.id
                            objectName: "device-" + modelData.id
                            Accessible.role: Accessible.Button
                            Accessible.name: modelData.name + ", " + blu.how(modelData)
                            Accessible.onPressAction: row.choose()
                            function choose() { blu.chosen = row.open ? "" : row.modelData.id; }
                            width: list.width
                            height: 68 + (row.open ? more.height + 14 : 0)
                            Rectangle { width: parent.width - 8; x: 4; y: 4; height: 60; radius: Theme.radius; color: rowMa.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : "transparent" }
                            Rectangle { visible: row.index > 0; x: 56; width: parent.width - 56; height: 1; color: Theme.c.border }
                            Glyph { x: 18; y: 23; name: blu.glyph(row.modelData.kind); size: 22; ink: row.modelData.connected ? Theme.c.accent : Theme.c.muted }
                            Text { x: 56; y: 13; width: parent.width - 96; text: row.modelData.name; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold; elide: Text.ElideRight }
                            Text { x: 56; y: 36; width: parent.width - 96; text: blu.how(row.modelData); textFormat: Text.PlainText; color: row.modelData.connected ? Theme.greenText : Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; elide: Text.ElideRight }
                            Glyph { anchors.right: parent.right; anchors.rightMargin: 14; y: 26; name: row.open ? "upward" : "down"; size: 16; ink: Theme.c.muted }
                            MouseArea { id: rowMa; width: parent.width; height: 68; onClicked: row.choose() }
                            Column {
                                id: more
                                visible: row.open
                                x: 16
                                y: 68
                                width: parent.width - 32
                                spacing: 10
                                Row {
                                    width: parent.width
                                    spacing: 10
                                    ObButton { semanticId: "device-connect"; width: Math.floor((parent.width - 10) / 2); height: Theme.controlH; kind: row.modelData.connected ? "secondary" : "primary"; enabled: row.modelData.doing === "" && blu.now.on; text: row.modelData.connected ? "Disconnect" : "Connect"; onClicked: blu.ask({ cmd: row.modelData.connected ? "disconnect" : "connect", id: row.modelData.id }) }
                                    ObButton { semanticId: "device-forget"; width: Math.floor((parent.width - 10) / 2); height: Theme.controlH; text: "Forget"; enabled: row.modelData.doing === ""; onClicked: blu.leaving = row.modelData }
                                }
                                PhoneSwitch { visible: row.modelData.kind === "keyboard"; width: parent.width; label: "Keep the on-screen keyboard too"; checked: blu.now.set.keys_too === true; onToggled: blu.ask({ cmd: "set", name: "keys_too", on: blu.now.set.keys_too !== true }) }
                                PhoneSwitch { visible: row.modelData.kind === "headphones" || row.modelData.kind === "car"; width: parent.width; label: "Its play button answers a call"; checked: blu.now.set.answers === true; onToggled: blu.ask({ cmd: "set", name: "answers", on: blu.now.set.answers !== true }) }
                                Words { visible: row.modelData.kind === "headphones" || row.modelData.kind === "car"; width: parent.width; text: "You talk and listen on the phone itself. The sound of calls doesn't go to Bluetooth yet." }
                            }
                        }
                    }
                }
            }

            // ---- Where sound goes, once there is a choice
            Head { visible: outs.visible; text: "Play sound on" }
            Card {
                id: outs
                visible: blu.now.on && blu.now.outputs.length > 1
                height: places.height
                Column {
                    id: places
                    width: parent.width
                    Repeater {
                        model: blu.now.outputs
                        delegate: Item {
                            id: place
                            required property var modelData
                            required property int index
                            objectName: "output-" + modelData.id
                            Accessible.role: Accessible.RadioButton
                            Accessible.name: modelData.name
                            Accessible.checked: modelData.current
                            Accessible.onPressAction: place.choose()
                            function choose() { if (!place.modelData.current) blu.ask({ cmd: "output", id: place.modelData.id }); }
                            width: places.width
                            height: 56
                            Rectangle { anchors.fill: parent; anchors.margins: 4; radius: Theme.radius; color: placeMa.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : "transparent" }
                            Rectangle { visible: place.index > 0; x: 56; width: parent.width - 56; height: 1; color: Theme.c.border }
                            Glyph { x: 18; anchors.verticalCenter: parent.verticalCenter; name: place.modelData.bluetooth ? "bluetooth" : "sound"; size: 22; ink: Theme.c.fg }
                            Text { x: 56; width: parent.width - 100; anchors.verticalCenter: parent.verticalCenter; text: place.modelData.name; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; elide: Text.ElideRight }
                            Glyph { visible: place.modelData.current; anchors.right: parent.right; anchors.rightMargin: 14; anchors.verticalCenter: parent.verticalCenter; name: "check"; size: 20; ink: Theme.c.accent }
                            MouseArea { id: placeMa; anchors.fill: parent; onClicked: place.choose() }
                        }
                    }
                }
            }
            PhoneSlider { visible: outs.visible; width: parent.width; name: "Volume"; icon: "sound"; read: ["/usr/lib/osmund/volume", "get"]; field: "media"; write: ["/usr/lib/osmund/volume", "set", "media"]; least: 0 }

            // ---- What is near
            Item {
                visible: blu.now.on
                width: parent.width
                height: nearHead.height
                Head { id: nearHead; text: "Near this phone" }
                Text { anchors.right: parent.right; anchors.baseline: nearHead.baseline; text: blu.now.searching ? "Looking…" : ""; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
            }
            Card {
                visible: blu.now.on && blu.now.near.length > 0
                height: others.height
                Column {
                    id: others
                    width: parent.width
                    Repeater {
                        model: blu.now.near
                        delegate: Item {
                            id: other
                            required property var modelData
                            required property int index
                            objectName: "near-" + modelData.id
                            Accessible.role: Accessible.Button
                            Accessible.name: "Pair with " + modelData.name + ", " + blu.how(modelData)
                            Accessible.onPressAction: other.choose()
                            function choose() { if (other.modelData.doing === "") blu.ask({ cmd: "pair", id: other.modelData.id }); }
                            width: others.width
                            height: 64
                            Rectangle { anchors.fill: parent; anchors.margins: 4; radius: Theme.radius; color: otherMa.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : "transparent" }
                            Rectangle { visible: other.index > 0; x: 56; width: parent.width - 56; height: 1; color: Theme.c.border }
                            Glyph { x: 18; anchors.verticalCenter: parent.verticalCenter; name: blu.glyph(other.modelData.kind); size: 22; ink: Theme.c.fg }
                            Text { x: 56; y: 11; width: parent.width - 76; text: other.modelData.name; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold; elide: Text.ElideRight }
                            Text { x: 56; y: 34; width: parent.width - 76; text: blu.how(other.modelData); textFormat: Text.PlainText; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; elide: Text.ElideRight }
                            MouseArea { id: otherMa; anchors.fill: parent; onClicked: other.choose() }
                        }
                    }
                }
            }
            Words { visible: blu.now.on; text: (blu.now.near.length === 0 ? "Put the other device in pairing mode. For most headphones, hold their button until a light blinks. " : "") + "While this page is open, others near you can find this phone. Nothing pairs unless you say yes here." }

            // ---- What others see
            Head { visible: blu.now.on; text: "This phone's name" }
            Card {
                visible: blu.now.on && !blu.naming
                objectName: "bluetooth-name"
                Accessible.role: Accessible.Button
                Accessible.name: "Change this phone's name, " + blu.now.name
                Accessible.onPressAction: blu.startNaming()
                height: 56
                Text { x: 18; width: parent.width - 64; anchors.verticalCenter: parent.verticalCenter; text: blu.now.name; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; elide: Text.ElideRight }
                Glyph { anchors.right: parent.right; anchors.rightMargin: 16; anchors.verticalCenter: parent.verticalCenter; name: "edit"; size: 18; ink: Theme.c.muted }
                MouseArea { anchors.fill: parent; onClicked: blu.startNaming() }
            }
            PhoneEntry { id: nameBox; visible: blu.naming; width: parent.width; placeholder: "Name"; most: 40; active: blu.naming; marks: picker; page: scroller; pageTall: col.height }
            Row {
                visible: blu.naming
                spacing: 10
                ObButton { semanticId: "name-cancel"; width: Math.floor((col.width - 10) / 2); height: Theme.controlH; text: "Cancel"; onClicked: blu.stopNaming() }
                ObButton { semanticId: "name-keep"; width: Math.floor((col.width - 10) / 2); height: Theme.controlH; kind: "primary"; text: "Save"; onClicked: blu.keepName() }
            }
        }
    }
    onNamingChanged: if (blu.naming) toName.restart()
    // Once the box and the keyboard have their places
    Timer { id: toName; interval: 50; onTriggered: scroller.contentY = Math.max(0, scroller.contentHeight - scroller.height) }

    // ---- The question, over everything else here. Only its own buttons answer it
    Rectangle {
        visible: blu.question !== null
        anchors.fill: parent
        color: Theme.alpha(Theme.c.bg, 0.86)
        MouseArea { anchors.fill: parent }
    }
    Rectangle {
        id: sheet
        objectName: "bluetooth-question"
        Accessible.role: Accessible.Dialog
        Accessible.name: title.text
        readonly property string kind: blu.question ? blu.question.kind : ""
        readonly property string who: blu.question ? blu.question.name : ""
        readonly property bool typed: sheet.kind === "pin" || sheet.kind === "passkey"
        readonly property int pad: DisplaySafeArea.low ? 12 : 20
        visible: blu.question !== null
        x: 12
        width: parent.width - 24
        height: words.height + 2 * sheet.pad
        y: { const room = parent.height - (codeKeys.visible ? codeKeys.height : 0); return Math.max(4, room - height - (DisplaySafeArea.low ? 8 : 16)); }
        radius: Theme.panelRadius(Theme.radiusLg)
        color: Theme.c.surface
        border.width: 1
        border.color: Theme.c.border
        Column {
            id: words
            x: sheet.pad
            y: sheet.pad
            width: parent.width - 2 * sheet.pad
            spacing: DisplaySafeArea.low ? 8 : 14
            Row {
                spacing: 10
                Glyph { anchors.verticalCenter: parent.verticalCenter; name: blu.glyph(blu.question ? blu.question.what : ""); size: 24; ink: Theme.c.accent }
                Text {
                    id: title
                    width: words.width - 34
                    text: blu.question && blu.question.theirs ? "“" + sheet.who + "” wants to pair with this phone" : sheet.kind === "pair" ? "Pair with “" + sheet.who + "”?" : "Pairing with “" + sheet.who + "”"
                    textFormat: Text.PlainText
                    color: Theme.c.fg
                    font.family: Theme.font
                    font.pixelSize: Theme.textLg
                    font.weight: Font.DemiBold
                    wrapMode: Text.Wrap
                }
            }
            Text {
                // The good half of a broken screen has no room for it above the keyboard: the box says it then
                visible: !(sheet.typed && DisplaySafeArea.low)
                width: parent.width
                text: sheet.kind === "confirm" ? "Does “" + sheet.who + "” show this same number?"
                    : sheet.kind === "show" ? "Type this on “" + sheet.who + "”, then press Enter there."
                    : sheet.kind === "pin" ? "Type the code for it. It is on the device or in its booklet, often 0000 or 1234."
                    : sheet.kind === "passkey" ? "Type the number that “" + sheet.who + "” shows."
                    : sheet.kind === "allow" ? "Say yes only if you have just asked for this on that device. There is no number to compare."
                    : "Only pair with a device you know. It can connect by itself from then on."
                textFormat: Text.PlainText
                color: Theme.c.muted
                font.family: Theme.font
                font.pixelSize: Theme.text
                wrapMode: Text.Wrap
            }
            Text {
                visible: sheet.kind === "confirm" || sheet.kind === "show"
                objectName: "bluetooth-code"
                Accessible.role: Accessible.StaticText
                Accessible.name: text
                width: parent.width
                horizontalAlignment: Text.AlignHCenter
                text: { const c = blu.question ? blu.question.code : ""; return /^[0-9]{6}$/.test(c) ? c.slice(0, 3) + " " + c.slice(3) : c; }
                textFormat: Text.PlainText
                color: Theme.c.fg
                font.family: Theme.mono
                font.pixelSize: Theme.textDisplay
                font.weight: Font.DemiBold
            }
            Text { visible: sheet.kind === "show" && blu.question.typed > 0; width: parent.width; horizontalAlignment: Text.AlignHCenter; text: visible ? blu.question.typed + " typed so far" : ""; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
            PhoneEntry { id: codeBox; visible: sheet.typed; width: parent.width; placeholder: !DisplaySafeArea.low ? "Code" : sheet.kind === "pin" ? "Its code, often 0000 or 1234" : "The number it shows"; most: sheet.kind === "passkey" ? 6 : 16; active: sheet.typed; marks: picker; color: Theme.c.bg }
            Text { visible: blu.trouble !== ""; width: parent.width; text: blu.trouble; textFormat: Text.PlainText; color: Theme.redText; font.family: Theme.font; font.pixelSize: Theme.text; wrapMode: Text.Wrap }
            Row {
                spacing: 10
                ObButton { semanticId: "pair-no"; width: sheet.kind === "show" ? words.width : Math.floor((words.width - 10) / 2); height: Theme.controlH; text: sheet.kind === "confirm" ? "No" : sheet.kind === "allow" ? "Don't pair" : "Cancel"; onClicked: blu.answer(false) }
                ObButton { semanticId: "pair-yes"; visible: sheet.kind !== "show"; width: Math.floor((words.width - 10) / 2); height: Theme.controlH; kind: "primary"; enabled: !sheet.typed || codeBox.text !== ""; text: sheet.kind === "confirm" ? "Yes, the same" : "Pair"; onClicked: blu.answer(true) }
            }
        }
    }
    PhoneConfirm {
        visible: blu.leaving !== null && blu.question === null
        question: blu.leaving ? "Forget “" + blu.leaving.name + "”? To use it again you have to pair it again." : ""
        yes: "Forget"
        onConfirmed: { blu.ask({ cmd: "forget", id: blu.leaving.id }); blu.leaving = null; blu.chosen = ""; }
        onCancelled: blu.leaving = null
    }
    TouchKeyboard {
        id: keys
        visible: blu.naming && blu.question === null
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        into: nameBox
        kind: "name"
        enter: "done"
        onKeyPressed: t => nameBox.type(t)
        onBackspacePressed: nameBox.erase()
        onEnterPressed: blu.keepName()
    }
    // A code may have letters, and nothing of it is guessed or learned
    TouchKeyboard {
        id: codeKeys
        visible: sheet.typed
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        into: codeBox
        kind: sheet.kind === "passkey" ? "number" : "password"
        secret: true
        enter: "go"
        onKeyPressed: t => codeBox.type(t)
        onBackspacePressed: codeBox.erase()
        onEnterPressed: if (codeBox.text !== "") blu.answer(true)
    }
    PhoneSelect { id: picker; keysH: keys.visible ? keys.height : codeKeys.visible ? codeKeys.height : 0 }
}
