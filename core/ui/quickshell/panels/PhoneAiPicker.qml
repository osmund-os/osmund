import QtQuick
import qs.controls
import qs.theme

// Who answers: each account with what is left of it, its models, and how hard it thinks. A model that runs on a
// computer of yours says so.
Item {
    id: pick
    objectName: "ai-picker"
    Accessible.role: Accessible.Pane
    Accessible.name: "Choose a model"
    property var list: []
    property var way: ({ provider: "", account: "", model: "", effort: "" })
    property bool remote: false
    property string title: "Who answers"
    property string opened: ""         // the account whose models are listed
    signal picked(var way)
    signal fix(string what, string account)
    signal more()
    signal closeRequested()
    readonly property var current: pick.list.find(w => w.provider === pick.way.provider && w.account === pick.way.account) || null
    onVisibleChanged: if (visible) pick.opened = pick.current ? pick.current.id : ""
    onCurrentChanged: if (pick.opened === "" && pick.current) pick.opened = pick.current.id
    function choose(w, model, effort) {
        const efforts = (w.models.find(m => m.id === model) || {}).efforts || w.efforts.map(e => e.id);
        const e = effort || pick.way.effort || "medium";
        pick.picked({ provider: w.provider, account: w.account, model: model, effort: efforts.indexOf(e) >= 0 ? e : efforts.length > 0 ? "medium" : "" });
    }
    function again(t) { return t ? Qt.formatDateTime(new Date(t * 1000), "ddd HH:mm") : ""; }

    Rectangle { anchors.fill: parent; color: Theme.c.bg }
    PhoneAiHead { id: bar; title: pick.title; onBack: pick.closeRequested() }
    Flickable {
        y: bar.height
        width: parent.width
        height: parent.height - y
        contentHeight: all.height + 24
        clip: true
        Column {
            id: all
            x: Theme.space4
            width: parent.width - 2 * Theme.space4
            spacing: Theme.space2
            Repeater {
                model: pick.list
                delegate: Rectangle {
                    id: one
                    required property var modelData
                    readonly property bool unfolded: pick.opened === modelData.id
                    readonly property bool chosen: pick.current !== null && pick.current.id === modelData.id
                    width: all.width
                    height: inside.height
                    radius: Theme.radiusLg
                    color: Theme.c.surface
                    border.width: one.chosen ? 2 : 1
                    border.color: one.chosen ? Theme.focusRing : Theme.c.border
                    clip: true
                    Column {
                        id: inside
                        width: parent.width
                        Item {
                            width: parent.width
                            height: bar2.visible ? 86 : 66
                            objectName: "ai-way-" + one.modelData.id
                            Accessible.role: Accessible.Button
                            Accessible.name: one.modelData.label + ", " + one.modelData.why
                            Accessible.onPressAction: pick.opened = one.unfolded ? "" : one.modelData.id
                            Rectangle { anchors.fill: parent; color: wayMa.pressed ? Theme.alpha(Theme.c.accent, Theme.selectedAlpha) : "transparent" }
                            Glyph { x: 16; y: 21; name: one.modelData.local || (pick.remote && one.modelData.provider === "") ? "computer" : one.modelData.provider === "anthropic" ? "spark" : "user"; size: Theme.iconLg; ink: one.modelData.ready ? Theme.c.fg : Theme.c.muted }
                            Text { x: 54; y: 13; width: parent.width - 54 - (local.visible ? local.width + 56 : 48); elide: Text.ElideRight; text: one.modelData.label; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold }
                            Text { x: 54; y: 36; width: parent.width - 100; elide: Text.ElideRight; text: one.modelData.why; textFormat: Text.PlainText; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
                            Rectangle {
                                id: local
                                visible: one.modelData.local
                                anchors.right: parent.right
                                anchors.rightMargin: 46
                                y: 12
                                width: localText.implicitWidth + 18
                                height: 24
                                radius: 12
                                color: Theme.alpha(Theme.c.green, 0.2)
                                Text { id: localText; anchors.centerIn: parent; text: "Local"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textXs; font.weight: Font.DemiBold }
                            }
                            Glyph { anchors.right: parent.right; anchors.rightMargin: 14; y: 22; name: one.unfolded ? "upward" : "down"; size: Theme.icon; ink: Theme.c.muted }
                            // How much of the plan is used, when the service says so
                            Item {
                                id: bar2
                                visible: one.modelData.used !== null && one.modelData.used !== undefined
                                x: 54
                                y: 61
                                width: parent.width - 70
                                height: 16
                                readonly property real used: bar2.visible ? one.modelData.used : 0
                                Rectangle { y: 5; width: 120; height: 6; radius: 3; color: Theme.c.border }
                                Rectangle { y: 5; width: Math.round(120 * Math.min(100, bar2.used) / 100); height: 6; radius: 3; color: bar2.used >= 90 ? Theme.c.red : bar2.used >= 75 ? Theme.c.yellow : Theme.c.accent }
                                Text { x: 130; width: parent.width - 130; elide: Text.ElideRight; text: Math.round(bar2.used) + "% used" + (one.modelData.again ? ", starts again " + pick.again(one.modelData.again) : ""); color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textXs }
                            }
                            MouseArea { id: wayMa; anchors.fill: parent; onClicked: pick.opened = one.unfolded ? "" : one.modelData.id }
                        }
                        ObButton {
                            visible: one.unfolded && one.modelData.fix !== ""
                            semanticId: "ai-way-fix"
                            x: 16
                            height: Theme.controlH
                            kind: "primary"
                            text: one.modelData.fix === "login" ? "Sign in" : "Add a key"
                            onClicked: pick.fix(one.modelData.fix, one.modelData.account)
                        }
                        Item { visible: one.unfolded && one.modelData.fix !== ""; width: 1; height: 12 }
                        Repeater {
                            model: one.unfolded && one.modelData.fix === "" ? one.modelData.models : []
                            delegate: Item {
                                id: m
                                required property var modelData
                                readonly property bool on: one.chosen && pick.way.model === modelData.id
                                width: inside.width
                                height: 54
                                objectName: "ai-model-" + modelData.id
                                Accessible.role: Accessible.RadioButton
                                Accessible.name: modelData.label + (modelData.note ? ", " + modelData.note : "")
                                Accessible.checked: m.on
                                Accessible.onPressAction: if (one.modelData.ready) pick.choose(one.modelData, m.modelData.id, "")
                                opacity: one.modelData.ready ? 1 : Theme.disabledOpacity
                                Rectangle { anchors.fill: parent; color: mMa.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : m.on ? Theme.alpha(Theme.c.accent, Theme.selectedAlpha) : "transparent" }
                                Text { x: 54; y: m.modelData.note ? 8 : 17; width: parent.width - 104; elide: Text.ElideRight; text: m.modelData.label; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text }
                                Text { visible: !!m.modelData.note; x: 54; y: 29; width: parent.width - 104; elide: Text.ElideRight; text: m.modelData.note || ""; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
                                Glyph { visible: m.on; anchors.right: parent.right; anchors.rightMargin: 16; anchors.verticalCenter: parent.verticalCenter; name: "check"; size: Theme.iconLg }
                                MouseArea { id: mMa; anchors.fill: parent; enabled: one.modelData.ready; onClicked: pick.choose(one.modelData, m.modelData.id, "") }
                            }
                        }
                        // How hard it thinks
                        Column {
                            visible: one.unfolded && one.chosen && one.modelData.efforts.length > 0
                            x: 16
                            width: parent.width - 32
                            topPadding: 10
                            bottomPadding: 14
                            spacing: 8
                            Text { text: "How hard it thinks"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
                            PhoneChoice { width: parent.width; name: "Effort"; options: one.modelData.efforts; chosen: pick.way.effort; onPicked: id => pick.choose(one.modelData, pick.way.model, id) }
                        }
                    }
                }
            }
            ObButton { visible: !pick.remote; semanticId: "ai-more-ways"; width: parent.width; height: Theme.controlH; text: "Add another"; onClicked: pick.more() }
            Text {
                width: parent.width
                topPadding: 6
                wrapMode: Text.WordWrap
                text: pick.remote ? "These are the accounts and models of your computer. Its plans are used there, and no sign-in comes to this phone."
                    : "A change counts from your next message. What was said before goes along to the new model."
                color: Theme.c.muted
                font.family: Theme.font
                font.pixelSize: Theme.textSm
            }
        }
    }
}
