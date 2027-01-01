import Quickshell
import QtQuick
import QtQuick.Shapes
import qs.theme

// A clock with hands.
HomeWidget {
    id: cards
    border.width: 0
    SystemClock { id: tick; precision: SystemClock.Minutes }
    readonly property date now: tick.date
    readonly property int hour: parseInt(Qt.formatTime(cards.now, "HH"))
    readonly property int minute: parseInt(Qt.formatTime(cards.now, "mm"))
    readonly property var numbers: [{ n: "1", x: 88, y: 13 }, { n: "2", x: 109, y: 33 }, { n: "3", x: 117, y: 62 }, { n: "4", x: 109, y: 90 }, { n: "5", x: 88, y: 111 }, { n: "6", x: 60, y: 119 }, { n: "7", x: 32, y: 111 }, { n: "8", x: 11, y: 91 }, { n: "9", x: 3, y: 62 }, { n: "10", x: 11, y: 33 }, { n: "11", x: 31, y: 13 }, { n: "12", x: 60, y: 5 }]
    // Sine of every minute in a quarter turn, in thousandths: the shell has no Math.sin
    readonly property var sines: [0, 105, 208, 309, 407, 500, 588, 669, 743, 809, 866, 914, 951, 978, 995, 1000]
    function sine(m) { const a = ((m % 60) + 60) % 60; return (a <= 15 ? cards.sines[a] : a <= 30 ? cards.sines[30 - a] : a <= 45 ? -cards.sines[a - 30] : -cards.sines[60 - a]) / 1000; }
    // A line from the middle of the clock towards a minute
    function hand(m, reach) { return "M72 72 L" + (72 + cards.sine(m) * reach) + " " + (72 - cards.sine(m + 15) * reach); }
    color: Theme.c.accent2
    Accessible.role: Accessible.StaticText
    Accessible.name: "Clock, " + Qt.formatTime(cards.now, "HH:mm")
    Rectangle {
        id: face
        anchors.centerIn: parent
        width: 144
        height: 144
        radius: 72
        color: "white"
        Repeater {
            model: cards.numbers
            delegate: Text {
                required property var modelData
                x: modelData.x
                y: modelData.y
                width: 24
                height: 20
                horizontalAlignment: Text.AlignHCenter
                verticalAlignment: Text.AlignVCenter
                text: modelData.n
                color: "black"
                font.family: Theme.font
                font.pixelSize: Theme.textSm
                font.weight: Font.DemiBold
            }
        }
        Shape {
            anchors.fill: parent
            preferredRendererType: Shape.CurveRenderer
            ShapePath { strokeColor: "black"; strokeWidth: 5; fillColor: "transparent"; capStyle: ShapePath.RoundCap; PathSvg { path: cards.hand(cards.hour % 12 * 5 + Math.floor(cards.minute / 12), 34) } }
            ShapePath { strokeColor: "black"; strokeWidth: 3.5; fillColor: "transparent"; capStyle: ShapePath.RoundCap; PathSvg { path: cards.hand(cards.minute, 54) } }
        }
        Rectangle { anchors.centerIn: parent; width: 9; height: 9; radius: 4.5; color: "black" }
    }
}
