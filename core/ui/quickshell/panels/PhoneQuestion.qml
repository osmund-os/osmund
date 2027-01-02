import QtQuick
import qs.controls
import qs.panels
import qs.theme
import "AndroidWords.js" as Words

// An Android app wants something: the camera, a file, a contact. It lies over the whole screen, bars too, which no
// app can draw on. The buttons sleep for a moment, so a finger that was tapping in the app answers nothing.
Item {
    id: ask
    objectName: "phone-question"
    Accessible.role: Accessible.Dialog
    property var droid: null
    property var comms: null
    property var question: null
    property bool shown: false         // false under the lock screen and a call
    readonly property string kind: ask.question ? ask.question.kind : ""
    readonly property string app: ask.question ? Words.nameOf(ask.question) : ""
    readonly property var say: Words.ask(ask.kind === "permission" ? ask.question.permission : "files")
    readonly property string words: "“" + ask.app + "” wants to " + ask.say.wants
    Accessible.name: ask.words
    property bool awake: false
    readonly property string key: ask.shown && ask.question ? ask.question.id : ""
    onKeyChanged: { ask.awake = false; if (ask.key !== "") wake.restart(); picker.want = ask.key === "" ? null : ask.wantedFiles(); }
    Timer { id: wake; interval: 700; onTriggered: ask.awake = true }

    function wantedFiles() {
        const q = ask.question;
        if (q.kind === "pick-files") {
            if (q.folder) return { title: "Choose a folder", here: "Share this folder", writes: q.write === true };
            const kinds = Words.kindsOf(q.types);
            return kinds.length > 0 ? { title: "Choose what to share", many: q.many === true, kinds: kinds } : { title: "Choose what to share", many: q.many === true };
        }
        return q.kind === "save-file" ? { title: "Choose a folder", here: "Save here", writes: true } : null;
    }
    function choose(id) { if (ask.awake && ask.question) ask.droid.answer(ask.question.id, { choice: id }); }
    // Back is a no, and never a yes
    function goBack() {
        if (!ask.question || !ask.awake) return;
        if (ask.kind === "permission") ask.choose("no");
        else if (ask.kind === "pick-contact") ask.droid.answer(ask.question.id, {});
        else picker.goBack();
    }

    Item {
        visible: ask.kind === "permission"
        anchors.fill: parent
        MouseArea { anchors.fill: parent }
        Rectangle {
            x: Theme.space3
            width: parent.width - 2 * x
            height: inside.height + 2 * Theme.space5
            anchors.bottom: parent.bottom
            anchors.bottomMargin: Theme.phoneNavH + Theme.space3
            radius: Theme.panelRadius(Theme.radiusLg)
            color: Theme.panelBg
            border.width: 1
            border.color: Theme.panelBorder
            Column {
                id: inside
                x: Theme.space4
                y: Theme.space5
                width: parent.width - 2 * x
                spacing: Theme.space3
                Item {
                    width: parent.width
                    height: 76
                    PhoneAndroidIcon { x: Math.round(parent.width / 2) - 76; size: 68; name: ask.app; icon: ask.question ? ask.question.icon || "" : "" }
                    Rectangle {
                        x: Math.round(parent.width / 2) + 8
                        width: 68
                        height: 68
                        radius: 34
                        color: Theme.alpha(Theme.c.accent, Theme.selectedAlpha)
                        Glyph { anchors.centerIn: parent; name: ask.say.icon; size: 36; ink: Theme.c.fg }
                    }
                }
                Text { objectName: "question-words"; width: parent.width; horizontalAlignment: Text.AlignHCenter; wrapMode: Text.Wrap; maximumLineCount: 4; elide: Text.ElideRight; text: ask.words; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textLg; font.weight: Font.DemiBold }
                Text { width: parent.width; horizontalAlignment: Text.AlignHCenter; wrapMode: Text.WordWrap; text: ask.say.means; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text }
                Repeater {
                    model: ask.kind === "permission" ? Words.answers(ask.question.permission) : []
                    delegate: ObButton {
                        required property var modelData
                        semanticId: "answer-" + modelData.id
                        width: inside.width
                        height: 54
                        enabled_: ask.awake
                        text: modelData.name
                        onClicked: ask.choose(modelData.id)
                    }
                }
                Row {
                    anchors.horizontalCenter: parent.horizontalCenter
                    spacing: Theme.space2
                    OsmundMark { size: 16; anchors.verticalCenter: parent.verticalCenter }
                    Text { text: "OSmund is asking, not the app. You can change this in Settings, Apps."; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textXs }
                }
            }
        }
    }

    PhonePickFiles {
        id: picker
        y: Theme.phoneBarH
        width: parent.width
        height: parent.height - y - Theme.phoneNavH
        note: !ask.question ? "" : ask.kind === "save-file" ? "“" + ask.app + "” wants to save “" + Words.fileName(ask.question.suggested) + "”" : "“" + ask.app + "” gets only what you choose" + (ask.question.write ? ", and can change it" : "")
        onClosed: ask.droid.answer(ask.question.id, { paths: [] })
        onChosen: (paths, folders) => {
            if (!ask.awake) return;
            const good = paths.filter(p => !Words.isMarked(p));
            ask.droid.answer(ask.question.id, { paths: ask.kind === "save-file" && good.length > 0 ? [good[0].replace(/\/$/, "") + "/" + Words.fileName(ask.question.suggested)] : good });
        }
    }
    PhonePickPeople {
        visible: ask.kind === "pick-contact" && ask.shown
        y: Theme.phoneBarH
        width: parent.width
        height: parent.height - y - Theme.phoneNavH
        comms: ask.comms
        want: ask.question && ask.question.want ? ask.question.want : "phone"
        title: "Choose someone for “" + ask.app + "”"
        onValue: text => { if (ask.awake) ask.droid.answer(ask.question.id, { value: text }); }
        onClosed: if (ask.question) ask.droid.answer(ask.question.id, {})
    }
}
