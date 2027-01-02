import QtQuick
import qs.theme
import "../panels/Days.js" as Days

// A month to tap days in. `marks` has the days that have something on, as { day: how many }, and `free` the days that
// are holidays. A swipe to the side goes a month on.
Item {
    id: month
    property int m: 1
    property int today: 0
    property int picked: 0
    property var marks: ({})
    property var free: ({})
    property int cellH: 52
    signal chosen(int day)
    signal turned(int by)
    readonly property int first: Days.pageOf(month.year, month.m)
    property int year: 2027
    readonly property int weeks: Math.ceil((Days.dayOf(month.year, month.m, 1) - month.first + Days.longOf(month.year, month.m)) / 7)
    readonly property real cellW: month.width / 7
    height: 26 + month.weeks * month.cellH
    Repeater {
        model: 7
        delegate: Text { required property int index; x: index * month.cellW; width: month.cellW; height: 26; horizontalAlignment: Text.AlignHCenter; text: "MTWTFSS".charAt(index); color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
    }
    Repeater {
        model: month.weeks * 7
        delegate: Item {
            id: cell
            required property int index
            readonly property int day: month.first + cell.index
            readonly property var date: Days.date(cell.day)
            readonly property bool inside: cell.date.m === month.m
            readonly property bool now: cell.day === month.today
            readonly property bool on: cell.day === month.picked
            readonly property int many: month.marks[cell.day] || 0
            readonly property string off: month.free[cell.day] || ""
            x: (cell.index % 7) * month.cellW
            y: 26 + Math.floor(cell.index / 7) * month.cellH
            width: month.cellW
            height: month.cellH
            objectName: "day-" + cell.date.d + "-" + cell.date.m
            Accessible.role: Accessible.Button
            Accessible.name: Days.full(cell.day, month.today) + (cell.off !== "" ? ", " + cell.off : "") + (cell.many > 0 ? ", " + cell.many + (cell.many === 1 ? " event" : " events") : "")
            Accessible.onPressAction: month.chosen(cell.day)
            Rectangle { visible: cell.now || cell.on; anchors.horizontalCenter: parent.horizontalCenter; y: 3; width: 38; height: 38; radius: Theme.phoneOsmund ? Theme.radius : 19; color: cell.now ? Theme.c.accent : "transparent"; border.width: cell.on ? 2 : 0; border.color: cell.now ? Theme.c.fg : Theme.focusRing }
            Text { width: parent.width; y: 3; height: 38; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter; text: cell.date.d; color: cell.now ? Theme.onAccent : !cell.inside ? Theme.alpha(Theme.c.muted, 0.55) : cell.off !== "" || cell.index % 7 > 4 ? Theme.redText : Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: cell.now ? Font.Bold : Font.Medium }
            Row {
                anchors.horizontalCenter: parent.horizontalCenter
                y: 43
                spacing: 3
                Repeater { model: Math.min(3, cell.many); delegate: Rectangle { width: 5; height: 5; radius: 2.5; color: cell.inside ? Theme.phoneOsmund ? Theme.c.cyan : Theme.c.accent : Theme.c.muted } }
            }
        }
    }
    MouseArea {
        id: finger
        objectName: "month-finger"
        anchors.fill: parent
        property real fromX: 0
        property real fromY: 0
        onPressed: m => { finger.fromX = m.x; finger.fromY = m.y; }
        onReleased: m => {
            const across = m.x - finger.fromX, down = m.y - finger.fromY;
            if (Math.abs(across) > 50 && Math.abs(across) > Math.abs(down)) { month.turned(across < 0 ? 1 : -1); return; }
            if (Math.abs(across) > 16 || Math.abs(down) > 16 || finger.fromY < 26) return;
            const c = Math.min(6, Math.floor(finger.fromX / month.cellW)), r = Math.floor((finger.fromY - 26) / month.cellH);
            if (r < month.weeks) month.chosen(month.first + r * 7 + c);
        }
    }
}
