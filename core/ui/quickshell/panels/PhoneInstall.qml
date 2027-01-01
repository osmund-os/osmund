import Quickshell
import Quickshell.Io
import QtQuick
import qs.controls
import qs.panels
import qs.theme
import "AndroidWords.js" as Words

// An app file was tapped: what is in it, who signed it, what it wants, and which files it gets. Nothing is
// installed before "Install" is tapped. Once it works, leaving this page doesn't stop it.
Rectangle {
    id: page
    objectName: "phone-install"
    Accessible.role: Accessible.Pane
    Accessible.name: "Install an app"
    color: Theme.c.bg
    property var droid: null
    property var isHome: null          // function(id): is it on home
    signal closeRequested()
    signal openRequested(var app)
    signal homeRequested(string id)
    signal appRequested(string pkg)

    property string path: ""
    property string step: "look"       // look | ask | work | done | wrong
    property bool intro: false
    property var info: null            // the reply to "inspect"
    property string wrong: ""
    property int turn: 0               // answers about another file are late
    readonly property string name: page.info ? Words.nameOf(page.info) : Words.clean(Words.lastPart(page.path), 40)
    readonly property string appId: page.info ? "android." + page.info.package : ""
    readonly property var had: page.info ? page.info.installed || null : null
    readonly property bool otherMaker: page.had !== null && page.had.same_signer === false
    readonly property bool older: page.had !== null && page.info.version_code < page.had.version_code
    readonly property bool update: page.had !== null
    readonly property bool can: page.info !== null && page.info.fits !== false && !page.otherMaker && !page.older && page.droid !== null && page.droid.here
    readonly property var wants: page.info ? page.info.permissions || [] : []
    readonly property var warnings: page.info ? (page.info.warnings || []).slice(0, 4) : []

    // ---- What was chosen here, done once it is installed
    property bool internet: false
    property string mode: "own"
    property var shared: []
    property bool allWrite: false
    property var todo: []
    property var notDone: []
    property bool onHome: false

    property bool seenIntro: false
    FileView { id: introFile; path: Quickshell.env("HOME") + "/.config/osmund/android-intro"; printErrors: false; onLoaded: page.seenIntro = text().indexOf("seen") >= 0 }
    function endIntro() { page.intro = false; if (!page.seenIntro) { page.seenIntro = true; introFile.setText("seen\n"); } }

    function open(path) {
        page.turn += 1;
        page.path = path;
        page.info = null;
        page.wrong = "";
        page.internet = false;
        page.mode = "own";
        page.shared = [];
        page.allWrite = false;
        page.notDone = [];
        page.todo = [];
        page.onHome = false;
        page.job = "";
        page.step = "look";
        scroll.contentY = 0;
        page.intro = !page.seenIntro;
        if (Words.isMarked(path)) { page.fail("This file's name can't be read. Give it another name in Files, then tap it again."); return; }
        page.droid.look();
        page.droid.ask({ cmd: "inspect", path: path, turn: page.turn }, (r, asked) => {
            if (asked.turn !== page.turn) return;
            if (!r.ok) { page.fail(Words.wrong(r)); return; }
            page.info = r;
            page.step = "ask";
        });
    }
    function fail(words) { page.wrong = words; page.step = "wrong"; }
    function goBack() {
        if (picker.goBack()) return true;
        if (page.intro) { page.endIntro(); return true; }
        return false;
    }
    // Leaves the page. What is under way carries on
    function leave() { picker.want = null; page.closeRequested(); }

    // ---- Installing
    property string job: ""
    property bool starting: false
    readonly property var now: page.droid && page.job !== "" ? page.droid.jobs.find(j => j.id === page.job) || null : null
    readonly property real part: page.now ? Math.max(0, Math.min(100, Number(page.now.percent) || 0)) / 100 : 0
    readonly property bool lost: page.droid !== null && page.droid.lost && page.step === "work" && page.todo.length === 0
    onNowChanged: page.follow()
    onLostChanged: if (page.lost) page.fail("The installer stopped part way. Nothing else on the phone was changed. Try again.")
    function install() {
        if (!page.can || page.starting || page.step !== "ask") return;
        page.starting = true;
        page.step = "work";
        page.jobSeen = false;
        scroll.contentY = 0;
        page.droid.ask({ cmd: page.update ? "update" : "install", path: page.path, turn: page.turn }, (r, asked) => {
            page.starting = false;
            if (asked.turn !== page.turn) return;
            if (!r.ok) { page.fail(Words.wrong(r)); return; }
            page.job = r.job;
            gone.restart();
        });
    }
    property bool jobSeen: false
    function follow() {
        if (page.step !== "work" || page.job === "") return;
        if (!page.now) { if (page.jobSeen) gone.restart(); return; }
        page.jobSeen = true;
        gone.stop();
        if (page.now.state === "failed") page.fail(Words.wrong(page.now));
        else if (page.now.state === "done" && page.todo.length === 0) page.settle();
    }
    // A job nobody knows of any more: the helper began afresh. Is the app there?
    Timer {
        id: gone
        interval: 4000
        onTriggered: {
            if (page.step !== "work" || page.now) return;
            page.droid.ask({ cmd: "app", package: page.info.package, turn: page.turn }, (r, asked) => {
                if (asked.turn !== page.turn || page.step !== "work" || page.now) return;
                if (r.ok && r.app.version_code === page.info.version_code) page.settle();
                else page.fail("The installer stopped part way. Nothing else on the phone was changed. Try again.");
            });
        }
    }
    // What was chosen on this page, one thing after the other
    function settle() {
        const pkg = page.info.package, list = [];
        if (!page.update) {
            if (page.internet) list.push({ cmd: "permission-set", package: pkg, id: "network", state: "on" });
            if (page.mode === "all") list.push({ cmd: "storage-set", package: pkg, mode: "all", write: page.allWrite });
            if (page.mode === "chosen") for (const s of page.shared) list.push({ cmd: "storage-share", package: pkg, path: s.path, write: s.write });
        }
        page.todo = list;
        page.nextToDo();
    }
    function nextToDo() {
        if (page.todo.length === 0) { page.onHome = page.isHome ? page.isHome(page.appId) : false; page.step = "done"; return; }
        page.droid.ask(Object.assign({ turn: page.turn }, page.todo[0]), (r, asked) => {
            if (asked.turn !== page.turn) return;
            if (!r.ok) page.notDone = page.notDone.concat([(asked.id === "network" ? "The internet is still off. " : asked.path ? "“" + Words.clean(Words.lastPart(asked.path), 40) + "” is not shared. " : "Your files are not shared. ") + Words.wrong(r)]);
            page.todo = page.todo.slice(1);
            page.nextToDo();
        });
    }

    // ================ What it looks like
    Item {
        id: head
        width: parent.width
        height: 64
        Text { x: 20; anchors.verticalCenter: parent.verticalCenter; text: page.intro ? "Android apps" : page.step === "done" ? "Installed" : page.update ? "Update an app" : "Install an app"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textXl; font.weight: Theme.phoneAndroid ? Font.Medium : Font.Bold }
        ObButton { semanticId: "install-close"; anchors.right: parent.right; anchors.rightMargin: Theme.space3; y: Theme.space2; height: Theme.controlH; kind: "ghost"; text: page.step === "ask" || page.step === "look" ? "Cancel" : "Close"; onClicked: page.leave() }
    }

    Flickable {
        id: scroll
        y: head.height
        width: parent.width
        height: parent.height - y - foot.height
        contentHeight: all.height + Theme.space5
        clip: true
        Column {
            id: all
            x: Theme.space4
            width: parent.width - 2 * x
            spacing: Theme.space3

            // ---- The first time
            Column {
                visible: page.intro
                width: parent.width
                spacing: Theme.space4
                Glyph { anchors.horizontalCenter: parent.horizontalCenter; name: "shield"; size: 88; stroke: 1.2; ink: Theme.c.accent }
                Text { width: parent.width; horizontalAlignment: Text.AlignHCenter; wrapMode: Text.WordWrap; text: "Each app stays in its own box"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textXl; font.weight: Font.DemiBold }
                Repeater {
                    model: [
                        { icon: "folder", say: "It gets storage of its own. It sees your files only if you say so." },
                        { icon: "globe", say: "The internet, camera, microphone and location are off until you allow them." },
                        { icon: "phone", say: "It can't make calls, send texts or read your messages." },
                        { icon: "settings", say: "You can change your mind at any time in Settings, Apps." },
                        { icon: "info", say: "The box is strong, not perfect. Only install apps you have a reason to trust." }
                    ]
                    delegate: Item {
                        required property var modelData
                        width: parent.width
                        height: Math.max(40, line.height)
                        Glyph { y: 4; name: modelData.icon; size: 26; ink: Theme.c.fg }
                        Text { id: line; x: 44; width: parent.width - x; anchors.verticalCenter: parent.verticalCenter; wrapMode: Text.WordWrap; text: modelData.say; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text }
                    }
                }
            }

            // ---- Which app
            Item {
                visible: !page.intro
                width: parent.width
                height: Math.max(80, who.height)
                PhoneAndroidIcon { y: 4; size: 72; name: page.name; icon: page.info ? page.info.icon || "" : "" }
                Column {
                    id: who
                    x: 88
                    width: parent.width - x
                    anchors.verticalCenter: parent.verticalCenter
                    spacing: 2
                    Text { objectName: "install-name"; width: parent.width; text: page.name; textFormat: Text.PlainText; wrapMode: Text.Wrap; maximumLineCount: 2; elide: Text.ElideRight; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textXl; font.weight: Font.DemiBold }
                    Text { visible: page.info !== null; width: parent.width; elide: Text.ElideRight; text: page.info ? "Version " + Words.clean(page.info.version, 24) + ", " + Words.size(page.info.size) : ""; textFormat: Text.PlainText; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd }
                    Text { visible: page.info !== null; width: parent.width; elide: Text.ElideMiddle; text: page.info ? Words.clean(page.info.package, 120) : ""; textFormat: Text.PlainText; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
                }
            }
            Text { visible: !page.intro && page.step === "look"; width: parent.width; text: "Looking at the file…"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.text }
            PhoneNotice { visible: !page.intro && page.step === "wrong"; objectName: "install-wrong"; kind: "stop"; title: page.info ? "It was not installed" : "This file can't be installed"; text: page.wrong }

            // ---- What to know first
            PhoneNotice { visible: !page.intro && page.step !== "done" && page.droid !== null && !page.droid.here && page.droid.system !== ""; objectName: "install-no-android"; kind: "careful"; title: Words.MISSING; text: page.droid && page.droid.systemText !== "" ? page.droid.systemText : Words.NEEDED }
            Column {
                visible: !page.intro && page.step === "ask"
                width: parent.width
                spacing: Theme.space3
                PhoneNotice { visible: page.otherMaker; objectName: "install-other-maker"; kind: "stop"; title: "This is not from the same maker"; text: "You have an app with this name, signed by someone else. This file may be a fake that is after what the app keeps. It can't be installed over the one you have." }
                PhoneNotice { visible: page.info !== null && page.info.fits === false; kind: "stop"; title: "It won't run on this phone"; text: page.info ? Words.clean(page.info.why_not, 240) || "It was made for another kind of phone." : "" }
                PhoneNotice { visible: page.older && !page.otherMaker; kind: "stop"; title: "You have a newer one"; text: page.had ? "Version " + Words.clean(page.had.version, 24) + " is on this phone. An older one could bring back faults that were put right." : "" }
                PhoneNotice { visible: page.info !== null && page.info.needs_google === "probably"; kind: "careful"; title: "It will probably not work"; text: "It looks made for phones with Google's services, which this phone doesn't have." }
                PhoneNotice { visible: page.info !== null && page.info.needs_google === "some"; kind: "careful"; title: "Parts of it may not work"; text: "It uses some of Google's services, such as maps or notifications, which this phone doesn't have." }
                Repeater { model: page.warnings; delegate: PhoneNotice { required property var modelData; kind: "careful"; text: Words.clean(modelData, 240) } }

                // ---- Who signed it
                Text { text: "Who made it"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
                PhoneNotice {
                    readonly property string maker: page.info ? Words.signerName(page.info.signer) : ""
                    title: maker === "" ? "It doesn't say" : "It says “" + maker + "”"
                    text: (page.update && !page.otherMaker ? "The same maker as the app you have." : page.otherMaker ? "The app you have is signed by someone else." : "Anyone can write any name here. Check where you got the file.") + (page.info && Words.fingerprint(page.info.signer) !== "" ? "\nFingerprint " + Words.fingerprint(page.info.signer) : "")
                }

                // ---- What it wants
                Text { text: "What it can ask for"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
                Text { visible: page.wants.length === 0; width: parent.width; wrapMode: Text.WordWrap; text: "Nothing that needs your say."; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text }
                Repeater {
                    model: page.wants
                    delegate: Item {
                        id: want
                        required property var modelData
                        readonly property var say: Words.ask(modelData.id)
                        width: all.width
                        height: meaning.y + meaning.height + Theme.space1
                        Glyph { x: 4; y: 2; name: want.say.icon; size: Theme.iconLg; ink: Theme.c.fg }
                        Text { x: 44; width: parent.width - x; elide: Text.ElideRight; text: want.say.name; textFormat: Text.PlainText; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.text; font.weight: Font.DemiBold }
                        Text { id: meaning; x: 44; y: 22; width: parent.width - x; wrapMode: Text.WordWrap; text: want.say.means; textFormat: Text.PlainText; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd }
                    }
                }
                Text { visible: page.wants.length > 0; width: parent.width; wrapMode: Text.WordWrap; text: page.update ? "What you allowed before stays as it was." : "It gets none of these by installing. You are asked when it first wants one."; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd }
                PhoneSwitch { visible: !page.update && page.wants.some(p => p.id === "network"); objectName: "install-internet"; label: "Let it use the internet"; checked: page.internet; onToggled: page.internet = !page.internet }

                // ---- Files
                Text { visible: !page.update; text: "Which files it gets"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm; font.weight: Font.DemiBold }
                PhoneStorageChoice {
                    visible: !page.update
                    width: parent.width
                    app: page.name
                    mode: page.mode
                    shared: page.mode === "chosen" ? page.shared : []
                    allWrite: page.allWrite
                    onModePicked: (mode, write) => { page.mode = mode; page.allWrite = write; }
                    onItemChanged: (path, write) => page.shared = page.shared.map(s => s.path === path ? Object.assign({}, s, { write: write }) : s)
                    onItemRemoved: path => page.shared = page.shared.filter(s => s.path !== path)
                    onAddRequested: picker.want = ({ title: "Choose what to share", many: true, folders: true })
                }
            }

            // ---- Under way
            Column {
                visible: !page.intro && page.step === "work"
                width: parent.width
                spacing: Theme.space3
                Text { objectName: "install-working"; width: parent.width; text: page.todo.length > 0 ? "Setting up what you chose" : page.now && page.now.message ? Words.clean(page.now.message, 80) : page.update ? "Updating" : "Installing"; textFormat: Text.PlainText; elide: Text.ElideRight; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textLg }
                Rectangle {
                    id: track
                    width: parent.width
                    height: 8
                    radius: Theme.radiusXs
                    color: Theme.c.border
                    Accessible.role: Accessible.ProgressBar
                    Accessible.name: Math.round(page.part * 100) + " per cent"
                    Rectangle { width: Math.max(8, Math.round(track.width * (page.todo.length > 0 ? 1 : page.part))); height: 8; radius: Theme.radiusXs; color: Theme.c.accent }
                }
                Text { width: parent.width; wrapMode: Text.WordWrap; text: "You can leave this page. It carries on, and you are told when it is done."; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textMd }
            }

            // ---- There it is
            Column {
                visible: !page.intro && page.step === "done"
                width: parent.width
                spacing: Theme.space3
                PhoneNotice { objectName: "install-done"; title: page.update ? "It is up to date" : "It is ready"; text: page.update ? "" : (page.mode === "own" ? "It has its own storage and sees none of your files." : page.mode === "all" ? "It can see your files." : page.shared.length === 1 ? "It can see the 1 thing you chose." : "It can see the " + page.shared.length + " things you chose.") + (page.internet ? " The internet is on." : " The internet is off.") }
                Repeater { model: page.notDone; delegate: PhoneNotice { required property var modelData; kind: "careful"; text: modelData } }
            }
        }
    }

    // ---- What to do next, always under the thumb
    Rectangle {
        id: foot
        anchors.bottom: parent.bottom
        width: parent.width
        height: 80
        color: Theme.c.bg
        Rectangle { width: parent.width; height: 1; color: Theme.c.border }
        readonly property real half: Math.floor((width - 2 * Theme.space4 - Theme.space2) / 2)
        ObButton { visible: page.intro; semanticId: "install-intro-ok"; x: Theme.space4; y: 14; width: parent.width - 2 * x; height: 52; kind: "primary"; text: "Carry on"; onClicked: page.endIntro() }
        ObButton { visible: !page.intro && page.step === "ask" && page.can; semanticId: "install-go"; x: Theme.space4; y: 14; width: parent.width - 2 * x; height: 52; kind: "primary"; text: !page.update ? "Install" : page.had.version_code === page.info.version_code ? "Install it again" : "Update"; onClicked: page.install() }
        ObButton { visible: !page.intro && page.step === "ask" && !page.can && page.had !== null; semanticId: "install-see-old"; x: Theme.space4; y: 14; width: parent.width - 2 * x; height: 52; text: "See the app you have"; onClicked: page.appRequested(page.info.package) }
        ObButton { visible: !page.intro && page.step === "wrong" && page.info !== null; semanticId: "install-again"; x: Theme.space4; y: 14; width: parent.width - 2 * x; height: 52; text: "Try again"; onClicked: page.open(page.path) }
        ObButton { visible: !page.intro && page.step === "done"; semanticId: "install-open"; x: Theme.space4; y: 14; width: foot.half; height: 52; kind: "primary"; text: "Open"; onClicked: page.openRequested({ id: page.appId, name: page.name, icon: page.info.icon || "", package: page.info.package }) }
        ObButton { visible: !page.intro && page.step === "done"; semanticId: "install-home"; x: Theme.space4 + foot.half + Theme.space2; y: 14; width: foot.half; height: 52; enabled_: !page.onHome; text: page.onHome ? "On home" : "Add to home"; onClicked: { page.homeRequested(page.appId); page.onHome = page.isHome ? page.isHome(page.appId) : true; } }
    }

    PhonePickFiles {
        id: picker
        anchors.fill: parent
        note: page.name + " gets only what you choose. Tap a file, or hold a folder, to choose it."
        onClosed: picker.want = null
        onChosen: (paths, folders) => {
            picker.want = null;
            const had = page.shared.map(s => s.path);
            page.shared = page.shared.concat(paths.filter(p => had.indexOf(p) < 0 && !Words.isMarked(p)).map(p => ({ path: p, folder: folders.indexOf(p) >= 0, write: false, from: "person", exists: true })));
        }
    }
}
