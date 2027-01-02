import QtQuick
import qs.controls
import qs.theme

// Your contacts, to choose from: one and what is wanted of it, or several. Whoever asked sees only the choice.
Rectangle {
    id: pick
    property var comms: null
    property bool many: false
    property string want: "phone"      // with one: phone | email
    property string title: ""
    signal picked(var ids)             // with many
    signal value(string text)          // with one
    signal closed()
    property var ids: ({})
    color: Theme.c.bg
    objectName: "pick-people"
    Accessible.role: Accessible.Pane
    Accessible.name: pick.title
    onVisibleChanged: if (pick.visible) pick.ids = ({})
    readonly property int count: Object.keys(pick.ids).length
    readonly property var rows: {
        if (!pick.visible || !pick.comms) return [];
        const out = [];
        for (const c of pick.comms.contacts) {
            if (pick.many) out.push({ key: "pick-" + c.id, id: String(c.id), title: c.name, sub: c.numbers.length ? c.numbers[0].show : c.email, letter: c.letter, glyph: pick.ids[c.id] ? "check" : "" });
            else if (pick.want === "email") { if (c.email) out.push({ key: "pick-" + c.id, title: c.name, sub: c.email, letter: c.letter, give: c.email }); }
            else if (pick.want === "phone") for (let i = 0; i < c.numbers.length; i++) out.push({ key: "pick-" + c.id + "-" + i, title: c.name, sub: c.numbers[i].show, letter: c.letter, give: c.numbers[i].number });
        }
        return out;
    }
    function tap(r) {
        if (!pick.many) { pick.value(r.give); return; }
        const n = Object.assign({}, pick.ids);
        if (n[r.id]) delete n[r.id]; else n[r.id] = true;
        pick.ids = n;
    }
    MouseArea { anchors.fill: parent }
    Text { x: 20; width: parent.width - 120; height: 64; verticalAlignment: Text.AlignVCenter; elide: Text.ElideRight; text: pick.title; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textLg; font.weight: Font.Bold }
    ObButton { semanticId: "people-close"; anchors.right: parent.right; anchors.rightMargin: Theme.space3; y: Theme.space2; height: Theme.controlH; kind: "ghost"; text: "Cancel"; onClicked: pick.closed() }
    PhoneRowList {
        y: 64
        width: parent.width
        height: parent.height - y - (pick.many ? 80 : 0)
        rows: pick.rows
        empty: pick.want === "address" && !pick.many ? "Your contacts have no addresses on this phone yet" : "No contacts to choose from"
        onOpened: r => pick.tap(r)
    }
    ObButton { visible: pick.many; semanticId: "people-ok"; x: Theme.space4; anchors.bottom: parent.bottom; anchors.bottomMargin: 14; width: parent.width - 2 * x; height: 52; kind: "primary"; text: pick.count === 0 ? "Nobody" : pick.count === 1 ? "Choose 1 person" : "Choose " + pick.count + " people"; onClicked: pick.picked(Object.keys(pick.ids)) }
}
