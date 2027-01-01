import QtQuick
import qs.controls
import qs.theme

// The first two minutes: who should answer, what each of them gets to see, and a real answer at the end.
Item {
    id: page
    objectName: "ai-setup"
    Accessible.role: Accessible.Pane
    Accessible.name: "Set up OSmund AI"
    property var link: null            // PhoneAiLink
    property string step: "choose"     // choose | plan | key | computer | pair | trying
    property string account: ""        // which plan
    property bool first: true          // nothing works yet
    signal signIn(string account)
    signal typeKey()
    signal typeAddress()
    signal typeCode()
    signal typePassword(string user, string wrong)
    signal openLink(string url)
    signal finished()
    signal closeRequested()

    readonly property var now: page.link && page.link.setup ? page.link.setup : ({ step: "" })
    readonly property var plan: page.link ? page.link.ways.phone.find(w => w.provider === "claude-sub" && w.account === page.account) || null : null
    readonly property bool hasKey: page.link !== null && page.link.ways.phone.some(w => w.provider === "anthropic" && w.ready)
    function start(step) {
        page.step = step;
        page.trying = false;
        if (page.link) page.link.setup = null;
        if (step === "plan" && page.link) page.link.ask("login");
        else if (step === "computer" && page.link) page.link.ask("find-computers");
    }
    property bool trying: false
    readonly property bool waiting: page.trying && page.now.step !== "failed"
    property var tried: null
    function attempt(way) { page.tried = way; page.trying = true; page.link.setup = null; page.link.ask("try", { way: way }); }
    function goBack() { if (page.step !== "choose") { page.start("choose"); return true; } return false; }
    Connections {
        target: page.link
        function onSetupChanged() { const s = page.link.setup; if (s && s.step === "password") page.typePassword(s.user, s.words || ""); }
    }

    component Words: Text {
        width: parent ? parent.width : 0
        wrapMode: Text.WordWrap
        textFormat: Text.PlainText
        color: Theme.c.muted
        font.family: Theme.font
        font.pixelSize: Theme.textMd
        lineHeight: 1.15
    }
    component Choice: Rectangle {
        id: pick
        property string key: ""
        property string name: ""
        property string sub: ""
        property string leaves: ""
        property string glyph: ""
        property bool later: false
        signal picked()
        width: parent ? parent.width : 0
        height: words.height + 28
        radius: Theme.radiusLg
        color: ma.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : Theme.c.surface
        border.width: 1
        border.color: Theme.c.border
        opacity: pick.later ? 0.6 : 1
        objectName: "ai-setup-" + pick.key
        Accessible.role: Accessible.Button
        Accessible.name: pick.name + ". " + pick.sub + " " + pick.leaves
        Accessible.onPressAction: if (!pick.later) pick.picked()
        Glyph { x: 16; y: 18; name: pick.glyph; size: Theme.iconLg }
        Column {
            id: words
            x: 54
            y: 14
            width: parent.width - 70
            spacing: 3
            Text { width: parent.width; wrapMode: Text.WordWrap; text: pick.name; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold }
            Words { text: pick.sub }
            Words { visible: pick.leaves !== ""; text: pick.leaves; color: Theme.c.fg }
        }
        MouseArea { id: ma; anchors.fill: parent; enabled: !pick.later; onClicked: pick.picked() }
    }

    Rectangle { anchors.fill: parent; color: Theme.c.bg }
    PhoneAiHead { id: bar; canBack: page.step !== "choose" || !page.first; title: ({ choose: page.first ? "OSmund AI" : "Add another", plan: "Claude, with your plan", key: "Claude, with an API key", computer: "A model on my computer", pair: "My computer" })[page.step] || ""; onBack: if (!page.goBack()) page.closeRequested() }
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
            spacing: Theme.space3

            // ---- Who should answer
            Words { visible: page.step === "choose" && page.first; text: "Ask anything, here or in threads on your computer. First choose who answers. You can add more, and change it in any thread."; font.pixelSize: Theme.text }
            Choice { visible: page.step === "choose" && page.link !== null && page.link.ways.plans; key: "plan"; glyph: "user"; name: "Claude, with your plan"; sub: "The sign-in of Claude Code on this phone."; leaves: "What you write goes to Anthropic, and uses your plan."; onPicked: { page.account = ""; page.start("plan"); } }
            Choice { visible: page.step === "choose"; key: "key"; glyph: "spark"; name: "Claude, with an API key"; sub: "You pay Anthropic for what you use."; leaves: "What you write goes to Anthropic."; onPicked: page.start("key") }
            Choice { visible: page.step === "choose"; key: "computer"; glyph: "computer"; name: "A model on my computer"; sub: "Free, over Tailscale, while your computer is awake."; leaves: "What you write goes to your own computer and no further."; onPicked: page.start("computer") }
            Choice { visible: page.step === "choose"; key: "later"; glyph: "screen"; later: true; name: "On this phone"; sub: "Later. Nothing would leave the phone." }
            Choice { visible: page.step === "choose" && page.link !== null && page.link.pc.state === "none"; key: "pair"; glyph: "branch"; name: "The AI Hub of my computer"; sub: "See and continue its threads, with its own plans and models."; leaves: "Your messages go to your computer. Its AIs answer, and send what they always send."; onPicked: page.start("pair") }
            Words { visible: page.step === "choose" && page.first; text: "Simple commands, such as “set a timer for ten minutes”, never leave this phone. Before it calls, texts or taps anything for you, it asks." }
            ObButton { visible: page.step === "choose" && page.first; semanticId: "ai-setup-skip"; height: Theme.controlH; kind: "ghost"; text: "Not now"; onClicked: page.finished() }

            // ---- A plan
            Words { visible: page.step === "plan"; text: page.plan === null || page.plan.why === "" ? "Looking at Claude Code…" : page.plan.fix === "login" ? "Claude Code is here, and not signed in" + (page.account !== "" ? " to this plan" : "") + " yet." : page.plan.ready ? "Claude Code is signed in on this phone." : page.plan.why + "."; color: Theme.c.fg; font.pixelSize: Theme.text }
            Words { visible: page.step === "plan" && page.plan !== null && page.plan.fix === "login"; text: "A terminal opens with Anthropic's own sign-in. Follow it in the browser. If you are shown a code, copy it and paste it in the terminal. Then come back here." }
            Words { visible: page.step === "plan"; text: "What leaves this phone: each message, what was said before in that thread, and what you attach. It goes to Anthropic, through Claude Code. Your contacts and texts don't." }
            Row {
                visible: page.step === "plan" && page.plan !== null && !page.waiting
                spacing: Theme.space2
                ObButton { visible: page.plan !== null && page.plan.fix === "login"; semanticId: "ai-sign-in"; kind: "primary"; height: Theme.controlH; text: "Sign in"; onClicked: page.signIn(page.account) }
                ObButton { visible: page.plan !== null && page.plan.ready; semanticId: "ai-try"; kind: "primary"; height: Theme.controlH; text: "Try it"; onClicked: page.attempt({ provider: "claude-sub", account: page.account, model: "claude-opus-5-6", effort: "medium" }) }
                ObButton { visible: page.plan !== null && !page.plan.ready; semanticId: "ai-look-again"; height: Theme.controlH; text: "Look again"; onClicked: page.link.ask("login") }
            }

            // ---- A key
            Words { visible: page.step === "key"; text: "Make a key at platform.claude.com, under API keys, and paste it here. Only this phone's owner can read it, it is never shown again, and it is only ever sent to Anthropic."; font.pixelSize: Theme.text; color: Theme.c.fg }
            Words { visible: page.step === "key"; text: "What leaves this phone: each message, what was said before in that thread, and what you attach. Anthropic keeps it for 30 days or more, depending on your account." }
            Row {
                visible: page.step === "key" && !page.waiting
                spacing: Theme.space2
                ObButton { semanticId: "ai-key"; kind: page.hasKey ? "secondary" : "primary"; height: Theme.controlH; text: page.hasKey ? "Change the key" : "Paste the key"; onClicked: page.typeKey() }
                ObButton { visible: page.hasKey; semanticId: "ai-try"; kind: "primary"; height: Theme.controlH; text: "Try it"; onClicked: page.tryKey() }
                ObButton { visible: !page.hasKey; semanticId: "ai-key-page"; height: Theme.controlH; text: "Get one"; onClicked: page.openLink("https://platform.claude.com/settings/keys") }
            }

            // ---- A model on the computer
            Words { visible: page.step === "computer" && page.now.step === "finding"; text: "Looking for models on your computers…"; font.pixelSize: Theme.text }
            Words { visible: page.step === "computer" && page.found !== null && !page.found.on; text: "Tailscale is off on this phone. Turn it on, then look again."; font.pixelSize: Theme.text; color: Theme.c.fg }
            Repeater {
                model: page.step === "computer" && page.found !== null && !page.waiting ? page.found.computers : []
                delegate: Column {
                    id: pc
                    required property var modelData
                    width: col.width
                    spacing: Theme.space2
                    Text { text: pc.modelData.name; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold }
                    Repeater {
                        model: pc.modelData.models
                        delegate: Choice { required property string modelData; key: "model-" + modelData; glyph: "computer"; name: modelData.split("/").pop().replace(/\.gguf$/, ""); sub: pc.modelData.address; onPicked: page.attempt({ provider: "local", account: pc.modelData.address, model: modelData, effort: "" }) }
                    }
                }
            }
            Words { visible: page.step === "computer" && page.found !== null && page.found.on && page.found.computers.length === 0; text: "No computer of yours is serving a model right now." + (page.found !== null && page.found.asleep.length > 0 ? " Asleep or off: " + page.found.asleep.join(", ") + "." : "") + "\n\nOn an OSmund computer: obuntu-llm serve MODEL --host with its Tailscale address. Ollama, llama.cpp, vLLM and LM Studio work too, once they listen there."; font.pixelSize: Theme.text; color: Theme.c.fg }
            Row {
                visible: page.step === "computer" && page.found !== null && !page.waiting
                spacing: Theme.space2
                ObButton { semanticId: "ai-find-again"; height: Theme.controlH; text: "Look again"; onClicked: page.start("computer") }
                ObButton { semanticId: "ai-address"; height: Theme.controlH; text: "Type an address"; onClicked: page.typeAddress() }
            }

            // ---- The hub on the computer
            Words { visible: page.step === "pair"; text: "1. On your computer, open Phone companion and choose Pair a phone.\n2. Copy the link beside the code, and send it here with Tailscale or type it.\n3. Type your computer's login password when this phone asks for it.\n4. On your computer, switch on “AI Hub on your phone” for this phone."; font.pixelSize: Theme.text; color: Theme.c.fg }
            Words { visible: page.step === "pair"; text: "Your computer decides what this phone may do: to begin with, nothing but reading. The password is locked for that computer before it leaves, and is not kept." }
            ObButton { visible: page.step === "pair" && ["", "failed"].indexOf(page.now.step) >= 0; semanticId: "ai-pair"; kind: "primary"; height: Theme.controlH; text: "Enter the link"; onClicked: page.typeCode() }
            Words { visible: page.step === "pair" && page.now.step === "pairing"; text: "One moment…"; font.pixelSize: Theme.text }
            Words { visible: page.step === "pair" && page.now.step === "paired"; text: "Paired. Now switch on “AI Hub on your phone” for this phone on your computer, and its threads show up under My computer."; font.pixelSize: Theme.text; color: Theme.c.fg }

            // ---- Does it work
            Words { visible: page.trying && (page.now.step === "" || page.now.step === "trying"); text: "Asking for a first answer…"; font.pixelSize: Theme.text }
            Rectangle {
                visible: page.trying && page.now.step === "works"
                width: parent.width
                height: works.height + 32
                radius: Theme.radiusLg
                color: Theme.c.surface
                border.width: 1
                border.color: Theme.c.green
                Column {
                    id: works
                    x: 16
                    y: 16
                    width: parent.width - 32
                    spacing: 6
                    Text { text: "It works"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textLg; font.weight: Font.Bold }
                    Words { text: page.now.step === "works" ? page.now.model + " says: “" + page.now.words + "”" : ""; color: Theme.c.fg; font.pixelSize: Theme.text }
                }
            }
            Words { visible: page.now.step === "failed"; text: page.now.step === "failed" ? page.now.words : ""; color: Theme.redText; font.pixelSize: Theme.text }
            ObButton { visible: page.trying && page.now.step === "failed" && page.now.fix === "retry"; semanticId: "ai-retry-setup"; height: Theme.controlH; text: "Try again"; onClicked: page.attempt(page.tried) }
            ObButton { visible: page.now.step === "works" || page.now.step === "paired"; semanticId: "ai-setup-done"; kind: "primary"; height: Theme.controlH; text: "Start"; onClicked: page.finished() }
        }
    }
    readonly property var found: page.now.step === "found" ? page.now.found : page.trying ? page.kept : null
    property var kept: null
    onFoundChanged: if (page.now.step === "found") page.kept = page.now.found
    function tryKey() { page.attempt({ provider: "anthropic", account: "", model: "claude-opus-5-6", effort: "medium" }); }
}
