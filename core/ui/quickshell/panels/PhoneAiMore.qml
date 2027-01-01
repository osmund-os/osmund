import QtQuick
import qs.controls
import qs.theme

// The app's settings: who can answer, rules for every thread, what is kept, and what leaves the phone.
Item {
    id: page
    objectName: "ai-settings"
    Accessible.role: Accessible.Pane
    Accessible.name: "Settings of OSmund AI"
    property var link: null
    signal addWay()
    signal pair()
    signal rules(string scope, string target, string text)
    signal dropPlan(var way)
    signal deleteAll()
    signal unpair()
    signal assistantSettings()
    signal closeRequested()
    readonly property var ways: page.link ? page.link.ways : ({ phone: [], rules: [] })
    readonly property var pc: page.link ? page.link.pc : ({ state: "none" })
    readonly property var globalRule: page.ways.rules.find(r => r.scope === "global") || null

    component Head: Text { width: parent ? parent.width : 0; topPadding: Theme.space3; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textLg; font.weight: Font.DemiBold }
    component Words: Text { width: parent ? parent.width : 0; wrapMode: Text.WordWrap; textFormat: Text.PlainText; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd }
    component Entry: Rectangle {
        id: entry
        property string key: ""
        property string name: ""
        property string sub: ""
        property string glyph: ""
        property string act: ""
        signal used()
        width: parent ? parent.width : 0
        height: 66
        radius: Theme.radiusLg
        color: entryMa.pressed && entry.act !== "" ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : Theme.c.surface
        border.width: 1
        border.color: Theme.c.border
        objectName: "ai-set-" + entry.key
        Accessible.role: entry.act !== "" ? Accessible.Button : Accessible.StaticText
        Accessible.name: entry.name + ", " + entry.sub + (entry.act !== "" ? ", " + entry.act : "")
        Accessible.onPressAction: if (entry.act !== "") entry.used()
        Glyph { x: 16; anchors.verticalCenter: parent.verticalCenter; name: entry.glyph; size: Theme.iconLg }
        Text { x: 54; y: 13; width: parent.width - 70 - doing.implicitWidth - 10; elide: Text.ElideRight; text: entry.name; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold }
        Text { x: 54; y: 36; width: parent.width - 70 - doing.implicitWidth - 10; elide: Text.ElideRight; text: entry.sub; textFormat: Text.PlainText; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
        Text { id: doing; anchors.right: parent.right; anchors.rightMargin: 16; anchors.verticalCenter: parent.verticalCenter; text: entry.act; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textMd; font.weight: Font.DemiBold }
        MouseArea { id: entryMa; anchors.fill: parent; enabled: entry.act !== ""; onClicked: entry.used() }
    }

    Rectangle { anchors.fill: parent; color: Theme.c.bg }
    PhoneAiHead { id: bar; title: "Settings"; onBack: page.closeRequested() }
    Flickable {
        y: bar.height
        width: parent.width
        height: parent.height - y
        contentHeight: col.height + 32
        clip: true
        Column {
            id: col
            x: Theme.space4
            width: parent.width - 2 * Theme.space4
            spacing: Theme.space2
            Head { text: "On this phone" }
            Repeater {
                model: page.ways.phone
                delegate: Entry { required property var modelData; key: modelData.id; glyph: modelData.local ? "computer" : modelData.provider === "anthropic" ? "spark" : "user"; name: modelData.label; sub: modelData.why; act: modelData.extra === true ? "Remove" : ""; onUsed: page.dropPlan(modelData) }
            }
            ObButton { semanticId: "ai-add-way"; height: Theme.controlH; text: "Add another"; onClicked: page.addWay() }

            Head { text: "My computer" }
            Entry { visible: page.pc.state !== "none"; key: "pc"; glyph: "computer"; name: page.pc.name || "Your computer"; sub: ({ on: "Connected", away: "Off or out of reach", off: "Switched off for this phone", out: "It no longer knows this phone" })[page.pc.state] || ""; act: "Forget"; onUsed: page.unpair() }
            Words { visible: page.pc.state !== "none"; text: "To take this phone off for good, remove it in Phone companion on the computer too." }
            ObButton { visible: page.pc.state === "none"; semanticId: "ai-pair-start"; height: Theme.controlH; text: "Connect its AI Hub"; onClicked: page.pair() }

            Head { text: "Rules for every thread" }
            Words { text: page.globalRule ? page.globalRule.text : "None yet. For example: “Answer briefly. I live in Leeds. Use metric units.”"; color: page.globalRule ? Theme.c.fg : Theme.c.muted }
            ObButton { semanticId: "ai-rules-global"; height: Theme.controlH; text: page.globalRule ? "Change them" : "Write some"; onClicked: page.rules("global", "", page.globalRule ? page.globalRule.text : "") }
            Words { text: "They go along with each message from this phone. A group and a thread can have more of their own. Your computer has its own rules." }

            Head { text: "What is kept" }
            PhoneSwitch { label: "Keep threads on this phone"; checked: page.link !== null && page.link.keep; onToggled: page.link.ask("keep", { on: !page.link.keep }) }
            Words { text: page.link && page.link.keep ? "Only here, and only for this phone's owner. Nothing is copied anywhere. Deleting a thread deletes its files too." : "New threads are only in memory, and gone after a restart. So is the copy of your computer's threads. Threads from before stay until you delete them." }
            ObButton { semanticId: "ai-delete-all"; height: Theme.controlH; kind: "danger"; text: "Delete every thread on this phone"; onClicked: page.deleteAll() }

            Head { text: "On the phone itself" }
            PhoneSwitch { label: "Let it read the screen when I ask"; checked: page.ways.screen === true; onToggled: page.link.other({ cmd: "set", name: "screen", value: page.ways.screen !== true }, (r, asked) => page.link.ask("ways")) }
            Words { text: "It can set timers and alarms, open apps, change settings, call and text. Calls, texts, typing and most taps are asked about each time. After it has read a file, a picture, a page or your screen, everything is, because what others wrote could be trying to steer it." }
            ObButton { semanticId: "ai-assistant-settings"; height: Theme.controlH; text: "Voice and what it did"; onClicked: page.assistantSettings() }
        }
    }
}
