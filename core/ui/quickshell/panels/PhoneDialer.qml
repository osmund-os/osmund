import QtQuick
import qs.controls
import qs.theme

// Phone: favourites, recent calls, contacts and the keypad. Everything to press is in the lower half.
Item {
    id: phone
    objectName: "phone-dialer"
    Accessible.role: Accessible.Pane
    Accessible.name: "Phone"
    property var comms: null           // PhoneComms
    signal closeRequested()
    signal contactRequested(int id)
    signal newContactRequested(string number)
    signal messageRequested(string number)

    property string tab: "recents"     // favourites | recents | contacts | keypad
    property string number: ""
    property int cursor: 0             // digits before the cursor
    property bool own: false
    onNumberChanged: if (!phone.own) phone.cursor = phone.number.length
    function put(next, at) { phone.own = true; phone.number = next; phone.cursor = Math.max(0, Math.min(next.length, at)); phone.own = false; }
    function digit(k) { if (phone.number.length < 30) phone.put(phone.number.slice(0, phone.cursor) + k + phone.number.slice(phone.cursor), phone.cursor + 1); }
    function wipeOne() { if (phone.cursor > 0) phone.put(phone.number.slice(0, phone.cursor - 1) + phone.number.slice(phone.cursor), phone.cursor - 1); }
    property var asking: null          // the recent call whose history may go
    readonly property string problem: phone.comms ? phone.comms.callsProblem : ""
    readonly property bool urgent: phone.comms !== null && phone.comms.emergency.indexOf(phone.number) >= 0
    readonly property var matches: phone.comms && phone.tab === "keypad" ? phone.comms.onKeypad(phone.number) : []

    function goBack() {
        if (phone.asking) { phone.asking = null; return true; }
        if (phone.tab === "contacts" && (keys.visible || find.text !== "")) { phone.searching = false; find.text = ""; return true; }
        return false;
    }
    property bool searching: false
    // Looking at the missed calls is what clears their count
    readonly property bool lookingAtMissed: phone.visible && phone.tab === "recents" && phone.comms !== null && phone.comms.missed > 0
    onLookingAtMissedChanged: if (phone.lookingAtMissed) phone.comms.ask({ cmd: "calls-seen" })

    function row(c, extra) {
        return Object.assign({ key: "person-" + c.id, id: c.id, title: c.name, letter: c.letter === "#" ? c.name.charAt(0) : c.letter, sub: c.numbers.length ? c.numbers[0].show : "No number",
                               action: c.numbers.length ? "info" : "", actionName: "Details of", number: c.numbers.length ? c.numbers[0].number : "" }, extra);
    }
    readonly property var rows: {
        if (!phone.comms) return [];
        if (phone.tab === "favourites") return phone.comms.contacts.filter(c => c.favourite).map(c => phone.row(c, {}));
        if (phone.tab === "recents") return phone.comms.recents.map(r => ({
            key: "recent-" + r.id, title: r.name + (r.count > 1 ? " (" + r.count + ")" : ""), name: r.name, number: r.key, warn: r.kind === "missed", contact: r.contact,
            sub: { missed: "Missed", declined: "Declined", incoming: "Incoming", outgoing: "Outgoing" }[r.kind] + (r.seconds > 0 ? ", " + phone.comms.length(r.seconds) : ""),
            side: phone.comms.when(r.started), glyph: r.kind === "outgoing" ? "outcall" : "incall", action: r.key === "" ? "" : "info", actionName: "Details of" }));
        const out = [], finding = find.text.trim() !== "";
        let letter = "";
        const list = phone.comms.search(find.text);
        for (let i = 0; i < list.length; i++) {
            if (!finding && list[i].letter !== letter) { letter = list[i].letter; out.push({ head: letter }); }
            out.push(phone.row(list[i], {}));
        }
        return out;
    }
    function details(r) {
        if (r.id) phone.contactRequested(r.id);
        else if (r.contact) phone.contactRequested(r.contact);
        else phone.asking = r;
    }
    function callRow(r) {
        if (r.number !== "") phone.comms.dial(r.number, r.name || r.title);
        else if (r.id) phone.contactRequested(r.id);
    }

    // ---- What is wrong, when something is
    Rectangle {
        id: banner
        visible: phone.problem !== ""
        x: Theme.space3
        y: Theme.space2
        width: parent.width - 2 * Theme.space3
        height: visible ? wrong.height + 24 : 0
        radius: Theme.radiusLg
        color: Theme.c.surface
        border.width: 1
        border.color: Theme.yellowText
        Text { id: wrong; x: 14; y: 12; width: parent.width - 28; wrapMode: Text.WordWrap; text: phone.problem; color: Theme.yellowText; font.family: Theme.font; font.pixelSize: Theme.textMd }
    }
    readonly property int top: banner.visible ? banner.y + banner.height + Theme.space2 : Theme.space2
    readonly property int bottom: phone.height - tabs.height

    PhoneRowList {
        id: list
        visible: phone.tab !== "keypad"
        y: phone.top
        width: parent.width
        height: phone.bottom - y - (phone.tab === "contacts" ? 64 : 0) - (keys.visible ? keys.height - tabs.height : 0)
        rows: phone.rows
        letters: phone.tab === "contacts" && find.text.trim() === ""
        empty: phone.tab === "favourites" ? "No favourites yet. Open a contact and press Favourite."
            : phone.tab === "recents" ? "No calls yet" : find.text.trim() !== "" ? "Nobody matches that" : "No contacts yet"
        onOpened: r => phone.callRow(r)
        onActed: r => phone.details(r)
        onHeld: r => phone.details(r)
    }
    PhoneEntry {
        id: find
        visible: phone.tab === "contacts"
        x: Theme.space3
        y: phone.bottom - 56 - (keys.visible ? keys.height - tabs.height : 0)
        width: parent.width - 2 * Theme.space3
        placeholder: "Search contacts"
        icon: "search"
        active: keys.visible
        onTapped: phone.searching = true
        onTextChanged: list.toTop()
    }

    // ---- Keypad
    Item {
        visible: phone.tab === "keypad"
        y: phone.top
        width: parent.width
        height: phone.bottom - y

        Column {
            anchors.bottom: typed.top
            anchors.bottomMargin: Theme.space2
            width: parent.width
            Repeater {
                model: phone.matches
                delegate: Rectangle {
                    id: match
                    required property var modelData
                    width: phone.width
                    height: 60
                    color: matchMa.pressed ? Theme.alpha(Theme.c.accent, Theme.selectedAlpha) : "transparent"
                    objectName: "match-" + modelData.contact.id
                    Accessible.role: Accessible.Button
                    Accessible.name: "Call " + modelData.contact.name + ", " + modelData.number.show
                    Accessible.onPressAction: phone.comms.dial(modelData.number.number, modelData.contact.name)
                    Text { x: 20; y: 10; width: parent.width - 100; elide: Text.ElideRight; text: match.modelData.contact.name; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold }
                    Text { x: 20; y: 33; text: match.modelData.number.label + "  " + match.modelData.number.show; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
                    Glyph { anchors.right: parent.right; anchors.rightMargin: 28; anchors.verticalCenter: parent.verticalCenter; name: "phone"; size: Theme.iconLg }
                    MouseArea { id: matchMa; anchors.fill: parent; onClicked: phone.comms.dial(match.modelData.number.number, match.modelData.contact.name) }
                }
            }
        }
        ObButton {
            visible: phone.number !== "" && phone.matches.length === 0 && !phone.urgent
            semanticId: "dialer-add"
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.bottom: typed.top
            anchors.bottomMargin: Theme.space3
            text: "Add to contacts"
            onClicked: phone.newContactRequested(phone.number)
        }
        // The one thing a person must know before they rely on it
        Text {
            visible: phone.urgent && phone.problem !== ""
            anchors.bottom: typed.top
            anchors.bottomMargin: Theme.space3
            x: 20
            width: parent.width - 40
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.WordWrap
            text: (phone.comms ? phone.comms.modem.short : "") + ". This phone may not reach " + phone.number + " now. If you can, use another phone."
            color: Theme.redText
            font.family: Theme.font
            font.pixelSize: Theme.textLg
            font.weight: Font.DemiBold
        }
        Text {
            id: typed
            anchors.bottom: pad.top
            anchors.bottomMargin: Theme.space3
            x: 20
            width: parent.width - 40
            height: 44
            horizontalAlignment: Text.AlignHCenter
            verticalAlignment: Text.AlignVCenter
            text: phone.number
            color: Theme.c.fg
            font.family: Theme.mono
            font.pixelSize: phone.number.length > 16 ? Theme.textLg : Theme.textXl
            font.weight: Font.Medium
            Accessible.role: Accessible.StaticText
            Accessible.name: phone.number === "" ? "No number typed" : phone.number
            // Tap or drag between two digits to change them there
            readonly property real cell: font.pixelSize * 0.6
            readonly property real left: (width - phone.number.length * cell) / 2
            Rectangle {
                visible: phone.number !== ""
                x: typed.left + phone.cursor * typed.cell
                anchors.verticalCenter: parent.verticalCenter
                width: 2
                height: typed.font.pixelSize + 8
                color: Theme.c.accent
            }
            MouseArea {
                anchors.fill: parent
                function at(x) { phone.cursor = Math.max(0, Math.min(phone.number.length, Math.round((x - typed.left) / typed.cell))); }
                onPressed: m => at(m.x)
                onPositionChanged: m => { if (pressed) at(m.x); }
            }
        }
        PhoneKeys {
            id: pad
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.bottom: dialRow.top
            anchors.bottomMargin: Theme.space3
            onPressed: k => phone.digit(k)
            onHeldZero: { phone.wipeOne(); phone.digit("+"); }
        }
        Item {
            id: dialRow
            anchors.bottom: parent.bottom
            anchors.bottomMargin: Theme.space3
            width: parent.width
            height: 72
            Rectangle {
                anchors.centerIn: parent
                width: 132
                height: 68
                radius: 34
                color: callMa.pressed ? Qt.darker(Theme.c.green, 1.18) : Theme.c.green
                opacity: phone.number === "" && !callMa.last ? Theme.disabledOpacity : 1
                objectName: "dialer-call"
                Accessible.role: Accessible.Button
                Accessible.name: phone.number === "" ? "Call again" : "Call " + phone.number
                Accessible.onPressAction: callMa.go()
                Glyph { anchors.centerIn: parent; name: "phone"; size: 30; ink: Theme.onColor(Theme.c.green) }
                MouseArea {
                    id: callMa
                    anchors.fill: parent
                    readonly property var last: phone.comms ? phone.comms.recents.find(r => r.kind === "outgoing") : null
                    // With nothing typed, the last number comes back to be looked at first
                    function go() { if (phone.number !== "") { phone.comms.dial(phone.number, phone.matches.length === 1 && phone.matches[0].number.key.slice(-9) === phone.number.slice(-9) ? phone.matches[0].contact.name : ""); phone.number = ""; } else if (last) phone.number = last.key; }
                    onClicked: go()
                }
            }
            Item {
                visible: phone.number !== ""
                anchors.right: parent.right
                anchors.rightMargin: 40
                anchors.verticalCenter: parent.verticalCenter
                width: 72
                height: 68
                objectName: "dialer-backspace"
                Accessible.role: Accessible.Button
                Accessible.name: "Delete"
                Accessible.onPressAction: phone.wipeOne()
                Glyph { anchors.centerIn: parent; name: "erase"; size: 28; ink: wipe.pressed ? Theme.c.muted : Theme.c.fg }
                MouseArea { id: wipe; anchors.fill: parent; onClicked: phone.wipeOne() }
                Timer { interval: 500; running: wipe.pressed; onTriggered: phone.number = "" }
            }
        }
    }

    // ---- Tabs
    Rectangle {
        id: tabs
        anchors.bottom: parent.bottom
        width: parent.width
        height: 68
        color: Theme.c.bg
        Rectangle { width: parent.width; height: 1; color: Theme.c.border }
        Row {
            anchors.fill: parent
            Repeater {
                model: [ { id: "favourites", name: "Favourites", glyph: "star" }, { id: "recents", name: "Recents", glyph: "clock" }, { id: "contacts", name: "Contacts", glyph: "user" }, { id: "keypad", name: "Keypad", glyph: "keypad" } ]
                delegate: Item {
                    id: tab
                    required property var modelData
                    readonly property bool on: phone.tab === modelData.id
                    width: Math.floor(phone.width / 4)
                    height: 68
                    objectName: "tab-" + modelData.id
                    Accessible.role: Accessible.PageTab
                    Accessible.name: modelData.name + (missedDot.visible ? ", " + phone.comms.missed + " missed" : "")
                    Accessible.onPressAction: phone.tab = modelData.id
                    Rectangle { anchors.horizontalCenter: parent.horizontalCenter; y: 7; width: 64; height: 32; radius: 16; color: tab.on ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : "transparent" }
                    Glyph { anchors.horizontalCenter: parent.horizontalCenter; y: 11; name: tab.modelData.glyph; size: Theme.iconLg; stroke: tab.modelData.id === "keypad" ? 3 : 1.75; ink: tab.on ? Theme.c.fg : Theme.c.muted }
                    Text { anchors.horizontalCenter: parent.horizontalCenter; y: 43; text: tab.modelData.name; color: tab.on ? Theme.c.fg : Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: tab.on ? Font.DemiBold : Font.Normal }
                    Rectangle {
                        id: missedDot
                        visible: tab.modelData.id === "recents" && phone.comms !== null && phone.comms.missed > 0
                        x: parent.width / 2 + 8
                        y: 6
                        width: 20
                        height: 20
                        radius: Theme.radius
                        color: Theme.c.accent
                        Text { anchors.centerIn: parent; text: phone.comms ? Math.min(99, phone.comms.missed) : ""; color: Theme.onAccent; font.family: Theme.font; font.pixelSize: Theme.textXs; font.weight: Font.Bold }
                    }
                    MouseArea { anchors.fill: parent; onClicked: { phone.searching = false; phone.asking = null; phone.tab = tab.modelData.id; } }
                }
            }
        }
    }

    // ---- A number that is not in contacts
    Rectangle {
        visible: phone.asking !== null
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        height: 5 * 56 + 60
        color: Theme.c.surface
        MouseArea { anchors.fill: parent }
        Rectangle { width: parent.width; height: 1; color: Theme.c.border }
        Column {
            x: Theme.space4
            y: Theme.space4
            width: parent.width - 2 * Theme.space4
            spacing: Theme.space2
            Text { height: 28; text: phone.asking ? phone.asking.name : ""; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textLg; font.weight: Font.DemiBold }
            ObButton { semanticId: "recent-call"; width: parent.width; kind: "primary"; text: "Call"; onClicked: { const a = phone.asking; phone.asking = null; phone.comms.dial(a.number, a.name); } }
            ObButton { semanticId: "recent-text"; width: parent.width; text: "Send a message"; onClicked: { const a = phone.asking; phone.asking = null; phone.messageRequested(a.number); } }
            ObButton { semanticId: "recent-add"; width: parent.width; text: "Add to contacts"; onClicked: { const a = phone.asking; phone.asking = null; phone.newContactRequested(a.name); } }
            ObButton { semanticId: "recent-delete"; width: parent.width; text: "Delete these calls"; onClicked: { const a = phone.asking; phone.asking = null; phone.comms.ask({ cmd: "calls-delete", number: a.number }); } }
            ObButton { semanticId: "recent-close"; width: parent.width; kind: "ghost"; text: "Close"; onClicked: phone.asking = null }
        }
    }

    TouchKeyboard {
        id: keys
        visible: phone.tab === "contacts" && phone.searching
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        into: find
        kind: "search"
        onKeyPressed: t => find.type(t)
        onBackspacePressed: find.erase()
        onEnterPressed: phone.searching = false
    }
}
