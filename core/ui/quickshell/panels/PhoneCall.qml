import QtQuick
import qs.controls
import qs.theme

// The call on screen: ringing, dialling, talking, and just ended. It fills whatever holds it, over the
// apps or over the lock screen, and has no way to unlock the phone.
Rectangle {
    id: screen
    objectName: "phone-call"
    Accessible.role: Accessible.Pane
    Accessible.name: screen.phase === "incoming" ? "Incoming call from " + screen.name : "Call with " + screen.name
    property var comms: null           // PhoneComms
    property bool pad: false
    property string sent: ""           // tones sent, to see what was pressed
    readonly property string phase: screen.comms ? screen.comms.phase : ""
    readonly property var front: screen.comms ? screen.comms.front : null
    readonly property string name: screen.front ? screen.front.name : ""
    readonly property bool ringing: screen.phase === "incoming"
    readonly property bool talking: screen.phase === "active"
    readonly property var audio: screen.comms ? screen.comms.audio : ({})
    onPhaseChanged: { if (!screen.talking) { screen.pad = false; screen.sent = ""; } screen.stir(); }

    // Held to the ear, a cheek must not press End. After a few seconds without a touch the screen goes
    // black and only two quick taps, or the power button, bring it back. Not with the loudspeaker on or
    // the keypad open, when people look at it. A distance sensor will do this better one day.
    readonly property bool atEar: (screen.talking || screen.phase === "dialling") && screen.audio.speaker !== true && !screen.pad
    property bool asleep: false
    property double tapped: 0
    onAtEarChanged: screen.stir()
    onVisibleChanged: screen.stir()
    function stir() { screen.asleep = false; screen.tapped = 0; if (screen.atEar && screen.visible) nap.restart(); else nap.stop(); }
    Timer { id: nap; interval: 6000; onTriggered: screen.asleep = screen.atEar && screen.visible }

    // In the good part of a broken screen it is all closer together, and a dead line never crosses a button. The part
    // counts from its own top, and this may start under the status bar
    readonly property bool low: DisplaySafeArea.low
    readonly property int roof: DisplaySafeArea.partH - screen.height
    function beside(y, tall) { return DisplaySafeArea.beside(y + screen.roof, tall, screen.roof, DisplaySafeArea.partH) - screen.roof; }

    color: Theme.c.bg
    MouseArea { anchors.fill: parent; onPressed: m => screen.stir() }     // nothing behind it can be pressed

    // Only what this modem can do
    readonly property var controls: {
        const out = [];
        if (screen.talking && screen.audio.can_mute) out.push({ id: "mute", name: "Mute", glyph: screen.audio.muted ? "mute" : "mic", on: screen.audio.muted });
        if (screen.talking) out.push({ id: "keypad", name: "Keypad", glyph: "keypad", on: screen.pad });
        // The speaker can be chosen while it still rings
        if ((screen.talking || screen.phase === "dialling") && screen.audio.can_speaker) out.push({ id: "speaker", name: "Speaker", glyph: "sound", on: screen.audio.speaker });
        if (screen.talking && screen.audio.can_record) out.push({ id: "record", name: screen.audio.recording ? "Recording" : "Record", glyph: "record", on: screen.audio.recording });
        return out;
    }
    function press(id) {
        screen.stir();
        if (id === "mute") screen.comms.mute(!screen.audio.muted);
        else if (id === "speaker") screen.comms.speaker(!screen.audio.speaker);
        else if (id === "record") screen.comms.record(!screen.audio.recording);
        else screen.pad = !screen.pad;
    }

    Column {
        visible: !(screen.low && screen.pad)
        y: screen.low ? (waitingCard.visible ? 84 : Theme.space5) : screen.beside(screen.pad ? 72 : 120, height)
        width: parent.width
        spacing: screen.low ? Theme.space1 : Theme.space3
        Text {
            anchors.horizontalCenter: parent.horizontalCenter
            text: screen.ringing ? "Incoming call" : screen.phase === "dialling" ? (screen.front && screen.front.state === "calling" ? "Ringing" : "Calling")
                : screen.phase === "held" ? "On hold" : screen.phase === "failed" ? "Call failed" : screen.phase === "ended" ? (screen.front ? screen.front.words : "") : screen.comms ? screen.comms.talkTime : ""
            color: screen.phase === "failed" ? Theme.redText : Theme.c.muted
            font.family: Theme.font
            font.pixelSize: Theme.textLg
        }
        Rectangle {
            visible: !screen.pad && !screen.low
            anchors.horizontalCenter: parent.horizontalCenter
            width: 132
            height: 132
            radius: 66
            color: Theme.c.surface
            border.width: 2
            border.color: screen.ringing ? Theme.c.green : Theme.c.border
            Text { id: initial; anchors.centerIn: parent; visible: /[A-Za-z]/.test(text) && screen.name !== "No caller ID"; text: screen.name.charAt(0).toUpperCase(); color: Theme.c.fg; font.family: Theme.font; font.pixelSize: 52; font.weight: Font.DemiBold }
            Glyph { anchors.centerIn: parent; visible: !initial.visible; name: "user"; size: 60 }
        }
        Text {
            x: 24
            width: parent.width - 48
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.WordWrap
            maximumLineCount: 2
            elide: Text.ElideRight
            text: screen.name
            textFormat: Text.PlainText
            color: Theme.c.fg
            font.family: Theme.font
            font.pixelSize: Theme.textDisplay
            font.weight: Font.Bold
        }
        Text { visible: text !== "" && text !== screen.name; anchors.horizontalCenter: parent.horizontalCenter; text: screen.front ? screen.front.number || "" : ""; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textLg }
        Text {
            visible: text !== ""
            x: 32
            width: parent.width - 64
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.WordWrap
            text: !screen.comms ? "" : screen.phase === "failed" ? screen.comms.failure : screen.comms.callNote !== "" ? screen.comms.callNote
                : screen.talking && !screen.audio.running ? "There is no sound on this call. This phone's call audio is not working yet."
                : screen.phase === "ended" && screen.front && screen.front.seconds > 0 ? screen.comms.length(screen.front.seconds) : ""
            color: screen.phase === "ended" ? Theme.c.muted : Theme.yellowText
            font.family: Theme.font
            font.pixelSize: Theme.text
        }
    }

    // ---- Someone else rings
    Rectangle {
        id: waitingCard
        visible: screen.comms !== null && screen.comms.waiting !== null && screen.comms.waiting.ringing && !screen.ringing
        x: Theme.space3
        y: Theme.space3
        width: parent.width - 2 * Theme.space3
        height: 64
        radius: Theme.radiusLg
        color: Theme.c.surface
        border.width: 1
        border.color: Theme.c.border
        Text { x: Theme.space4; anchors.verticalCenter: parent.verticalCenter; width: parent.width - 140; elide: Text.ElideRight; text: screen.comms && screen.comms.waiting ? screen.comms.waiting.name + " is calling" : ""; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text }
        ObButton { semanticId: "call-waiting-decline"; anchors.right: parent.right; anchors.rightMargin: Theme.space2; anchors.verticalCenter: parent.verticalCenter; kind: "danger"; text: "Decline"; onClicked: screen.comms.decline(screen.comms.waiting.id) }
    }

    // ---- Tones
    Text { visible: screen.pad; anchors.horizontalCenter: parent.horizontalCenter; anchors.bottom: tones.top; anchors.bottomMargin: Theme.space3; width: parent.width - 48; horizontalAlignment: Text.AlignHCenter; elide: Text.ElideLeft; text: screen.sent; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textXl }
    PhoneKeys {
        id: tones
        visible: screen.pad
        anchors.horizontalCenter: parent.horizontalCenter
        keyH: screen.low ? 48 : 70
        rowSpacing: screen.low ? 4 : Theme.space2
        anchors.bottom: screen.low ? parent.bottom : row.top
        anchors.bottomMargin: screen.low ? 152 : Theme.space5
        onPressed: k => { screen.stir(); screen.sent += k; screen.comms.tones(k); }
    }

    // ---- Mute, keypad, speaker
    Row {
        id: row
        visible: screen.controls.length > 0 && !(screen.low && screen.pad)
        anchors.horizontalCenter: parent.horizontalCenter
        y: screen.beside(parent.height - 100 - (screen.low ? 140 : 200), 100)
        spacing: screen.controls.length > 3 ? Math.min(12, Math.floor((screen.width - 4 * 92) / 5)) : 28
        Repeater {
            model: screen.controls
            delegate: Item {
                id: control
                required property var modelData
                width: 92
                height: 100
                objectName: "call-" + modelData.id
                Accessible.role: Accessible.Button
                Accessible.name: modelData.name + (modelData.on ? ", on" : ", off")
                Accessible.onPressAction: screen.press(modelData.id)
                Rectangle {
                    anchors.horizontalCenter: parent.horizontalCenter
                    width: 72
                    height: 72
                    radius: 36
                    color: control.modelData.id === "record" && control.modelData.on ? Theme.c.red : control.modelData.on ? Theme.c.fg : controlMa.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : Theme.c.surface
                    border.width: 1
                    border.color: Theme.c.border
                    Glyph { anchors.centerIn: parent; name: control.modelData.glyph; size: 30; stroke: control.modelData.id === "keypad" ? 3 : 1.75; ink: control.modelData.on ? Theme.c.bg : Theme.c.fg }
                }
                Text { anchors.horizontalCenter: parent.horizontalCenter; y: 80; text: control.modelData.name; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textMd }
                MouseArea { id: controlMa; anchors.fill: parent; onClicked: screen.press(control.modelData.id) }
            }
        }
    }

    // ---- Answer, decline, end
    Repeater {
        model: screen.ringing ? [ { id: "decline", name: "Decline", glyph: "hangup" }, { id: "answer", name: "Answer", glyph: "phone" } ]
            : screen.phase === "failed" ? [ { id: "close", name: "Close", glyph: "close" } ] : screen.phase === "ended" || screen.phase === "" ? [] : [ { id: "end", name: "End call", glyph: "hangup" } ]
        delegate: Item {
            id: big
            required property var modelData
            readonly property color fill: modelData.id === "answer" ? Theme.c.green : modelData.id === "close" ? Theme.c.surface : Theme.c.red
            function go() {
                if (big.modelData.id === "answer") screen.comms.answer();
                else if (big.modelData.id === "close") screen.comms.dismiss();
                else if (big.modelData.id === "decline") screen.comms.decline(screen.front.id);
                else screen.comms.end();
            }
            width: 120
            height: 128
            x: modelData.id === "decline" ? 56 : modelData.id === "answer" ? screen.width - 56 - width : Math.round((screen.width - width) / 2)
            y: screen.beside(screen.height - height - (screen.low ? 4 : 48), height)
            objectName: "call-" + modelData.id
            Accessible.role: Accessible.Button
            Accessible.name: modelData.name
            Accessible.onPressAction: big.go()
            Rectangle {
                anchors.horizontalCenter: parent.horizontalCenter
                width: 92
                height: 92
                radius: 46
                color: bigMa.pressed ? Qt.darker(big.fill, 1.25) : big.fill
                Glyph { anchors.centerIn: parent; name: big.modelData.glyph; size: 40; stroke: 2; ink: Theme.onColor(big.fill) }
            }
            Text { anchors.horizontalCenter: parent.horizontalCenter; y: 102; text: big.modelData.name; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold }
            MouseArea { id: bigMa; anchors.fill: parent; onClicked: big.go() }
        }
    }
    ObButton { visible: screen.ringing; semanticId: "call-silence"; anchors.horizontalCenter: parent.horizontalCenter; y: screen.beside(screen.height - (screen.low ? 196 : 250), Theme.controlH); text: "Silence"; onClicked: screen.comms.silence() }
    // No room for the row above while the keypad is open
    ObButton { visible: screen.low && screen.pad; semanticId: "call-keypad-close"; x: Theme.space3; y: screen.height - 84; height: Theme.controlH; text: "Close keypad"; onClicked: screen.pad = false }
    // The call goes on; the phone can be used
    ObButton { visible: screen.talking || screen.phase === "dialling" || screen.phase === "held"; semanticId: "call-hide"; x: Theme.space3; y: Theme.space3; kind: "ghost"; text: "Hide"; onClicked: screen.comms.hidden = true }

    Rectangle {
        objectName: "call-asleep"
        visible: screen.asleep
        anchors.fill: parent
        color: "black"
        Text { visible: screen.tapped > 0; anchors.horizontalCenter: parent.horizontalCenter; y: Math.round(parent.height / 3); text: "Tap twice for the call"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.text }
        MouseArea {
            anchors.fill: parent
            onPressed: m => {
                const now = Date.now(), quick = now - screen.tapped < 450;
                if (quick) screen.stir(); else screen.tapped = now;
            }
        }
    }
}
