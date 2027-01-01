import QtQuick
import qs.theme

// Asks before something is gone for good, where the thumb already is.
Rectangle {
    id: sheet
    property string question: ""
    property string yes: "Delete"
    property string no: "Keep"
    signal confirmed()
    signal cancelled()
    objectName: "confirm"
    Accessible.role: Accessible.Dialog
    Accessible.name: sheet.question
    anchors.left: parent.left
    anchors.right: parent.right
    anchors.bottom: parent.bottom
    height: words.height + 48 + 3 * Theme.space4
    color: Theme.c.surface
    MouseArea { anchors.fill: parent }
    Rectangle { width: parent.width; height: 1; color: Theme.c.border }
    Text {
        id: words
        x: Theme.space4
        y: Theme.space4
        width: parent.width - 2 * Theme.space4
        wrapMode: Text.WordWrap
        text: sheet.question
        textFormat: Text.PlainText
        color: Theme.c.fg
        font.family: Theme.font
        font.pixelSize: Theme.text
    }
    Row {
        x: Theme.space4
        anchors.bottom: parent.bottom
        anchors.bottomMargin: Theme.space4
        spacing: Theme.space2
        ObButton { semanticId: "confirm-no"; width: Math.floor((sheet.width - 2 * Theme.space4 - Theme.space2) / 2); text: sheet.no; onClicked: sheet.cancelled() }
        ObButton { semanticId: "confirm-yes"; height: Theme.controlH; width: Math.floor((sheet.width - 2 * Theme.space4 - Theme.space2) / 2); kind: "danger"; text: sheet.yes; onClicked: sheet.confirmed() }
    }
}
