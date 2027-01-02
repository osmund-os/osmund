import QtQuick
import qs.controls
import qs.theme

// Files and folders as a list or a grid. A few slots are all there is, and they go round: scrolling five
// thousand files moves what fifty would.
Item {
    id: list
    property int count: 0
    property var rows: ({})            // the ones we have, by their number: { n, p, d, k, s, t, w }
    property bool grid: false
    property bool selecting: false
    property var picked: ({})          // by path
    property bool everything: false    // all but those
    property var kinds: null           // a chooser: files of other kinds are greyed
    property bool foldersOnly: false   // looking for a folder: every file is
    property var small: ({})           // small pictures, by path
    property int foot: 0               // room at the end, for a bar that lies over it
    property alias at: glide.at
    readonly property bool still: glide.still
    signal opened(int i)
    signal held(int i)
    signal reached(int i)              // the finger went on from a hold
    signal dropped()
    signal refreshed()

    readonly property int columns: list.grid ? 3 : 1
    readonly property int side: list.grid ? 8 : 0
    readonly property int cellW: Math.floor((list.width - 2 * list.side) / list.columns)
    readonly property int cellH: list.grid ? list.cellW + 42 : 72
    readonly property int pictureW: list.grid ? list.cellW - 16 : 48
    readonly property int lines: Math.ceil(list.count / list.columns)
    readonly property int total: list.lines * list.cellH + list.foot
    readonly property int slots: list.height > 0 ? (Math.ceil(list.height / list.cellH) + 1) * list.columns : 0
    readonly property int first: Math.max(0, Math.floor(list.at / list.cellH)) * list.columns
    readonly property int last: Math.min(list.count, list.first + list.slots)
    clip: true

    function toTop() { glide.go(0); }
    function put(y) { glide.go(y); }
    function indexAt(x, y) {
        const c = Math.max(0, Math.min(list.columns - 1, Math.floor((x - list.side) / list.cellW)));
        return Math.floor((y + list.at) / list.cellH) * list.columns + c;
    }
    function glyphOf(row) {
        return row.d ? "folder" : ({ picture: "image", photo: "image", sound: "sound", video: "film", film: "film", text: "words", pdf: "words", dates: "calendar", web: "globe", archive: "box" })[row.k] || "file";
    }

    Item {
        id: sheet
        y: -list.at
        width: list.width
        height: 1
        Repeater {
            model: list.slots
            delegate: Item {
                id: slot
                required property int index
                readonly property int i: list.first + (((index - list.first) % list.slots) + list.slots) % list.slots
                readonly property bool there: slot.i < list.count
                readonly property var row: slot.there ? list.rows[slot.i] || null : null
                readonly property bool has: slot.row !== null
                readonly property bool on: slot.has && list.selecting && (list.picked[slot.row.p] !== undefined) !== list.everything
                readonly property bool dim: slot.has && !slot.row.d && (list.foldersOnly || (list.kinds !== null && list.kinds.indexOf(slot.row.k) < 0))
                readonly property string picture: slot.has && slot.row.t ? list.small[slot.row.p] || "" : ""
                visible: slot.there
                x: list.side + (slot.i % list.columns) * list.cellW
                y: Math.floor(slot.i / list.columns) * list.cellH
                width: list.cellW
                height: list.cellH
                opacity: slot.dim ? Theme.disabledOpacity : 1
                objectName: "file-" + slot.i
                Accessible.role: list.selecting ? Accessible.CheckBox : Accessible.Button
                Accessible.name: slot.has ? slot.row.n + ", " + (slot.row.d ? "folder, " : "") + slot.row.s : "Loading"
                Accessible.checked: slot.on
                Accessible.onPressAction: list.opened(slot.i)

                Rectangle {
                    visible: slot.on || slot.i === list.lit
                    anchors.fill: parent
                    anchors.margins: list.grid ? 2 : 0
                    radius: list.grid ? Theme.radius : 0
                    color: Theme.alpha(Theme.c.accent, slot.on ? Theme.activeAlpha : Theme.pressAlpha)
                }
                Rectangle { visible: Theme.phoneIos && !list.grid && slot.i > 0; x: 80; width: parent.width - 80; height: 1; color: Theme.c.border }
                // What it is, or what it shows
                Rectangle {
                    id: plate
                    x: list.grid ? 8 : Theme.space4
                    y: list.grid ? 8 : 12
                    width: list.pictureW
                    height: list.pictureW
                    radius: list.grid ? Theme.radius : Theme.phoneAndroid && slot.picture === "" ? width / 2 : Theme.radiusMd
                    clip: true
                    color: !slot.has ? Theme.c.surface : Theme.phoneIos && !list.grid && slot.picture === "" ? "transparent" : Theme.phoneAndroid && slot.row.d ? Theme.c.accent2 : Theme.c.surface
                    border.width: Theme.phoneOsmund && slot.has ? 1 : 0
                    border.color: Theme.c.border
                    Glyph {
                        visible: slot.has && slot.picture === ""
                        anchors.centerIn: parent
                        name: slot.has ? list.glyphOf(slot.row) : ""
                        size: list.grid ? 44 : Theme.phoneIos ? 32 : Theme.iconLg
                        stroke: list.grid ? 1.25 : 1.75
                        ink: !slot.has ? Theme.c.muted : slot.row.d ? (Theme.phoneIos ? Theme.c.cyan : Theme.phoneAndroid ? Theme.onColor(Theme.c.accent2) : Theme.c.fg) : Theme.c.muted
                    }
                    Image { visible: slot.picture !== ""; anchors.fill: parent; source: slot.picture === "" ? "" : "file://" + slot.picture; fillMode: Image.PreserveAspectCrop }
                }
                Text {
                    x: list.grid ? 4 : 80
                    y: list.grid ? list.pictureW + 13 : 14
                    width: parent.width - x - (list.grid ? 4 : list.selecting ? 60 : Theme.space4)
                    horizontalAlignment: list.grid ? Text.AlignHCenter : Text.AlignLeft
                    text: slot.has ? slot.row.n : ""
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                    color: Theme.c.fg
                    font.family: Theme.font
                    font.pixelSize: list.grid ? Theme.textSm : Theme.text
                    font.weight: Font.Medium
                }
                Text {
                    x: list.grid ? 4 : 80
                    y: list.grid ? list.pictureW + 31 : 39
                    width: parent.width - x - (list.grid ? 4 : list.selecting ? 60 : Theme.space4)
                    horizontalAlignment: list.grid ? Text.AlignHCenter : Text.AlignLeft
                    text: !slot.has ? "" : list.grid ? (slot.row.w || slot.row.s.split(",")[0]) : (slot.row.w ? slot.row.w + " · " : "") + slot.row.s
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                    color: Theme.c.muted
                    font.family: Theme.font
                    font.pixelSize: list.grid ? Theme.textXs : Theme.textSm
                }
                Rectangle {
                    visible: list.selecting && slot.has
                    x: list.grid ? parent.width - width - 14 : parent.width - width - 18
                    y: list.grid ? 14 : Math.round((parent.height - height) / 2)
                    width: 26
                    height: 26
                    radius: 13
                    color: slot.on ? Theme.c.accent : Theme.alpha(Theme.c.bg, 0.6)
                    border.width: slot.on ? 0 : 2
                    border.color: Theme.c.muted
                    Glyph { visible: slot.on; anchors.centerIn: parent; name: "check"; size: 18; stroke: 2.5; ink: Theme.onAccent }
                }
            }
        }
    }

    property int lit: -1               // under the finger
    PhoneGlide {
        id: glide
        objectName: "files-glide"
        anchors.fill: parent
        most: Math.max(0, list.total - list.height)
        pulls: true
        onModeChanged: list.lit = glide.mode === "wait" ? list.indexAt(glide.fromX, glide.fromY) : -1
        onTapped: (x, y) => { const i = list.indexAt(x, y); if (i >= 0 && i < list.count) list.opened(i); }
        onStillChanged: if (glide.still) linger.restart()
        onHeld: (x, y) => { list.roams = false; const i = list.indexAt(x, y); if (i >= 0 && i < list.count) list.held(i); }
        onDragged: (x, y) => { if (!list.roams && Math.abs(x - glide.fromX) + Math.abs(y - glide.fromY) < 12) return; list.roams = true; list.fingerX = x; list.fingerY = y; list.reach(); }
        onDropped: list.dropped()
        onPulled: list.refreshed()
    }
    // Near an edge the list comes along, once the finger has moved from where it held
    property bool roams: false
    property real fingerX: 0
    property real fingerY: 0
    readonly property int push: glide.mode !== "held" || !list.roams ? 0 : list.fingerY < 60 ? -1 : list.fingerY > list.height - 60 - list.foot ? 1 : 0
    function reach() { list.reached(Math.max(0, Math.min(list.count - 1, list.indexAt(list.fingerX, list.fingerY)))); }
    Timer { interval: 30; repeat: true; running: list.push !== 0; onTriggered: { glide.at = glide.clamp(glide.at + list.push * 14); list.reach(); } }

    // Pulling down
    Rectangle {
        visible: glide.pull > 8
        anchors.horizontalCenter: parent.horizontalCenter
        y: Math.min(20, glide.pull - 40)
        width: 40
        height: 40
        radius: 20
        color: glide.pull >= glide.pullEnough ? Theme.c.accent : Theme.c.surface
        border.width: 1
        border.color: Theme.c.border
        Glyph { anchors.centerIn: parent; name: "restart"; size: Theme.icon; ink: glide.pull >= glide.pullEnough ? Theme.onAccent : Theme.c.fg }
    }

    // A handle for a long way
    readonly property bool isLong: list.total > list.height * 6
    readonly property real run: list.height - 56 - list.foot
    Rectangle {
        visible: list.isLong && (!glide.still || grip.pressed || linger.running)
        x: parent.width - (grip.pressed ? 12 : 8)
        y: Math.round(4 + list.run * Math.min(1, list.at / Math.max(1, glide.most)))
        width: grip.pressed ? 8 : 5
        height: 48
        radius: width / 2
        color: grip.pressed ? Theme.c.accent : Theme.c.muted
    }
    Timer { id: linger; interval: 1200 }
    MouseArea {
        id: grip
        objectName: "files-grip"
        visible: list.isLong && !list.selecting && (!glide.still || pressed || linger.running)
        anchors.right: parent.right
        width: 32
        height: parent.height - list.foot
        function to(y) { glide.go(Math.round((y - 28) / list.run * glide.most)); }
        onPressed: m => grip.to(m.y)
        onPositionChanged: m => { if (grip.pressed) grip.to(m.y); }
        onReleased: linger.restart()
    }
}
