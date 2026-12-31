import QtQuick
import qs.theme

// The line at the bottom: a flick up is home, slowly or a long way up shows the open apps, sideways
// goes to the app before.
Item {
    id: bar
    objectName: "gesture-bar"
    Accessible.role: Accessible.Button
    Accessible.name: "Home"
    Accessible.onPressAction: bar.home()
    signal home()
    signal switcher()
    signal other(int step)
    Rectangle {
        anchors.horizontalCenter: parent.horizontalCenter
        y: parent.height - 14
        width: Theme.phoneAndroid ? 130 : 160
        height: 5
        radius: 2.5
        color: Theme.c.fg
        opacity: ma.pressed ? 0.5 : 1
    }
    MouseArea {
        id: ma
        anchors.fill: parent
        property real fromX: 0
        property real fromY: 0
        property real since: 0
        onPressed: m => { fromX = m.x; fromY = m.y; since = Date.now(); }
        // Decided when the finger lifts: the shell hears nothing while it is off the bar
        onReleased: m => {
            const up = fromY - m.y, across = m.x - fromX;
            if (Math.abs(across) > 70 && Math.abs(across) > up) bar.other(across > 0 ? 1 : -1);
            else if (up > 320 || (up > 90 && Date.now() - since > 350)) bar.switcher();
            else if (up > 20) bar.home();
        }
    }
}
