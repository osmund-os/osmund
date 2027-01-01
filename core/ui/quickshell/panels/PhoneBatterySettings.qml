import Quickshell.Io
import QtQuick
import qs.controls
import qs.theme

// Settings, Battery. What used it, told by what can be measured: how long each app kept the processor busy. And
// for each app, whether it may go on out of sight. osmund-battery counts and keeps the choices, phone-apps freezes.
Column {
    id: page
    property var info: ({ present: false })
    property var used: ({ ok: false, rows: [] })
    property bool loaded: false
    property string note: ""
    property string picked: ""         // the app whose choice is open
    property bool all: false
    readonly property int few: 8
    readonly property var rows: page.used.rows.filter(r => r.app || r.seconds > 0)
    spacing: 10
    onVisibleChanged: { page.picked = ""; page.all = false; page.note = ""; if (page.visible) page.look(); }
    function look() { gauge.running = true; line.ask({ cmd: "use" }, page.heard); }
    function heard(r) {
        page.loaded = true;
        if (r.ok) { page.used = r; page.note = ""; } else page.note = r.error;
    }
    function choose(app, how) { line.ask({ cmd: "choose", app: app, how: how }, page.heard); }
    function span(s) { const m = Math.round(s / 60); return s < 60 ? s + " s" : m < 60 ? m + " min" : Math.floor(m / 60) + " h" + (m % 60 ? " " + m % 60 + " min" : ""); }
    // Tenths of a percent an hour
    function rate(n) { return Math.round(n / 10) + "% an hour"; }
    readonly property var ways: [{ id: "on", name: "Always on" }, { id: "normal", name: "Normal" }, { id: "frozen", name: "Always frozen" }]
    readonly property string drain: {
        const on = page.used.lit_rate, off = page.used.dark_rate, both = typeof on === "number" && typeof off === "number";
        return both ? "On battery it lost about " + page.rate(on) + " with the screen on, and " + page.rate(off) + " with it off."
            : typeof on === "number" ? "On battery with the screen on it lost about " + page.rate(on) + "."
            : typeof off === "number" ? "On battery with the screen off it lost about " + page.rate(off) + "." : "";
    }
    PhoneAsk { id: line; helper: "/usr/lib/osmund/battery-use" }
    Process {
        id: gauge
        command: ["/usr/lib/osmund/battery"]
        stdout: StdioCollector { id: gaugeOut }
        onExited: (code, status) => { try { page.info = JSON.parse(gaugeOut.text); } catch (e) {} }
    }

    component Head: Text { color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
    component Words: Text { width: page.width; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; wrapMode: Text.WordWrap }

    PhoneBattery { visible: page.info.present === true; width: page.width; info: page.info }
    Words { visible: page.drain !== ""; text: page.drain }
    Head { text: "What used the processor in the last day" }
    Words { visible: page.note !== ""; text: page.note }
    Words { visible: page.note === "" && page.rows.length === 0; text: page.loaded ? "Nothing has been counted yet. Look again in a while." : "One moment" }
    Repeater {
        model: page.all ? page.rows : page.rows.slice(0, page.few)
        delegate: Column {
            id: row
            required property var modelData
            readonly property bool open: page.picked === row.modelData.id
            readonly property string told: (row.modelData.seconds > 0 ? page.span(row.modelData.seconds) + (row.modelData.dark_seconds > 0 ? ", " + page.span(row.modelData.dark_seconds) + " with the screen off" : "") : "Nothing yet")
                + (row.modelData.choice === "on" ? " · Always on" : row.modelData.choice === "frozen" ? " · Always frozen" : "")
            width: page.width
            spacing: Theme.space2
            Item {
                width: row.width
                height: 64
                objectName: "battery-row-" + row.modelData.id
                Accessible.role: row.modelData.app ? Accessible.Button : Accessible.StaticText
                Accessible.name: row.modelData.name + ", " + row.modelData.share + "%, " + row.told
                Accessible.onPressAction: rowMa.flip()
                Rectangle { anchors.fill: parent; radius: Theme.radius; color: rowMa.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : "transparent" }
                Text { x: 4; y: 8; width: parent.width - 84; elide: Text.ElideRight; text: row.modelData.name; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold }
                Text { x: 4; y: 30; width: parent.width - 84; elide: Text.ElideRight; text: row.told; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
                Text { x: parent.width - width - 30; y: 8; text: row.modelData.share + "%"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text }
                Glyph { visible: row.modelData.app; anchors.right: parent.right; anchors.rightMargin: 4; y: 12; name: row.open ? "down" : "next"; size: 16; ink: Theme.c.muted }
                Rectangle { x: 4; y: 54; width: parent.width - 8; height: 4; radius: 2; color: Theme.c.border }
                Rectangle { x: 4; y: 54; width: Math.max(4, (parent.width - 8) * row.modelData.share / 100); height: 4; radius: 2; color: Theme.c.accent }
                MouseArea {
                    id: rowMa
                    anchors.fill: parent
                    enabled: row.modelData.app
                    function flip() { if (row.modelData.app) page.picked = row.open ? "" : row.modelData.id; }
                    onClicked: rowMa.flip()
                }
            }
            PhoneChoice { visible: row.open; width: row.width; name: "Out of sight"; options: page.ways; chosen: row.modelData.choice || "normal"; onPicked: id => page.choose(row.modelData.id, id) }
            Words {
                visible: row.open
                text: row.modelData.choice === "on" ? "It is never frozen, and uses the battery as it likes."
                    : row.modelData.choice === "frozen" ? "It stops a moment after you leave it or the screen goes off, even in the middle of music, a call or a download."
                    : "It stops when you leave it or the screen goes off. Sound, calls, downloads, a program in a terminal and T3 Code at work go on."
            }
        }
    }
    ObButton { semanticId: "battery-all"; visible: page.rows.length > page.few; width: page.width; kind: "secondary"; text: page.all ? "Show less" : "Show all " + page.rows.length; onClicked: page.all = !page.all }
    Words { text: "This is how long each one kept the processor busy, which can be measured. The screen, mobile data and Wi-Fi use the battery too, and nobody can say for which app. A frozen app uses no processor time at all, and can't tell you anything until you open it." }
}
