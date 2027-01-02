import QtQuick
import qs.theme

// A few lines that belong together, on a surface of their own. What is put inside goes one under the other.
Rectangle {
    id: card
    default property alias content: inside.children
    property bool strong: false        // it waits for an answer
    width: parent ? parent.width : 0
    height: inside.height + 2 * Theme.space4
    radius: Theme.radiusLg
    color: Theme.c.surface
    border.width: card.strong ? 2 : 1
    border.color: card.strong ? Theme.focusRing : Theme.c.border
    Column {
        id: inside
        x: Theme.space4
        y: Theme.space4
        width: parent.width - 2 * Theme.space4
        spacing: Theme.space2
    }
}
