import QtQuick
import qs.theme

// On-screen keyboard (UK English). Nothing typed is kept or predicted.
// Three layers: letters, ?123, and #+= for the rest of what passwords can contain.
Rectangle {
    id: kbd
    objectName: "virtual-keyboard"
    Accessible.role: Accessible.Pane
    Accessible.name: "Keyboard"

    property int page: 0              // 0 letters, 1 numbers and symbols, 2 more symbols
    property bool shifted: false
    property bool canHide: true
    property string enterGlyph: "enter"

    signal keyPressed(string text)
    signal backspacePressed()
    signal enterPressed()
    signal hideRequested()

    color: Theme.c.bg
    implicitHeight: 4 * keyH + 3 * gap + 20
    readonly property int keyH: 62
    readonly property int gap: 7
    readonly property real unit: (width - 12 - 9 * 5) / 10     // width of one letter key

    readonly property var rows: [
        [["q", "w", "e", "r", "t", "y", "u", "i", "o", "p"], ["a", "s", "d", "f", "g", "h", "j", "k", "l"], ["shift", "z", "x", "c", "v", "b", "n", "m", "erase"]],
        [["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"], ["@", "#", "£", "_", "&", "-", "+", "(", ")"], ["more", "*", "\"", "'", ":", ";", "!", "?", "erase"]],
        [["[", "]", "{", "}", "<", ">", "^", "~", "`", "|"], ["$", "%", "=", "/", "\\"], ["more", "*", "\"", "'", ":", ";", "!", "?", "erase"]]
    ][page].concat([["mode", ",", "space", ".", "enter"]])

    function say(k) {
        return { shift: "Shift", erase: "Delete", more: page === 1 ? "More symbols" : "Numbers", mode: page === 0 ? "Numbers and symbols" : "Letters", space: "Space", enter: "Enter" }[k] || k;
    }
    function press(k) {
        if (k === "shift") shifted = !shifted;
        else if (k === "erase") backspacePressed();
        else if (k === "more") page = page === 1 ? 2 : 1;
        else if (k === "mode") page = page === 0 ? 1 : 0;
        else if (k === "enter") enterPressed();
        else if (k === "space") keyPressed(" ");
        else { keyPressed(shifted && page === 0 ? k.toUpperCase() : k); shifted = false; }
    }

    Rectangle { width: parent.width; height: 1; color: Theme.c.border }

    Column {
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.top: parent.top
        anchors.topMargin: 10
        spacing: kbd.gap
        Repeater {
            model: kbd.rows
            delegate: Row {
                required property var modelData
                anchors.horizontalCenter: parent.horizontalCenter
                spacing: 5
                Repeater {
                    model: modelData
                    delegate: Rectangle {
                        id: key
                        required property string modelData
                        readonly property bool named: modelData.length > 1
                        readonly property bool lit: modelData === "enter" || (modelData === "shift" && kbd.shifted)
                        readonly property string glyph: modelData === "shift" ? "shift" : modelData === "erase" ? "erase" : modelData === "enter" ? kbd.enterGlyph : ""
                        objectName: "key-" + modelData
                        Accessible.role: Accessible.Button
                        Accessible.name: kbd.say(modelData)
                        Accessible.onPressAction: kbd.press(modelData)
                        width: modelData === "space" ? kbd.unit * 4 + 5 * 5
                            : modelData === "mode" || modelData === "enter" ? kbd.unit * 2 - 5
                            : named ? kbd.unit * 1.5 + 2.5 : kbd.unit
                        height: kbd.keyH
                        radius: Theme.radiusMd
                        color: lit ? (ma.pressed ? Qt.darker(Theme.c.accent, 1.18) : Theme.c.accent)
                            : ma.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : named && modelData !== "space" ? "transparent" : Theme.c.surface
                        border.width: lit ? 0 : 1
                        border.color: ma.pressed ? Theme.c.accent : Theme.c.border
                        Text {
                            anchors.centerIn: parent
                            visible: key.glyph === ""
                            text: key.modelData === "space" ? "OSmund" : key.modelData === "mode" ? (kbd.page === 0 ? "?123" : "ABC")
                                : key.modelData === "more" ? (kbd.page === 1 ? "#+=" : "?123")
                                : kbd.shifted && kbd.page === 0 ? key.modelData.toUpperCase() : key.modelData
                            color: key.modelData === "space" ? Theme.c.muted : Theme.c.fg
                            font.family: Theme.font
                            font.pixelSize: key.named ? Theme.textMd : 21
                        }
                        Glyph {
                            anchors.centerIn: parent
                            visible: key.glyph !== ""
                            name: key.glyph
                            size: Theme.iconLg
                            ink: key.lit ? Theme.onAccent : Theme.c.fg
                        }
                        MouseArea { id: ma; anchors.fill: parent; anchors.margins: -3; onPressed: kbd.press(key.modelData) }   // no dead gaps between keys; typed on the way down, so fast typing keeps up
                    }
                }
            }
        }
    }
}
