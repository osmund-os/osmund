import QtQuick
import qs.controls
import qs.theme
import "PhoneMenu.js" as Menu

// One app that can be installed: how big it is, how far it is, and what went wrong. Only the button starts anything.
Item {
    id: page
    property var getter: null          // PhoneGetter
    property string app: ""            // its id in get-apps
    property string name: ""
    property string words: ""          // the way to it in the menu
    signal openRequested(var known)
    signal homeRequested(var known)
    property bool sure: false
    readonly property var known: page.getter && page.getter.known[page.app] ? page.getter.known[page.app] : null
    readonly property var size: page.getter && page.getter.sizes[page.app] ? page.getter.sizes[page.app] : null
    readonly property var job: page.getter && page.getter.job && page.getter.job.id === page.app ? page.getter.job : null
    readonly property bool waiting: page.getter !== null && !page.job && page.getter.isBusy(page.app)
    readonly property bool busy: page.job !== null || page.waiting
    readonly property var wrong: page.getter && page.getter.ended[page.app] ? page.getter.ended[page.app] : null
    readonly property bool there: page.known !== null && page.known.in === true
    readonly property string how: page.known ? page.known.how : ""
    onAppChanged: { page.sure = false; if (page.app !== "" && page.getter) { page.getter.refresh(); page.getter.look(page.app); } }

    readonly property string from: ({ apt: "From Ubuntu", flatpak: "From Flathub", cli: "From npm, for your own account on this phone", web: "A web page with its own window and sign-in, in Firefox", own: "Came with the phone" })[page.how] || ""
    readonly property string sizeText: {
        if (page.how === "web" || page.how === "own") return "Takes almost no room";
        if (page.how === "cli") return "npm doesn't say how big it is. Most take 50 to 300 MB" + (page.getter && page.getter.isHere("node") ? "" : ". Node.js comes with it");
        if (!page.size) return "Looking up how big it is…";
        if (page.size.ok !== true) return "";
        return Menu.size(page.size.get) + " to download, " + Menu.size(page.size.use) + " on the phone" + (page.size.shared ? ". The first app from Flathub also brings up to 1 GB that others share" : "") + ". " + Menu.size(page.size.free) + " free";
    }
    readonly property string now: page.waiting ? "Waiting for the one before it" : !page.job ? "" : page.job.stopping ? "Stopping…" : page.job.what === "drop" ? "Removing…"
        : page.job.at === "start" ? "Getting ready…" : page.job.at === "install" ? "Putting it in place. This part can't be stopped" : "Downloading" + (page.job.part >= 0 ? ", " + Math.round(page.job.part * 100) + "%" : "…")

    Flickable {
        anchors.fill: parent
        contentHeight: col.height + Theme.space4 * 2
        clip: true
        Column {
            id: col
            x: 20
            width: parent.width - 40
            spacing: Theme.space3
            Text { width: parent.width; text: page.name; textFormat: Text.PlainText; wrapMode: Text.Wrap; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textDisplay; font.weight: Font.Bold }
            Text { visible: text !== ""; width: parent.width; wrapMode: Text.Wrap; text: page.from; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.text }
            Text { objectName: "get-size"; visible: text !== "" && !page.there; width: parent.width; wrapMode: Text.Wrap; text: page.sizeText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text }
            Text { visible: page.there && page.known.run !== "" && page.known.file === ""; width: parent.width; wrapMode: Text.Wrap; text: "Type " + (page.known ? page.known.run : "") + " in Terminal."; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text }

            // How far it is
            Column {
                visible: page.busy
                width: parent.width
                spacing: Theme.space2
                Text { objectName: "get-now"; width: parent.width; wrapMode: Text.Wrap; text: page.now; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold; Accessible.role: Accessible.StaticText; Accessible.name: text }
                Rectangle {
                    visible: page.job !== null && page.job.part >= 0
                    width: parent.width
                    height: 8
                    radius: Theme.radiusXs
                    color: Theme.c.border
                    Accessible.role: Accessible.ProgressBar
                    Accessible.name: page.now
                    Rectangle { width: Math.round(parent.width * (page.job && page.job.part > 0 ? Math.min(1, page.job.part) : 0)); height: 8; radius: Theme.radiusXs; color: Theme.c.accent }
                }
            }
            Rectangle {
                visible: !page.busy && (page.wrong !== null || (page.size !== null && page.size.ok === false && !page.there))
                width: parent.width
                height: whyText.height + 24
                radius: Theme.radius
                color: Theme.c.surface
                border.width: 1
                border.color: Theme.redText
                Text { id: whyText; objectName: "get-wrong"; x: 14; y: 12; width: parent.width - 28; wrapMode: Text.Wrap; textFormat: Text.PlainText; text: page.wrong ? page.wrong.why || "" : page.size && page.size.why ? page.size.why : ""; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; Accessible.role: Accessible.StaticText; Accessible.name: text }
            }

            ObButton { semanticId: "get-install"; visible: !page.there && !page.busy; width: parent.width; height: 54; kind: "primary"; text: page.wrong ? "Try again" : "Install"; onClicked: page.getter.get(page.app, page.name) }
            ObButton { semanticId: "get-stop"; visible: page.waiting || (page.job !== null && page.job.stop && !page.job.stopping); width: parent.width; height: 54; text: "Cancel"; onClicked: page.getter.stop(page.app) }
            ObButton { semanticId: "get-open"; visible: page.there && !page.busy; width: parent.width; height: 54; kind: "primary"; text: page.known && page.known.file === "" ? "Open Terminal" : "Open"; onClicked: page.openRequested(page.known) }
            ObButton { semanticId: "get-home"; visible: page.there && !page.busy && page.known.file !== ""; width: parent.width; height: 54; text: "Add to home"; onClicked: page.homeRequested(page.known) }
            ObButton { semanticId: "get-remove"; visible: page.there && !page.busy && !page.sure; width: parent.width; height: 54; text: "Remove"; onClicked: page.sure = true }
            Text { visible: page.sure && page.there && !page.busy; width: parent.width; wrapMode: Text.Wrap; text: page.how === "web" ? "You will be signed out, and what it kept on the phone goes." : "It can be installed again later."; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text }
            Row {
                visible: page.sure && page.there && !page.busy
                width: parent.width
                spacing: Theme.space2
                ObButton { semanticId: "get-keep"; width: Math.floor((parent.width - Theme.space2) / 2); height: 54; text: "Keep it"; onClicked: page.sure = false }
                ObButton { semanticId: "get-really"; width: Math.floor((parent.width - Theme.space2) / 2); height: 54; kind: "danger"; text: "Remove it"; onClicked: { page.sure = false; page.getter.drop(page.app, page.name); } }
            }
        }
    }
}
