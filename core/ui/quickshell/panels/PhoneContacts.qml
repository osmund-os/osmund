import QtQuick
import qs.controls
import qs.theme

// The address book that Phone and Messages share.
Item {
    id: people
    objectName: "phone-contacts"
    Accessible.role: Accessible.Pane
    Accessible.name: "Contacts"
    property var comms: null           // PhoneComms
    signal closeRequested()
    signal messageRequested(string number)

    property string page: "list"       // list | view | edit | files
    property int openId: 0
    property string note: ""
    property bool confirming: false
    readonly property var person: people.comms ? people.comms.contact(people.openId) : null

    // What is being edited
    property var draft: ({ id: 0, favourite: false })
    property var draftNumbers: []      // { label, number }
    property var field: null           // the box being typed in
    property int numberAt: -1          // or which number is
    property var numberBox: null

    function open(id) { people.openId = id; people.page = "view"; people.confirming = false; people.note = ""; }
    function edit(c, number) {
        people.draft = c ? { id: c.id, favourite: c.favourite } : { id: 0, favourite: false };
        nameBox.text = c ? c.name : "";
        emailBox.text = c ? c.email : "";
        notesBox.text = c ? c.notes : "";
        people.draftNumbers = c ? c.numbers.map(n => ({ label: n.label, number: n.number })) : [{ label: "Mobile", number: number || "" }];
        people.note = "";
        people.page = "edit";
        people.typeIn(c ? null : nameBox, -1);
    }
    function typeIn(box, at) {
        people.field = box;
        people.numberAt = at;
    }
    function typed(t) {
        if (people.numberAt >= 0) {
            if (people.numberBox) people.numberBox.type(t);
        } else if (people.field) {
            people.field.type(t);
        }
    }
    function erased() {
        if (people.numberAt >= 0) { if (people.numberBox) people.numberBox.erase(); }
        else if (people.field) people.field.erase();
    }
    function setNumber(at, what) { people.draftNumbers = people.draftNumbers.map((n, i) => i === at ? Object.assign({}, n, what) : n); }
    function save() {
        people.comms.ask({ cmd: "contact-save", id: people.draft.id, name: nameBox.text, email: emailBox.text, notes: notesBox.text,
                           favourite: people.draft.favourite, numbers: people.draftNumbers }, r => {
            if (!r.ok) { people.note = r.error; return; }
            people.typeIn(null, -1);
            people.open(r.id);
        });
    }
    // Back, one step at a time. False when there is nothing left to go back from.
    onVisibleChanged: if (!people.visible) picker.end()
    function goBack() {
        if (picker.box) { picker.end(); return true; }
        if (people.confirming) { people.confirming = false; return true; }
        if (people.page === "edit" && (people.field || people.numberAt >= 0)) { people.typeIn(null, -1); return true; }
        if (people.page === "edit" && people.draft.id > 0) { people.page = "view"; return true; }
        if (people.page === "list" && (people.field || find.text !== "")) { people.field = null; find.text = ""; return true; }
        if (people.page === "list") return false;
        people.field = null;
        people.note = "";
        people.page = "list";
        return true;
    }

    readonly property var rows: {
        if (!people.comms) return [];
        const out = [], finding = find.text.trim() !== "";
        let letter = "";
        const list = people.comms.search(find.text);
        for (let i = 0; i < list.length; i++) {
            const c = list[i];
            if (!finding && c.letter !== letter) { letter = c.letter; out.push({ head: letter }); }
            out.push({ key: "contact-" + c.id, id: c.id, title: c.name, letter: c.letter === "#" ? c.name.charAt(0) : c.letter,
                       sub: c.numbers.length ? c.numbers[0].show : c.email, action: c.numbers.length ? "phone" : "", number: c.numbers.length ? c.numbers[0].number : "" });
        }
        return out;
    }

    // ---- The top line
    Item {
        width: parent.width
        height: 64
        ObButton { visible: people.page !== "list"; semanticId: "contacts-back"; height: Theme.controlH; x: Theme.space3; y: Theme.space2; kind: "ghost"; text: people.page === "edit" ? "Cancel" : "Back"
            onClicked: { people.field = null; people.numberAt = -1; people.goBack(); } }
        Text {
            x: people.page === "list" ? 20 : 0
            width: people.page === "list" ? implicitWidth : parent.width
            horizontalAlignment: people.page === "list" ? Text.AlignLeft : Text.AlignHCenter
            anchors.verticalCenter: parent.verticalCenter
            text: people.page === "edit" ? (people.draft.id ? "Edit contact" : "New contact") : people.page === "files" ? "Import and export" : people.page === "view" ? "" : "Contacts"
            color: Theme.c.fg
            font.family: Theme.font
            font.pixelSize: people.page === "list" ? Theme.textXl : Theme.textLg
            font.weight: Font.Bold
        }
        ObButton { visible: people.page === "list"; semanticId: "contacts-files"; anchors.right: parent.right; anchors.rightMargin: Theme.space3; y: Theme.space2; kind: "ghost"; text: "Import, export"
            onClicked: { people.note = ""; people.field = null; people.page = "files"; files.look(); } }
        ObButton { visible: people.page === "edit"; semanticId: "contacts-save"; anchors.right: parent.right; anchors.rightMargin: Theme.space3; y: Theme.space2; kind: "primary"; text: "Save"; onClicked: people.save() }
    }

    // ---- Everyone
    PhoneRowList {
        id: list
        visible: people.page === "list"
        y: 64
        width: parent.width
        height: parent.height - 64 - 76 - (keys.visible ? keys.height : 0)
        rows: people.rows
        letters: find.text.trim() === ""
        empty: !people.comms || !people.comms.loaded ? "" : find.text.trim() !== "" ? "Nobody matches that" : "No contacts yet. Add one, or import a contacts file from another phone."
        onOpened: r => { people.field = null; people.open(r.id); }
        onActed: r => people.comms.dial(r.number, r.title)
    }
    Row {
        visible: people.page === "list"
        x: Theme.space3
        y: parent.height - 64 - (keys.visible ? keys.height : 0)
        spacing: Theme.space2
        PhoneEntry { id: find; marks: picker; width: people.width - 2 * Theme.space3 - Theme.space2 - 92; placeholder: "Search contacts"; icon: "search"; active: people.field === find; onTapped: people.typeIn(find, -1); onTextChanged: list.toTop() }
        ObButton { semanticId: "contacts-add"; width: 92; kind: "primary"; text: "Add"; onClicked: people.edit(null, "") }
    }

    // ---- One person
    Flickable {
        id: cardPage
        visible: people.page === "view" && people.person !== null
        y: 64
        width: parent.width
        height: parent.height - 64 - 76
        contentHeight: picker.still ? 0 : card.height + 24
        clip: true
        Column {
            id: card
            x: Theme.space4
            width: parent.width - 2 * Theme.space4
            spacing: Theme.space3
            Rectangle {
                anchors.horizontalCenter: parent.horizontalCenter
                width: 104
                height: 104
                radius: 52
                color: Theme.c.surface
                border.width: 1
                border.color: Theme.c.border
                Text { anchors.centerIn: parent; text: people.person ? people.person.name.charAt(0).toUpperCase() : ""; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textDisplay; font.weight: Font.DemiBold }
            }
            PhoneText { width: parent.width; align: Text.AlignHCenter; text: people.person ? people.person.name : ""; size: Theme.textXl; face: "b"; marks: picker; page: cardPage; pageTall: card.height + 24 }
            Text { visible: people.note !== ""; width: parent.width; horizontalAlignment: Text.AlignHCenter; wrapMode: Text.WordWrap; text: people.note; color: Theme.redText; font.family: Theme.font; font.pixelSize: Theme.textMd }
            Repeater {
                model: people.person ? people.person.numbers : []
                delegate: Rectangle {
                    id: num
                    required property var modelData
                    width: card.width
                    height: 72
                    radius: Theme.radiusLg
                    color: Theme.c.surface
                    border.width: 1
                    border.color: Theme.c.border
                    PhoneText { x: Theme.space4; y: 14; width: Math.min(naturalWidth + 1, card.width - 190); most: 1; text: num.modelData.show; size: Theme.textLg; reach: 12; marks: picker; page: cardPage; pageTall: card.height + 24 }
                    Text { x: Theme.space4; y: 42; text: num.modelData.label; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
                    Row {
                        anchors.right: parent.right
                        anchors.rightMargin: Theme.space3
                        anchors.verticalCenter: parent.verticalCenter
                        spacing: Theme.space2
                        ObButton { semanticId: "text-" + num.modelData.key; text: "Text"; onClicked: people.messageRequested(num.modelData.number) }
                        ObButton { semanticId: "call-" + num.modelData.key; kind: "primary"; text: "Call"; onClicked: people.comms.dial(num.modelData.number, people.person.name) }
                    }
                }
            }
            Repeater {
                model: people.person ? [{ name: "Email", value: people.person.email }, { name: "Notes", value: people.person.notes }].filter(f => f.value !== "") : []
                delegate: Column {
                    required property var modelData
                    width: card.width
                    spacing: 2
                    Text { x: Theme.space4; text: modelData.name; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
                    PhoneText { x: Theme.space4; width: parent.width - 2 * Theme.space4; text: modelData.value; linked: true; reach: 8; marks: picker; page: cardPage; pageTall: card.height + 24 }
                }
            }
        }
    }
    Row {
        visible: people.page === "view" && people.person !== null && !people.confirming
        x: Theme.space3
        y: parent.height - 64
        spacing: Theme.space2
        readonly property int each: Math.floor((people.width - 2 * Theme.space3 - 2 * Theme.space2) / 3)
        ObButton { semanticId: "contact-favourite"; height: Theme.controlH; width: parent.each; text: people.person && people.person.favourite ? "Not favourite" : "Favourite"
            onClicked: people.comms.ask({ cmd: "contact-star", id: people.openId, on: !people.person.favourite }) }
        ObButton { semanticId: "contact-edit"; width: parent.each; text: "Edit"; onClicked: people.edit(people.person, "") }
        ObButton { semanticId: "contact-delete"; width: parent.each; text: "Delete"; onClicked: people.confirming = true }
    }
    PhoneConfirm {
        visible: people.page === "view" && people.confirming
        question: "Delete " + (people.person ? people.person.name : "") + "? Calls and messages stay."
        yes: "Delete"
        onCancelled: people.confirming = false
        onConfirmed: { people.confirming = false; people.comms.ask({ cmd: "contact-delete", id: people.openId }, r => { if (r.ok) people.page = "list"; else people.note = r.error; }); }
    }

    // ---- Adding and editing
    Flickable {
        id: sheet
        visible: people.page === "edit"
        y: 64
        width: parent.width
        height: parent.height - 64 - (keys.visible ? keys.height : 0)
        contentHeight: picker.still ? 0 : form.height + 24
        clip: true
        Column {
            id: form
            x: Theme.space4
            width: parent.width - 2 * Theme.space4
            spacing: Theme.space3
            Text { visible: people.note !== ""; width: parent.width; wrapMode: Text.WordWrap; text: people.note; color: Theme.redText; font.family: Theme.font; font.pixelSize: Theme.textMd }
            PhoneEntry { id: nameBox; marks: picker; page: sheet; pageTall: form.height + 24; width: form.width; placeholder: "Name"; active: people.field === nameBox; onTapped: people.typeIn(nameBox, -1) }
            Repeater {
                model: people.draftNumbers.length
                delegate: Row {
                    id: line
                    required property int index
                    readonly property var number: people.draftNumbers[index] || { label: "", number: "" }
                    spacing: Theme.space2
                    // A tap goes to the next kind
                    ObButton {
                        semanticId: "number-label-" + line.index
                        width: 92
                        height: Theme.controlH
                        text: line.number.label
                        accessibleName: line.number.label + ", change"
                        onClicked: { const all = ["Mobile", "Home", "Work", "Other"]; people.setNumber(line.index, { label: all[(all.indexOf(line.number.label) + 1) % 4] }); }
                    }
                    PhoneEntry { id: numberEntry; numbers: true; marks: picker; page: sheet; pageTall: form.height + 24; width: form.width - 92 - 52 - 2 * Theme.space2; placeholder: "Number"; given: true; most: 30; text: line.number.number; active: people.numberAt === line.index; onEdited: next => people.setNumber(line.index, { number: next }); onTapped: { people.numberBox = numberEntry; people.typeIn(null, line.index); } }
                    Item {
                        width: 52
                        height: Theme.controlH
                        objectName: "number-remove-" + line.index
                        Accessible.role: Accessible.Button
                        Accessible.name: "Remove this number"
                        Glyph { anchors.centerIn: parent; name: "close"; size: Theme.icon; ink: Theme.c.muted }
                        MouseArea { anchors.fill: parent; onClicked: { const at = line.index; people.typeIn(null, -1); people.draftNumbers = people.draftNumbers.filter((n, i) => i !== at); } }
                    }
                }
            }
            ObButton { semanticId: "number-add"; text: "Add a number"; onClicked: { people.draftNumbers = people.draftNumbers.concat([{ label: "Mobile", number: "" }]); people.typeIn(null, people.draftNumbers.length - 1); } }
            PhoneEntry { id: emailBox; marks: picker; page: sheet; pageTall: form.height + 24; width: form.width; placeholder: "Email"; active: people.field === emailBox; onTapped: people.typeIn(emailBox, -1) }
            PhoneEntry { id: notesBox; marks: picker; page: sheet; pageTall: form.height + 24; width: form.width; placeholder: "Notes"; lines: 5; most: 2000; active: people.field === notesBox; onTapped: people.typeIn(notesBox, -1) }
            ObButton { semanticId: "edit-favourite"; height: Theme.controlH; text: people.draft.favourite ? "In favourites. Take out" : "Add to favourites"; onClicked: people.draft = { id: people.draft.id, favourite: !people.draft.favourite } }
        }
    }

    // ---- Files
    Item {
        id: files
        visible: people.page === "files"
        y: 64
        width: parent.width
        height: parent.height - 64
        property var found: []
        function look() { people.comms.ask({ cmd: "contacts-files" }, r => { files.found = r.ok ? r.files : []; }); }
        Text {
            id: how
            x: 20
            width: parent.width - 40
            wrapMode: Text.WordWrap
            text: people.note !== "" ? people.note : "Pick a contacts file (.vcf) to import. OSmund looks in Downloads, Documents and Desktop."
            color: people.note !== "" ? Theme.c.fg : Theme.c.muted
            font.family: Theme.font
            font.pixelSize: Theme.text
        }
        PhoneRowList {
            y: how.height + Theme.space3
            width: parent.width
            height: parent.height - y - 76
            rows: files.found.map(f => ({ key: f.path, title: f.name, sub: f.folder, glyph: "folder", path: f.path }))
            empty: "No contacts files found"
            onOpened: r => { people.note = "Importing " + r.title;
                people.comms.ask({ cmd: "contacts-import", path: r.path }, a => { people.note = !a.ok ? a.error : a.added + (a.added === 1 ? " contact" : " contacts") + " added" + (a.already ? ", " + a.already + " already here" : ""); }); }
        }
        ObButton { semanticId: "contacts-export"; x: Theme.space3; y: parent.height - 64; width: parent.width - 2 * Theme.space3; text: "Export all contacts to Documents"
            onClicked: people.comms.ask({ cmd: "contacts-export" }, r => { people.note = r.ok ? r.count + (r.count === 1 ? " contact" : " contacts") + " saved in " + r.path : r.error; files.look(); }) }
    }

    TouchKeyboard {
        id: keys
        visible: people.field !== null || people.numberAt >= 0
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        into: people.numberAt >= 0 ? people.numberBox : people.field
        kind: people.numberAt >= 0 ? "phone" : people.field === emailBox ? "email" : people.field === find ? "search" : people.field === nameBox ? "name" : "text"
        lines: people.field === notesBox
        enter: people.field === notesBox || people.field === find ? "" : "done"
        onKeyPressed: t => people.typed(t)
        onBackspacePressed: people.erased()
        onEnterPressed: { if (people.field === notesBox) notesBox.type("\n"); else if (people.page === "list") people.field = null; else people.typeIn(null, -1); }
    }
    PhoneSelect { id: picker; keysH: keys.visible ? keys.height : 0 }
}
