import Quickshell.Io
import QtQuick
import qs.controls
import qs.theme

// The assistant's settings: which AI, which speech engine, what each is sent, and everything it did.
Item {
    id: page
    objectName: "assistant-settings-page"
    Accessible.role: Accessible.Pane
    Accessible.name: "Assistant settings"
    property var assist: null          // PhoneAssist
    readonly property var now: page.assist ? page.assist.settings : ({ ai: "off", model: "", computer: "", computer_model: "", screen: false, apps: "off", speech: "off", speech_computer: "" })
    property string note: ""
    property string typing: ""         // key | computer | computer_model | speech_computer
    property var log: []
    property bool clearing: false
    property bool showTasks: false

    onVisibleChanged: { picker.end(); page.note = ""; page.typing = ""; page.showTasks = false; field.clear(); if (visible) page.readLog(); }
    function readLog() { if (page.assist) page.assist.ask({ cmd: "log" }, r => { if (r.ok) page.log = r.lines.slice(0, 40); }); }
    function set(name, value) { page.note = ""; page.assist.set(name, value, r => { page.note = r.ok ? "" : r.error; page.readLog(); }); }
    function goBack() {
        if (picker.box) { picker.end(); return true; }
        if (page.showTasks) return tasks.goBack();
        if (page.clearing) { page.clearing = false; return true; }
        if (page.typing !== "") { page.typing = ""; field.clear(); page.note = ""; return true; }
        return false;
    }
    function edit(name) {
        field.clear();
        page.note = "";
        page.typing = name;
        if (name !== "key") field.insert(page.now[name]);
    }
    function save() {
        const what = page.typing, value = field.text;
        const done = r => { if (r.ok) { page.typing = ""; field.clear(); page.note = ""; } else page.note = r.error; page.readLog(); };
        if (what === "key") page.assist.ask({ cmd: "key", value: value }, done);
        else page.assist.set(what, value, done);
    }
    readonly property bool claude: page.now.ai === "claude-code" || page.now.ai === "claude-api"
    readonly property string leaves: page.now.ai === "off"
        ? "Nothing. Simple commands are understood on this phone."
        : page.claude
            ? "What you ask, when it isn't a simple command, goes to Anthropic, with how each step went. Your contacts, their numbers and your messages don't. Anthropic keeps what it gets for 30 days or more, depending on your account."
            : "What you ask, when it isn't a simple command, goes to your own computer over Tailscale, and nowhere else from here."
    readonly property string leavesScreen: !page.now.screen || page.now.ai === "off" ? "" : page.claude
        ? "When you ask it to use the screen, the names and words on that screen go to Anthropic too, messages and web pages included. Passwords don't."
        : "When you ask it to use the screen, the names and words on that screen go to your computer too. Passwords don't."
    readonly property string leavesApps: page.now.apps === "off" ? "" : "While it uses an app for you, what that app shows goes to the AI you chose at every step: Anthropic, or your own computer" + (page.now.apps === "pictures" ? ", and pictures of it to Anthropic when the words aren't enough. In pictures, password boxes and everything that isn't the app are painted over." : ".")
    readonly property string leavesSpeech: page.now.speech === "computer" ? "Your voice goes to your own computer over Tailscale while you hold to talk." : page.now.speech === "off" ? "The microphone is never used." : "Your voice is turned into words on this phone."

    component Head: Text {
        width: parent ? parent.width : 0
        topPadding: Theme.space3
        color: Theme.c.fg
        font.family: Theme.font
        font.pixelSize: Theme.textLg
        font.weight: Font.DemiBold
    }
    component Words: Text {
        width: parent ? parent.width : 0
        wrapMode: Text.WordWrap
        textFormat: Text.PlainText
        color: Theme.c.muted
        font.family: Theme.font
        font.pixelSize: Theme.textMd
    }
    // One of a list, with a line about it
    component Pick: Rectangle {
        id: pick
        property string name: ""
        property string sub: ""
        property string key: ""
        property bool on: false
        signal picked()
        width: parent ? parent.width : 0
        height: 64
        radius: Theme.radiusLg
        color: ma.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : pick.on ? Theme.alpha(Theme.c.accent, Theme.selectedAlpha) : Theme.c.surface
        border.width: pick.on ? 2 : 1
        border.color: pick.on ? Theme.focusRing : Theme.c.border
        objectName: "assistant-pick-" + pick.key
        Accessible.role: Accessible.RadioButton
        Accessible.name: pick.name + ", " + pick.sub
        Accessible.checked: pick.on
        Accessible.onPressAction: pick.picked()
        Text { x: 16; y: 12; width: parent.width - 60; elide: Text.ElideRight; text: pick.name; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold }
        Text { x: 16; y: 35; width: parent.width - 60; elide: Text.ElideRight; text: pick.sub; textFormat: Text.PlainText; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
        Glyph { visible: pick.on; anchors.right: parent.right; anchors.rightMargin: 16; anchors.verticalCenter: parent.verticalCenter; name: "check"; size: Theme.iconLg; ink: Theme.c.fg }
        MouseArea { id: ma; anchors.fill: parent; onClicked: pick.picked() }
    }

    Flickable {
        visible: page.typing === "" && !page.showTasks
        x: Theme.space4
        width: parent.width - 2 * Theme.space4
        height: parent.height
        contentHeight: col.height + Theme.space5
        clip: true
        Column {
            id: col
            width: parent.width
            spacing: Theme.space2
            Item { width: parent.width; height: 60; Text { anchors.verticalCenter: parent.verticalCenter; text: "Assistant"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: 28; font.weight: Font.Bold } }

            Rectangle {
                width: parent.width
                height: told.height + 2 * Theme.space4
                radius: Theme.radiusLg
                color: Theme.c.surface
                border.width: 1
                border.color: Theme.c.border
                Column {
                    id: told
                    x: Theme.space4
                    y: Theme.space4
                    width: parent.width - 2 * Theme.space4
                    spacing: Theme.space2
                    Text { text: "What leaves this phone"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.Bold }
                    Words { text: page.leaves; color: Theme.c.fg }
                    Words { visible: text !== ""; text: page.leavesScreen; color: Theme.c.fg }
                    Words { visible: text !== ""; text: page.leavesApps; color: Theme.c.fg }
                    Words { text: page.leavesSpeech; color: Theme.c.fg }
                }
            }
            Text { visible: page.note !== ""; width: parent.width; wrapMode: Text.WordWrap; text: page.note; textFormat: Text.PlainText; color: Theme.redText; font.family: Theme.font; font.pixelSize: Theme.text }

            Head { text: "AI, for what isn't a simple command" }
            Pick { key: "off"; name: "Off"; sub: "Simple commands only"; on: page.now.ai === "off"; onPicked: page.set("ai", "off") }
            Pick { key: "claude-code"; name: "Claude, with Claude Code"; sub: page.assist && page.assist.hasClaude ? "Uses the sign-in in the Claude app" : "Claude Code is not installed"; on: page.now.ai === "claude-code"; onPicked: page.set("ai", "claude-code") }
            Pick { key: "claude-api"; name: "Claude, with an API key"; sub: page.assist && page.assist.hasKey ? "Paid for by use, on your key" : "Needs a key from Anthropic"; on: page.now.ai === "claude-api"; onPicked: page.set("ai", "claude-api") }
            Pick { key: "computer"; name: "My own computer"; sub: page.now.computer !== "" ? page.now.computer : "A model you run, over Tailscale"; on: page.now.ai === "computer"; onPicked: { page.set("ai", "computer"); if (page.now.computer === "") page.edit("computer"); } }

            PhoneChoice {
                visible: page.claude
                width: parent.width
                name: "Model"
                options: page.assist ? page.assist.models : []
                chosen: page.now.model
                onPicked: id => page.set("model", id)
            }
            Row {
                visible: page.now.ai === "claude-api" || page.now.ai === "computer"
                spacing: Theme.space2
                ObButton { semanticId: "assistant-key"; visible: page.now.ai === "claude-api"; height: Theme.controlH; text: page.assist && page.assist.hasKey ? "Change the key" : "Add the key"; onClicked: page.edit("key") }
                ObButton { semanticId: "assistant-key-remove"; visible: page.now.ai === "claude-api" && !!page.assist && page.assist.hasKey; height: Theme.controlH; kind: "ghost"; text: "Remove it"; onClicked: page.assist.ask({ cmd: "key", value: "" }, r => page.readLog()) }
                ObButton { semanticId: "assistant-computer"; visible: page.now.ai === "computer"; height: Theme.controlH; text: "Address"; onClicked: page.edit("computer") }
                ObButton { semanticId: "assistant-computer-model"; visible: page.now.ai === "computer"; height: Theme.controlH; text: page.now.computer_model === "" ? "Model name" : page.now.computer_model; onClicked: page.edit("computer_model") }
            }
            PhoneSwitch { visible: page.now.ai !== "off"; label: "Let it read the screen when I ask"; checked: page.now.screen; onToggled: page.set("screen", !page.now.screen) }

            Head { text: "My apps" }
            PhoneSwitch { label: "Let it use my apps"; checked: page.now.apps !== "off"; onToggled: page.set("apps", page.now.apps === "off" ? "names" : "off") }
            // By name it works with what apps say is on them. Pictures are another choice, as more leaves the phone
            PhoneSwitch { visible: page.now.apps !== "off"; label: "Let Claude see pictures of them too"; checked: page.now.apps === "pictures"; onToggled: page.set("apps", page.now.apps === "pictures" ? "names" : "pictures") }
            Words { visible: page.now.apps !== "off"; text: "Claude for apps. It is asked at every step, so a cheaper one makes a difference. Sonnet is suggested." }
            PhoneChoice {
                visible: page.now.apps !== "off"
                width: parent.width
                name: "Model for apps"
                options: page.assist ? page.assist.models.filter(m => m.id !== "claude-fable-5-2").map(m => ({ id: m.id, name: m.name.split(" ")[0] })) : []
                chosen: page.now.apps_model
                onPicked: id => page.set("apps_model", id)
            }
            Words { text: "It can look things up, fill things in and reply for you, in any app, while you watch, here and in OSmund AI. It asks before it types, sends, books, buys or changes anything. Passwords, codes and card numbers stay yours to type. It can still make mistakes, and a web page may try to mislead it, so read each question before you say yes." }
            ObButton { semanticId: "assistant-tasks"; height: Theme.controlH; text: "What it did in apps"; onClicked: page.showTasks = true }

            Head { text: "Speech" }
            Pick { key: "speech-off"; name: "Off"; sub: "Type instead"; on: page.now.speech === "off"; onPicked: page.set("speech", "off") }
            Repeater {
                model: page.assist ? page.assist.engines : []
                delegate: Pick { required property string modelData; key: "speech-" + modelData; name: "On this phone: " + modelData; sub: "Works with no network"; on: page.now.speech === modelData; onPicked: page.set("speech", modelData) }
            }
            Pick { key: "speech-computer"; name: "My own computer"; sub: page.now.speech_computer !== "" ? page.now.speech_computer : "A speech server you run, over Tailscale"; on: page.now.speech === "computer"; onPicked: { page.set("speech", "computer"); if (page.now.speech_computer === "") page.edit("speech_computer"); } }
            ObButton { semanticId: "assistant-speech-computer"; visible: page.now.speech === "computer"; height: Theme.controlH; text: "Address"; onClicked: page.edit("speech_computer") }
            Words { visible: !page.assist || page.assist.engines.length === 0; text: "No engine is installed on this phone." }

            Head { visible: page.assist && page.assist.voices.length > 0; text: "Spoken answers" }
            PhoneSwitch { objectName: "assistant-aloud"; visible: page.assist && page.assist.voices.length > 0; label: "Say short answers aloud"; checked: page.now.aloud === true; onToggled: page.set("aloud", page.now.aloud !== true) }
            Repeater {
                model: page.assist && page.now.aloud === true ? page.assist.voices : []
                delegate: Pick { required property string modelData; required property int index; key: "voice-" + modelData; name: modelData.charAt(0).toUpperCase() + modelData.slice(1); sub: "Made on this phone, with no network"; on: page.now.voice === modelData || page.now.voice === "" && index === 0; onPicked: page.set("voice", modelData) }
            }
            Words { visible: page.now.aloud === true; text: "Anyone near you can hear it. It stays quiet in Silent, in a call, while something rings and while the microphone listens. Touch the screen anywhere to stop it. Of a long answer only the beginning is said." }

            Head { text: "Always" }
            Words { text: "It asks before it calls, texts, types, or taps anything that could change something. It never calls emergency numbers, never reads what is in a password box, and never types in one that is marked as such. While the phone is locked it only silences the phone and sets alarms and timers. It listens only while you ask it to." }

            Head { text: "What it did" }
            Words { visible: page.log.length === 0; text: "Nothing yet." }
            Repeater {
                model: page.log
                delegate: Item {
                    id: entry
                    required property var modelData
                    width: col.width
                    height: what.height + 10
                    Text { width: 96; text: Qt.formatDateTime(new Date(entry.modelData.at * 1000), "d MMM HH:mm"); color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
                    Text {
                        id: what
                        x: 100
                        width: parent.width - 100
                        wrapMode: Text.Wrap
                        text: ({ heard: "You: ", said: "Said: ", did: "Did: ", asked: "Asked: ", answered: "You tapped: ", sent: "Sent: ", stop: "Stop: ", problem: "Problem: ", setting: "Setting: ", yours: "Yours: ", listen: "" }[entry.modelData.kind] || "") + entry.modelData.text
                        textFormat: Text.PlainText
                        color: Theme.c.fg
                        font.family: Theme.font
                        font.pixelSize: Theme.textSm
                    }
                }
            }
            ObButton { semanticId: "assistant-log-clear"; visible: page.log.length > 0; height: Theme.controlH; text: "Clear this list"; onClicked: page.clearing = true }
        }
    }
    PhoneConfirm {
        visible: page.clearing
        question: "Clear the list of what the assistant did?"
        yes: "Clear"
        onConfirmed: { page.clearing = false; page.assist.ask({ cmd: "log-clear" }, r => page.readLog()); }
        onCancelled: page.clearing = false
    }

    PhoneAssistantTasks { id: tasks; visible: page.showTasks && page.visible; anchors.fill: parent; assist: page.assist; onCloseRequested: page.showTasks = false }

    // One line to fill in
    Column {
        visible: page.typing !== ""
        x: Theme.space4
        y: Theme.space4
        width: parent.width - 2 * Theme.space4
        spacing: Theme.space3
        Text { width: parent.width; wrapMode: Text.WordWrap; text: page.typing === "key" ? "Your Anthropic API key" : page.typing === "computer_model" ? "The model's name on your computer" : page.typing === "computer" ? "Your computer's address for the AI" : "Your computer's address for speech"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: 22; font.weight: Font.Bold }
        Words { text: page.typing === "key" ? "From platform.claude.com. Only this phone's owner can read it, and it is only ever sent to Anthropic." : page.typing === "computer_model" ? "Leave it empty for a server with one model." : "Its Tailscale address and port, like 100.101.102.103:8080" }
        Rectangle {
            width: parent.width
            height: 60
            radius: Theme.radiusLg
            color: Theme.c.surface
            border.width: 1
            border.color: Theme.c.accent
            EditLine {
                id: field
                shown: page.visible && page.typing !== ""
                x: Theme.space3
                width: parent.width - 2 * Theme.space3
                height: parent.height
                objectName: "assistant-field-password"
                placeholder: page.typing === "key" ? "sk-ant-..." : page.typing === "computer_model" ? "Model" : "100.x.x.x:8080"
                limit: 300
                size: 16
                hidden: page.typing === "key"
                marks: picker
            }
        }
        Text { visible: page.note !== ""; width: parent.width; wrapMode: Text.WordWrap; text: page.note; textFormat: Text.PlainText; color: Theme.redText; font.family: Theme.font; font.pixelSize: Theme.text }
        Row {
            spacing: Theme.space2
            ObButton { semanticId: "assistant-field-cancel"; height: Theme.controlH; text: "Cancel"; onClicked: page.goBack() }
            ObButton { semanticId: "assistant-field-save"; height: Theme.controlH; kind: "primary"; text: "Save"; onClicked: page.save() }
        }
    }
    TouchKeyboard {
        id: typist
        visible: page.typing !== ""
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        height: implicitHeight
        into: field
        kind: page.typing === "key" ? "password" : "url"
        enter: "done"
        onKeyPressed: t => field.insert(t)
        onBackspacePressed: field.erase()
        onEnterPressed: page.save()
    }
    PhoneSelect { id: picker; keysH: page.typing !== "" ? typist.height : 0 }
}
