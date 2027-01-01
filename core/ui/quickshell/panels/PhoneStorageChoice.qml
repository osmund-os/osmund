import QtQuick
import qs.controls
import qs.theme
import "AndroidWords.js" as Words

// Which files an Android app gets: its own storage, what was chosen, or all of the person's. It only shows and
// asks; the page that has it does the deed and says what changed.
Column {
    id: choice
    property string mode: "own"        // own | chosen | all
    property var shared: []            // { path, folder, write, from, exists }
    property bool allWrite: false
    property string app: "The app"
    property bool busy: false
    signal modePicked(string mode, bool write)
    signal itemChanged(string path, bool write)
    signal itemRemoved(string path)
    signal addRequested()
    spacing: Theme.space2

    Rectangle {
        width: parent.width
        height: rows.height
        radius: Theme.radiusLg
        color: Theme.c.surface
        border.width: Theme.phoneOsmund ? 1 : 0
        border.color: Theme.c.border
        Column {
            id: rows
            width: parent.width
            Repeater {
                model: [
                    { id: "own", name: "Its own storage", say: "A place of its own. It sees none of your files." },
                    { id: "chosen", name: "Chosen files and folders", say: "Its own storage, and only what you pick." },
                    { id: "all", name: "All my files", say: "Everything in your folders on this phone." }
                ]
                delegate: Item {
                    id: row
                    required property var modelData
                    required property int index
                    readonly property bool on: choice.mode === modelData.id
                    function pick() { if (!choice.busy && !row.on) choice.modePicked(row.modelData.id, false); }
                    objectName: "storage-" + modelData.id
                    Accessible.role: Accessible.RadioButton
                    Accessible.name: modelData.name + ", " + modelData.say
                    Accessible.checked: row.on
                    Accessible.onPressAction: row.pick()
                    width: rows.width
                    height: 72
                    Rectangle { anchors.fill: parent; anchors.margins: 4; radius: Theme.radius; color: rowMa.pressed ? Theme.alpha(Theme.c.accent, Theme.pressAlpha) : "transparent" }
                    Rectangle { visible: row.index > 0; x: 52; width: parent.width - x; height: 1; color: Theme.c.border }
                    Rectangle {
                        x: 16
                        anchors.verticalCenter: parent.verticalCenter
                        width: 22
                        height: 22
                        radius: 11
                        color: "transparent"
                        border.width: 2
                        border.color: row.on ? Theme.c.accent : Theme.c.muted
                        Rectangle { visible: row.on; anchors.centerIn: parent; width: 12; height: 12; radius: width / 2; color: Theme.c.accent }
                    }
                    Text { x: 52; y: 14; width: parent.width - 64; elide: Text.ElideRight; text: row.modelData.name; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold }
                    Text { x: 52; y: 38; width: parent.width - 64; elide: Text.ElideRight; text: row.modelData.say; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd }
                    MouseArea { id: rowMa; anchors.fill: parent; onClicked: row.pick() }
                }
            }
        }
    }

    // ---- What was chosen. An app's own file picker adds to this too, so it can be taken back here
    Repeater {
        model: choice.mode !== "all" ? choice.shared : []
        delegate: Rectangle {
            id: thing
            required property var modelData
            required property int index
            readonly property string name: Words.clean(Words.lastPart(modelData.path), 60)
            readonly property bool there: modelData.exists !== false
            width: choice.width
            height: 68
            radius: Theme.radius
            color: Theme.c.surface
            border.width: Theme.phoneOsmund ? 1 : 0
            border.color: Theme.c.border
            Glyph { x: 14; anchors.verticalCenter: parent.verticalCenter; name: thing.modelData.folder ? "folder" : "file"; size: Theme.iconLg; ink: Theme.c.fg }
            Text { x: 50; y: 12; width: parent.width - x - 172; elide: Text.ElideMiddle; text: thing.name; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text }
            Text { x: 50; y: 36; width: parent.width - x - 172; elide: Text.ElideRight; text: !thing.there ? "Not there any more" : thing.modelData.from === "picker" ? "Picked in the app" : "In " + Words.clean(Words.folderOf(thing.modelData.path), 40); textFormat: Text.PlainText; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
            ObButton {
                semanticId: "share-write-" + thing.index
                accessibleName: thing.name + (thing.modelData.write ? ", can change" : ", can read")
                anchors.right: parent.right
                anchors.rightMargin: 52
                anchors.verticalCenter: parent.verticalCenter
                width: 114
                height: Theme.controlH
                text: thing.modelData.write ? "Can change" : "Can read"
                onClicked: if (!choice.busy) choice.itemChanged(thing.modelData.path, !thing.modelData.write)
            }
            Item {
                objectName: "share-remove-" + thing.index
                Accessible.role: Accessible.Button
                Accessible.name: "Stop sharing " + thing.name
                Accessible.onPressAction: off.go()
                anchors.right: parent.right
                width: 52
                height: parent.height
                Glyph { anchors.centerIn: parent; name: "close"; size: Theme.icon; ink: Theme.c.fg }
                MouseArea { id: off; anchors.fill: parent; function go() { if (!choice.busy) choice.itemRemoved(thing.modelData.path); } onClicked: off.go() }
            }
        }
    }
    ObButton { visible: choice.mode === "chosen"; semanticId: "share-add"; width: parent.width; height: Theme.controlH; text: choice.shared.length > 0 ? "Add more" : "Choose files and folders"; onClicked: if (!choice.busy) choice.addRequested() }

    // ---- All of them
    PhoneNotice {
        visible: choice.mode === "all"
        kind: "careful"
        title: choice.app + (choice.allWrite ? " can see, change and delete your files" : " can see all your files")
        text: "With the internet on, it could also send them away. These stay hidden even so: hidden files, what other apps keep, keys and passwords, your messages and contacts, and call recordings."
    }
    PhoneSwitch { visible: choice.mode === "all"; objectName: "storage-write"; label: "Let it change and delete them"; checked: choice.allWrite; onToggled: if (!choice.busy) choice.modePicked("all", !choice.allWrite) }
}
