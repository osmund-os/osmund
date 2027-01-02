import QtQuick
import qs.controls
import qs.theme

// The assistant: hold to talk or type, what was heard, the answer, and the card that asks before anything
// is sent, called or tapped. Its own window holds it, over everything.
Rectangle {
    id: sheet
    objectName: "assistant-sheet"
    Accessible.role: Accessible.Pane
    Accessible.name: "Assistant"
    property var assist: null          // PhoneAssist
    property bool locked: false        // on the lock screen: talk and stop, nothing else
    property bool typing: false
    signal closeRequested()
    signal settingsRequested()

    readonly property string phase: sheet.assist ? sheet.assist.phase : "idle"
    readonly property bool busy: sheet.assist ? sheet.assist.busy : false
    readonly property bool listening: sheet.phase === "listening"
    readonly property var card: sheet.assist ? sheet.assist.card : null
    readonly property string words: sheet.assist ? sheet.assist.words : ""
    readonly property string answer: sheet.assist ? sheet.assist.answer : ""
    readonly property bool noSpeech: sheet.assist ? sheet.assist.settings.speech === "off" : true

    property var marks: null           // PhoneSelect, over the whole screen
    readonly property int keysH: keys.visible ? keys.height : 0
    property string about: ""          // words picked somewhere, to ask about. They are shown, and are only information
    onAboutChanged: if (sheet.about !== "") sheet.typing = true
    function goBack() {
        if (sheet.marks && sheet.marks.box) { sheet.marks.end(); return true; }
        if (sheet.typing) { sheet.typing = false; return true; }
        return false;
    }
    function send() {
        const t = box.text.trim();
        if (t === "") return;
        sheet.typing = false;
        box.text = "";
        sheet.assist.say(t, sheet.about);
        sheet.about = "";
    }

    height: body.height + 2 * Theme.space4 + (keys.visible ? keys.height : 0)
    radius: Theme.panelRadius(Theme.radiusLg)
    color: Theme.c.bg
    border.width: 1
    border.color: Theme.panelBorder
    MouseArea { anchors.fill: parent }

    Column {
        id: body
        x: Theme.space4
        y: Theme.space4
        width: parent.width - 2 * Theme.space4
        spacing: Theme.space3

        // What it is doing, always the first thing
        Item {
            width: parent.width
            height: Theme.controlH
            Rectangle {
                visible: sheet.busy
                anchors.verticalCenter: parent.verticalCenter
                width: 12; height: 12; radius: Theme.radiusSm
                color: sheet.listening ? Theme.c.red : Theme.c.accent
            }
            Text {
                x: sheet.busy ? 22 : 0
                anchors.verticalCenter: parent.verticalCenter
                width: parent.width - x - buttons.width - Theme.space2
                text: sheet.listening ? "Listening" : sheet.phase === "asking" ? "Waiting for you" : sheet.busy ? (sheet.assist.sign || "One moment") : "Assistant"
                textFormat: Text.PlainText
                elide: Text.ElideRight
                color: Theme.c.fg
                font.family: Theme.font
                font.pixelSize: Theme.textLg
                font.weight: Font.Bold
            }
            Row {
                id: buttons
                anchors.right: parent.right
                spacing: Theme.space2
                ObButton { semanticId: "assistant-settings"; visible: !sheet.busy && !sheet.locked; height: Theme.controlH; kind: "ghost"; text: "Settings"; onClicked: sheet.settingsRequested() }
                ObButton { semanticId: "assistant-stop"; visible: sheet.busy; height: Theme.controlH; kind: "danger"; text: "Stop"; onClicked: sheet.assist.stop() }
                ObButton { semanticId: "assistant-close"; visible: !sheet.busy; height: Theme.controlH; text: "Done"; onClicked: sheet.closeRequested() }
            }
        }

        PhoneText {
            visible: sheet.words !== ""
            width: parent.width
            text: "\u201c" + sheet.words + "\u201d"
            most: 4
            color: Theme.c.muted
            marks: sheet.locked ? null : sheet.marks
        }
        PhoneText {
            visible: sheet.answer !== "" && !sheet.card
            width: parent.width
            text: sheet.answer
            most: 12
            size: Theme.textLg
            linked: !sheet.locked
            marks: sheet.locked ? null : sheet.marks
        }
        // What was picked elsewhere, until it is asked about or put away
        Rectangle {
            visible: sheet.about !== "" && !sheet.locked && !sheet.card
            objectName: "assistant-about"
            width: parent.width
            height: visible ? aboutText.height + 24 : 0
            radius: Theme.radiusLg
            color: Theme.c.surface
            border.width: 1
            border.color: Theme.c.border
            Text { id: aboutText; x: 14; y: 12; width: parent.width - 28 - 40; text: "About: " + sheet.about; textFormat: Text.PlainText; wrapMode: Text.Wrap; maximumLineCount: 3; elide: Text.ElideRight; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.text }
            Item {
                objectName: "assistant-about-close"
                Accessible.role: Accessible.Button
                Accessible.name: "Don't ask about this"
                Accessible.onPressAction: sheet.about = ""
                anchors.right: parent.right
                width: 48
                height: 48
                Glyph { anchors.centerIn: parent; name: "close"; size: Theme.icon; ink: Theme.c.muted }
                MouseArea { anchors.fill: parent; onClicked: sheet.about = "" }
            }
        }
        Text {
            visible: sheet.phase === "idle" && sheet.answer === "" && sheet.about === ""
            width: parent.width
            text: sheet.locked ? "While the phone is locked: silence it, or set an alarm or a timer."
                : "Try: \u201cset a timer for ten minutes\u201d, \u201ccall Mum\u201d, \u201copen the camera\u201d or \u201cturn the volume down\u201d."
            wrapMode: Text.WordWrap
            color: Theme.c.muted
            font.family: Theme.font
            font.pixelSize: Theme.text
        }

        // The question. Everything in it is what will really be done.
        Rectangle {
            id: ask
            visible: !!sheet.card && !sheet.locked
            objectName: "assistant-card"
            Accessible.role: Accessible.Dialog
            Accessible.name: sheet.card ? sheet.card.title : ""
            width: parent.width
            height: visible ? words.height + 2 * Theme.space4 : 0
            radius: Theme.radiusLg
            color: Theme.c.surface
            border.width: 2
            border.color: sheet.card && sheet.card.grave ? Theme.c.red : Theme.focusRing
            Column {
                id: words
                x: Theme.space4
                y: Theme.space4
                width: parent.width - 2 * Theme.space4
                spacing: Theme.space3
                Text {
                    width: parent.width
                    text: sheet.card ? sheet.card.title : ""
                    textFormat: Text.PlainText
                    wrapMode: Text.WordWrap
                    color: Theme.c.fg
                    font.family: Theme.font
                    font.pixelSize: Theme.textLg
                    font.weight: Font.Bold
                }
                Flickable {
                    width: parent.width
                    height: Math.min(DisplaySafeArea.low ? 150 : 260, details.height)
                    contentHeight: details.height
                    clip: true
                    Column {
                        id: details
                        width: parent.width
                        spacing: Theme.space2
                        // What the page would send along, first: on a low screen the rest scrolls, and this must be seen
                        Text {
                            objectName: "assistant-card-there"
                            readonly property string said: !sheet.card || !sheet.card.there || sheet.card.there.length === 0 ? "" : DisplaySafeArea.low ? sheet.card.there_short : sheet.card.there.join("\n")
                            visible: said !== ""
                            width: details.width
                            text: said
                            textFormat: Text.PlainText
                            wrapMode: Text.Wrap
                            color: Theme.c.fg
                            font.family: Theme.font
                            font.pixelSize: Theme.text
                            font.weight: Font.DemiBold
                        }
                        // What is meant, with a ring around it
                        Image { visible: !!sheet.card && !!sheet.card.picture; width: parent.width; height: !visible ? 0 : DisplaySafeArea.low ? 64 : 100; fillMode: Image.PreserveAspectFit; source: visible ? "file://" + sheet.card.picture : "" }
                        Repeater {
                            model: sheet.card ? sheet.card.lines : []
                            delegate: Text {
                                required property string modelData
                                width: details.width
                                text: modelData
                                textFormat: Text.PlainText
                                wrapMode: Text.Wrap
                                color: Theme.c.fg
                                font.family: Theme.font
                                font.pixelSize: Theme.text
                            }
                        }
                    }
                }
                Row {
                    width: parent.width
                    spacing: Theme.space2
                    ObButton { semanticId: "assistant-no"; height: Theme.controlH + 6; width: Math.floor((words.width - Theme.space2) / 2); text: "No"; onClicked: sheet.assist.answerCard(false) }
                    ObButton { semanticId: "assistant-yes"; height: Theme.controlH + 6; width: Math.floor((words.width - Theme.space2) / 2); kind: sheet.card && sheet.card.grave ? "danger" : "primary"; text: sheet.card ? sheet.card.yes : ""; onClicked: sheet.assist.answerCard(true) }
                }
            }
        }

        // Talk: hold it, or tap to start and tap to end
        Item {
            visible: !sheet.card && !sheet.typing
            width: parent.width
            height: 112
            Rectangle {
                x: talk.x + 40 - width / 2
                y: talk.y + 40 - height / 2
                readonly property real grow: sheet.listening && sheet.assist ? sheet.assist.level : 0
                width: 84 + 28 * grow
                height: width
                radius: width / 2
                visible: sheet.listening
                color: Theme.alpha(Theme.c.red, 0.25)
            }
            Rectangle {
                id: talk
                objectName: "assistant-talk"
                Accessible.role: Accessible.Button
                Accessible.name: sheet.listening ? "Finish" : "Hold to talk"
                Accessible.onPressAction: sheet.assist.listen()
                anchors.horizontalCenter: parent.horizontalCenter
                y: 2
                width: 80
                height: 80
                radius: 40
                color: sheet.listening ? Theme.c.red : Theme.c.accent
                Glyph { anchors.centerIn: parent; name: "mic"; size: 34; ink: Theme.onColor(talk.color) }
                MouseArea {
                    anchors.fill: parent
                    property real since: 0
                    // The second tap ends it. A finger that was held ends it by letting go.
                    onPressed: { since = Date.now(); sheet.assist.listen(); }
                    onReleased: if (Date.now() - since > 500) sheet.assist.listenEnd()
                }
            }
            Text {
                anchors.horizontalCenter: parent.horizontalCenter
                y: 90
                text: sheet.listening ? "Let go, or stop speaking" : sheet.noSpeech ? "Speech needs an engine: see Settings" : "Hold to talk"
                color: Theme.c.muted
                font.family: Theme.font
                font.pixelSize: Theme.textMd
            }
        }
        Row {
            visible: !sheet.card && !sheet.locked && !sheet.busy
            width: parent.width
            spacing: Theme.space2
            PhoneEntry {
                id: box
                width: parent.width - 56 - Theme.space2
                placeholder: "Or type here"
                most: 600
                lines: 3
                active: sheet.typing
                marks: sheet.marks
                onTapped: sheet.typing = true
            }
            Rectangle {
                objectName: "assistant-send"
                Accessible.role: Accessible.Button
                Accessible.name: "Ask"
                Accessible.onPressAction: sheet.send()
                width: 56
                height: Theme.controlH
                radius: height / 2
                color: box.text.trim() === "" ? Theme.c.surface : Theme.c.accent
                Glyph { anchors.centerIn: parent; name: "send"; size: Theme.iconLg; ink: box.text.trim() === "" ? Theme.c.muted : Theme.onAccent }
                MouseArea { anchors.fill: parent; onClicked: sheet.send() }
            }
        }
    }
    TouchKeyboard {
        id: keys
        visible: sheet.typing && !sheet.locked && !sheet.busy
        anchors.bottom: parent.bottom
        x: 1
        width: parent.width - 2
        height: implicitHeight
        into: box
        enter: "send"
        onKeyPressed: t => box.type(t)
        onBackspacePressed: box.erase()
        onEnterPressed: sheet.send()
    }
}
