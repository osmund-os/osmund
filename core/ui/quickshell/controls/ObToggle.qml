import QtQuick
import qs.theme

// On/off switch. Keyboard: Tab to it, Space or Enter flips it.
// Set `label` so screen readers can name it (e.g. the text of its row).
Item {
    id: t
    property bool checked: false
    property string label: ""
    property string description: ""
    property string semanticId: ""
    signal toggled()
    objectName: t.semanticId !== "" ? t.semanticId : t.label
    implicitWidth: Theme.phone ? Theme.phoneSwitchW : 36
    implicitHeight: Theme.phone ? Theme.phoneSwitchH : 20
    readonly property color lit: Theme.styled && Theme.phoneIos ? Theme.c.green : Theme.c.accent
    readonly property real radius: height / 2          // for the focus ring

    activeFocusOnTab: true
    Keys.onPressed: ev => { if (Theme.isActivate(ev)) { t.toggled(); ev.accepted = true; } }
    Accessible.role: Accessible.CheckBox
    Accessible.name: t.label
    Accessible.description: t.description
    Accessible.checkable: true
    Accessible.checked: t.checked
    Accessible.focusable: true
    Accessible.onPressAction: t.toggled()
    Accessible.onToggleAction: t.toggled()
    FocusRing {}

    Rectangle {
        anchors.fill: parent
        radius: height / 2
        color: t.checked ? t.lit : Theme.styled && Theme.phoneIos ? Theme.c.border : Theme.c.surface
        border.color: t.checked ? t.lit : Theme.styled && Theme.phoneIos ? Theme.c.border : Theme.c.muted     // off: a track outline that shows on light and dark
        Behavior on color { ColorAnimation { duration: Theme.fast } }
        Rectangle {
            width: t.height - 4; height: width; radius: width / 2
            y: 2
            x: t.checked ? parent.width - width - 2 : 2
            // on: reads against the accent; off: the muted tone, never white-on-white
            color: Theme.styled && Theme.phoneIos ? "white" : t.checked ? Theme.onAccent : Theme.c.muted
            Behavior on x { NumberAnimation { duration: Theme.normal; easing.type: Theme.easing } }
            Behavior on color { ColorAnimation { duration: Theme.fast } }
        }
    }
    MouseArea {
        id: hitArea
        anchors.fill: parent
        anchors.margins: Theme.phone ? -Math.max(0, Math.ceil((Theme.controlH - Math.min(parent.width, parent.height)) / 2)) : 0
        cursorShape: Qt.PointingHandCursor
        onClicked: t.toggled()
    }
}
