import QtQuick
import qs.controls
import qs.panels
import qs.theme

// Our Files page over the page that asked, to choose files, folders or a place to save. It exists only while
// it is open. `want` is what PhoneFiles takes as `choosing`; `note` says what the choice is for.
Rectangle {
    id: pick
    property var want: null
    property string note: ""
    signal chosen(var paths, var folders)   // `folders`: those of them that are known to be one
    signal closed()
    visible: pick.want !== null
    color: Theme.c.bg
    objectName: "pick-files"
    Accessible.role: Accessible.Pane
    Accessible.name: pick.note
    // Back: first inside Files, then away
    function goBack() {
        if (!pick.want) return false;
        if (!made.item || !made.item.goBack()) pick.closed();
        return true;
    }
    MouseArea { anchors.fill: parent }
    Loader {
        id: made
        active: pick.want !== null
        width: parent.width
        height: parent.height - foot.height
        sourceComponent: Component {
            PhoneFiles {
                service: "sharing"
                choosing: pick.want
                onChosen: paths => { const rows = chosenRows; pick.chosen(paths, paths.filter(p => rows[p] && rows[p].d)); }
                onCloseRequested: pick.closed()
            }
        }
    }
    Rectangle {
        id: foot
        anchors.bottom: parent.bottom
        width: parent.width
        height: words.height + 2 * Theme.space2
        color: Theme.c.surface
        Text { id: words; x: Theme.space4; y: Theme.space2; width: parent.width - 2 * x; text: pick.note; textFormat: Text.PlainText; wrapMode: Text.Wrap; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd }
    }
}
