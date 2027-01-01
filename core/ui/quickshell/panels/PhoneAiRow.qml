import QtQuick
import qs.controls
import qs.theme

// One row of a conversation: part of a message of yours or of an answer, something done on the phone, a report of a
// sub-thread, or what went wrong. The rows come from `osmund-assistant` (page.rs), a screen's worth at most in each.
Item {
    id: line
    property var row: null
    property var runs: []              // its words, given apart: while an answer comes in only they change
    property var marks: null
    property var page: null
    property real pageTall: 0
    property bool newest: false
    property bool canRetry: true
    signal pressed(string what, var row)

    readonly property string kind: line.row ? line.row.k : ""
    readonly property bool mine: line.kind === "you"
    readonly property bool code: line.kind === "code"
    readonly property bool card: line.kind === "child" || line.kind === "did" || line.kind === "wrong" || line.kind === "needs"
    readonly property bool opens: line.row !== null && line.row.first !== false
    readonly property bool ends: line.row !== null && line.row.last !== false
    readonly property int side: Theme.space4
    readonly property var files: line.mine && line.row.files ? line.row.files : []
    readonly property bool waits: line.mine && line.ends && line.row.pending === true

    readonly property real padTop: line.kind === "h" ? 16 : line.mine ? (line.opens ? 14 : 0) : line.code ? (line.opens ? 8 : 0) : line.card ? 8 : line.kind === "li" ? 3 : line.kind === "table" ? 0 : 6
    readonly property real high: line.row === null ? 0
        : line.kind === "foot" ? 52
        : line.kind === "rule" ? 25
        : line.kind === "table" ? table.height
        : line.mine ? bubble.y + bubble.height + (line.ends ? 6 : 0) + (line.waits ? 44 : 0)
        : line.code ? plate.y + plate.height + (line.ends ? 8 : 0)
        : line.card ? plate.y + plate.height + 8
        : say.y + say.height + 6

    // ---- Your words, on the right
    Flow {
        id: pictures
        visible: line.files.length > 0
        y: line.padTop
        anchors.right: parent.right
        anchors.rightMargin: line.side
        width: Math.min(352, line.files.length * 92)
        spacing: 8
        layoutDirection: Qt.RightToLeft
        Repeater {
            model: line.files
            delegate: PhoneAiFile { required property var modelData; file: modelData }
        }
    }
    Rectangle {
        id: bubble
        visible: line.mine
        x: parent.width - width - line.side
        y: line.padTop + (pictures.visible ? pictures.height + 8 : 0)
        width: line.opens && line.ends ? Math.max(56, Math.min(324, mineText.naturalWidth + 2) + 28) : 352
        height: mineText.height + (line.opens ? 11 : 0) + (line.ends ? 11 : 0)
        radius: 18
        color: line.waits ? Theme.c.surface : Theme.c.accent2
        border.width: line.waits ? 1 : 0
        border.color: Theme.c.border
        PhoneText {
            id: mineText
            x: 14
            y: line.opens ? 11 : 0
            width: parent.width - 28
            text: line.mine ? line.row.text : ""
            color: line.waits ? Theme.c.fg : Theme.onColor(Theme.c.accent2)
            tint: Theme.alpha(mineText.color, 0.32)
            marks: line.marks
            page: line.page
            pageTall: line.pageTall
            extras: [{ id: "edit", name: "Change and ask again", icon: "edit" }]
            onExtra: id => line.pressed("edit", line.row)
        }
    }
    Row {
        visible: line.waits
        anchors.right: parent.right
        anchors.rightMargin: line.side
        y: bubble.y + bubble.height
        Text { anchors.verticalCenter: parent.verticalCenter; text: "Waiting"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
        ObButton { visible: line.waits && line.row.wait !== ""; semanticId: "ai-unsend"; height: 44; kind: "ghost"; text: "Take it back"; onClicked: line.pressed("unqueue", line.row) }
    }

    // ---- Code, and cards
    Rectangle {
        id: plate
        visible: line.code || line.card
        x: line.side
        y: line.padTop
        width: parent.width - 2 * line.side
        height: say.height + (line.code ? (line.opens ? 46 : 0) + (line.ends ? 12 : 0) : 24 + (body.visible ? body.height + 6 : 0) + (acts.visible ? 56 : 0))
        radius: line.code && !(line.opens && line.ends) ? 0 : Theme.radiusLg
        color: Theme.c.surface
        border.width: line.code ? 0 : 1
        border.color: line.kind === "wrong" ? Theme.redText : Theme.c.border
        Rectangle { visible: line.code && line.opens; x: 14; y: 40; width: parent.width - 28; height: 1; color: Theme.c.border }
        Text { visible: line.code && line.opens; x: 14; y: 12; text: line.code ? line.row.lang || "text" : ""; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
        Item {
            visible: line.code && line.opens
            objectName: "ai-copy-code"
            Accessible.role: Accessible.Button
            Accessible.name: "Copy this code"
            Accessible.onPressAction: line.pressed("copy-code", line.row)
            anchors.right: parent.right
            width: 92
            height: 48
            y: -4
            Glyph { x: 14; anchors.verticalCenter: parent.verticalCenter; name: "copy"; size: 18; ink: copyMa.pressed ? Theme.c.accent : Theme.c.fg }
            Text { x: 38; anchors.verticalCenter: parent.verticalCenter; text: "Copy"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
            MouseArea { id: copyMa; anchors.fill: parent; onClicked: line.pressed("copy-code", line.row) }
        }
        Glyph {
            visible: line.card
            x: 14
            y: 12
            name: line.kind === "child" ? "branch" : line.kind === "did" ? (line.row.ok ? "check" : "info") : "info"
            size: Theme.icon
            ink: line.kind === "wrong" ? Theme.redText : line.kind === "did" && line.row.ok ? Theme.c.fg : Theme.c.muted
        }
        Text {
            id: body
            visible: line.kind === "child" && line.row.body !== ""
            x: 44
            y: 12 + say.height + 6
            width: parent.width - 58
            wrapMode: Text.Wrap
            maximumLineCount: 4
            elide: Text.ElideRight
            text: line.kind === "child" ? line.row.body : ""
            textFormat: Text.PlainText
            color: Theme.c.muted
            font.family: Theme.font
            font.pixelSize: Theme.textMd
        }
        Row {
            id: acts
            visible: line.kind === "child" || (line.kind === "wrong" && ((line.newest && line.row.fix !== "none" && line.row.fix !== "") || !!line.row.wait))
            x: 44
            anchors.bottom: parent.bottom
            anchors.bottomMargin: 8
            spacing: Theme.space2
            ObButton { visible: line.kind === "child"; semanticId: "ai-open-child"; height: 48; text: "Open"; onClicked: line.pressed("open-child", line.row) }
            ObButton {
                readonly property string fix: line.kind === "wrong" ? line.row.fix : ""
                visible: fix === "key" || fix === "login" || fix === "setup" || fix === "computer"
                semanticId: "ai-fix"
                height: 48
                kind: "primary"
                text: fix === "key" ? "Change the key" : fix === "login" ? "Sign in" : fix === "computer" ? "Look again" : "Set up"
                onClicked: line.pressed("fix", line.row)
            }
            ObButton { visible: line.kind === "wrong" && !line.row.wait && line.canRetry; semanticId: "ai-again"; height: 48; text: "Try again"; onClicked: line.pressed("retry", line.row) }
            ObButton { visible: line.kind === "wrong" && !!line.row.wait; semanticId: "ai-unsend"; height: 48; text: "Take it back"; onClicked: line.pressed("unqueue", line.row) }
        }
    }

    // ---- The words of everything but yours
    readonly property bool quote: line.kind === "quote"
    readonly property int inset: line.code ? 14 : line.card ? 44 : line.kind === "li" ? 24 + 18 * line.row.n : line.quote ? 16 : 0
    Rectangle { visible: line.quote; x: line.side; y: say.y; width: 3; height: say.height; color: Theme.c.border }
    Text {
        visible: line.kind === "li"
        x: line.side + line.inset - 20 - (line.kind === "li" && line.row.mark.length > 2 ? 8 : 0)
        y: say.y
        text: line.kind === "li" ? line.row.mark : ""
        color: Theme.c.muted
        font.family: Theme.font
        font.pixelSize: Theme.text
    }
    PhoneRich {
        id: say
        visible: line.row !== null && !line.mine && line.kind !== "foot" && line.kind !== "rule" && line.kind !== "table"
        x: line.side + line.inset
        y: line.padTop + (line.code ? (line.opens ? 46 : 0) : line.card ? 12 : line.kind === "note" ? 6 : 0)
        width: parent.width - 2 * line.side - line.inset - (line.code || line.card ? 14 : 0)
        runs: !say.visible ? [] : line.row.runs ? (line.kind === "h" && line.runs.length === 1 ? [{ t: line.runs[0].t, f: "b" }] : line.runs) : [{ t: line.row.text || "", f: line.card ? "s" : "r" }]
        size: line.kind === "h" ? (line.row.n === 1 ? 22 : line.row.n === 2 ? Theme.textLg : 17) : line.code || line.kind === "note" ? Theme.textMd : Theme.text
        color: line.kind === "wrong" ? Theme.redText : line.kind === "note" || line.quote ? Theme.c.muted : Theme.c.fg
        marks: line.marks
        page: line.page
        pageTall: line.pageTall
    }
    Rectangle { visible: line.kind === "rule"; x: line.side; y: 12; width: parent.width - 2 * line.side; height: 1; color: Theme.c.border }

    // ---- A line of a table
    Item {
        id: table
        visible: line.kind === "table"
        readonly property var cells: line.kind === "table" ? line.row.cells : []
        readonly property bool head: line.kind === "table" && line.row.head
        x: line.side
        width: parent.width - 2 * line.side
        // As high as its tallest cell
        property var tallest: [0, 0, 0]
        function told(i, h) { const t = table.tallest.slice(); t[i] = h; table.tallest = t; }
        height: Math.max(20, ...table.tallest.slice(0, table.cells.length)) + 18
        Rectangle { visible: table.head; anchors.fill: parent; color: Theme.c.surface }
        Rectangle { anchors.bottom: parent.bottom; width: parent.width; height: 1; color: Theme.c.border }
        Repeater {
            model: table.cells
            delegate: PhoneRich {
                id: cell
                required property int index
                required property var modelData
                x: 8 + index * Math.floor(table.width / table.cells.length)
                y: 9
                width: Math.floor(table.width / table.cells.length) - 12
                size: Theme.textMd
                runs: table.head && modelData.length === 1 ? [{ t: modelData[0].t, f: "b" }] : modelData
                marks: line.marks
                page: line.page
                pageTall: line.pageTall
                onHeightChanged: table.told(cell.index, cell.height)
                Component.onCompleted: table.told(cell.index, cell.height)
            }
        }
    }

    // ---- Under an answer
    Row {
        visible: line.kind === "foot"
        x: line.side - 12
        Repeater {
            model: line.kind !== "foot" ? [] : [{ id: "copy", name: "Copy", icon: "copy" }, { id: "share", name: "Share", icon: "share" }].concat(line.newest && line.canRetry ? [{ id: "retry", name: "Ask again", icon: "restart" }] : [])
            delegate: Item {
                id: tool
                required property var modelData
                objectName: "ai-" + modelData.id
                Accessible.role: Accessible.Button
                Accessible.name: modelData.name
                Accessible.onPressAction: line.pressed(tool.modelData.id, line.row)
                width: 48
                height: 48
                Glyph { anchors.centerIn: parent; name: tool.modelData.icon; size: 19; ink: toolMa.pressed ? Theme.c.accent : Theme.c.muted }
                MouseArea { id: toolMa; anchors.fill: parent; onClicked: line.pressed(tool.modelData.id, line.row) }
            }
        }
        Text {
            height: 48
            leftPadding: 6
            verticalAlignment: Text.AlignVCenter
            readonly property var used: line.kind === "foot" ? line.row.tokens : null
            text: (line.kind === "foot" ? line.row.model || "" : "") + (used ? " · " + line.count(used.in) + " in, " + line.count(used.out) + " out" : "")
            color: Theme.c.muted
            font.family: Theme.font
            font.pixelSize: Theme.textXs
        }
    }
    function count(n) { return n >= 10000 ? Math.round(n / 1000) + "k" : n >= 1000 ? (n / 1000).toFixed(1) + "k" : String(n); }
}
