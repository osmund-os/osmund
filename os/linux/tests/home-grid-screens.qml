import Quickshell
import Quickshell.Io
import QtQuick
import "home"
import "home/GridModel.js" as Rules

// Two screens' grids in one shell: what one saves the other keeps, and a smaller screen spoils nothing.
ShellRoot {
    id: root
    property var bad: []
    property bool done: false
    function is(what, got, want) { if (JSON.stringify(got) !== JSON.stringify(want)) root.bad.push(what + ": " + JSON.stringify(got) + ", not " + JSON.stringify(want)); }
    readonly property var apps: ["a", "b", "c", "d", "e", "f"].map(id => ({ id: id, name: id, glyph: "user" }))
    HomeGrid { id: left; form: "desktop"; screenName: "DP-1"; columns: 8; cellHeight: 100; width: 800; height: 600; apps: root.apps; usual: ["a", "b"] }
    HomeGrid { id: right; form: "desktop"; screenName: "DP-2"; columns: 8; cellHeight: 100; width: 800; height: 600; apps: root.apps; usual: ["a"]; dockMost: 3; usualDock: ["d"] }
    FileView { id: kept; path: HomeStore.configDir + "/home-grid.json"; printErrors: false; onLoaded: if (root.done) root.look(kept.text()) }
    function places(grid) { return grid.items.map(t => t.id + "@" + t.x + "," + t.y + " " + t.w + "x" + t.h).join(" "); }
    function own(doc, name) { return doc.desktop.screens[name].items.map(t => t.id + "@" + t.x + "," + t.y + " " + t.w + "x" + t.h).join(" "); }
    Timer {
        interval: 300
        running: true
        onTriggered: {
            root.is("ready", [left.ready, right.ready], [true, true]);
            left.addApp("c");
            right.addWidget("calendar");
            left.addApp("e");
            // A screen of one row: the calendar is cut down there, and only there
            right.height = 200;
            root.is("fitted", right.items.every(t => t.h === 1 && t.y === 0), true);
            right.saveSettings(Rules.find(right.items, "t2").key, { seen: true });
            right.addApp("f");
            right.height = 600;
            root.is("as it was", root.places(right).split(" f@")[0], "a@0,0 1x1 calendar@1,0 2x2");
            // The keyboard gets to the dock and back
            left.selected = "";
            right.select(0, 0);
            right.selected = "t1";
            right.select(0, 1);
            root.is("down to the dock", right.selected, "dock:d");
            right.select(0, -1);
            root.is("and up again", right.isThere(right.selected) && right.selected !== "dock:d", true);
            // Without a hand into a folder
            right.menu.show("t1", 0, 0);
            right.menu.choose("partners");
            root.is("partners", right.menu.rows.map(r => r.name), ["With f"]);
            right.menu.choose(right.menu.rows[0].id);
            root.is("a folder", right.items.filter(t => t.kind === "folder").map(t => t.apps), [["f", "a"]]);
            root.is("the folder is selected", right.tileNamed(right.selected).kind, "folder");
            after.start();
        }
    }
    Timer { id: after; interval: 500; onTriggered: { root.done = true; kept.reload(); } }
    // What the file holds
    function look(text) {
        const doc = JSON.parse(text);
        root.is("left is still there", root.own(doc, "DP-1"), "a@0,0 1x1 b@1,0 1x1 c@2,0 1x1 e@3,0 1x1");
        root.is("right too, at full size", root.own(doc, "DP-2").indexOf("calendar@1,0 2x2") >= 0, true);
        root.is("and its note", doc.desktop.screens["DP-2"].items.some(t => t.settings && t.settings.seen), true);
        console.log("home-grid screens " + (root.bad.length ? "FAIL\n  " + root.bad.join("\n  ") : "PASS"));
        Qt.quit();
    }
}
