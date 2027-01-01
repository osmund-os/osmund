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
    // A phone's home from before it filled the page: three rows at the bottom (the file is laid out by the script)
    HomeGrid { id: phone; form: "phone"; screenName: "osmund"; columns: 4; cellHeight: 112; width: 456; height: 800; lowRows: 3; lowWidget: "bigclock"; apps: root.apps; usual: ["a"] }
    // And one with dead patches: in the middle, and over the second place of its dock
    HomeGrid { id: patched; form: "desktop"; screenName: "DP-3@patch"; columns: 4; cellHeight: 100; width: 400; height: 604; dockInset: 0; dockMost: 4; usualDock: ["a", "b", "c", "d"]; apps: root.apps; usual: [{ kind: "widget", id: "calendar", page: 0, x: 1, y: 1, w: 2, h: 2 }, { kind: "app", id: "e", page: 0, x: 0, y: 0 }]; holes: root.holes }
    property var holes: [{ x: 120, y: 130, width: 20, height: 20 }, { x: 130, y: 560, width: 30, height: 30 }]
    FileView { id: kept; path: HomeStore.configDir + "/home-grid.json"; printErrors: false; onLoaded: if (root.done) root.look(kept.text()) }
    function places(grid) { return grid.items.map(t => t.id + "@" + t.x + "," + t.y + " " + t.w + "x" + t.h).join(" "); }
    function own(doc, name) { return doc.desktop.screens[name].items.map(t => t.id + "@" + t.x + "," + t.y + " " + t.w + "x" + t.h).join(" "); }
    Timer {
        interval: 300
        running: true
        onTriggered: {
            root.is("ready", [left.ready, right.ready], [true, true]);
            const dead = patched.blocked.concat([]);
            root.is("the cell under the patch", dead, [{ x: 1, y: 1 }]);
            root.is("nothing lies on it", patched.items.some(t => Rules.isBlocked(dead, t.x, t.y, t.w, t.h)), false);
            root.is("nothing is lost, and the dock has three places", [patched.items.length, patched.dock, patched.dockX(0), patched.dockX(1)], [3, ["a", "b", "c"], 0, 200]);
            root.is("nothing was saved for it", HomeStore.said.indexOf("@patch"), -1);
            root.holes = [];
            root.is("whole again", [root.places(patched), patched.dock], ["calendar@1,1 2x2 e@0,0 1x1", ["a", "b", "c", "d"]]);
            root.holes = [{ x: 120, y: 130, width: 20, height: 20 }];
            patched.addWidget("battery");
            root.is("a new one keeps clear too", [patched.items.some(t => Rules.isBlocked(patched.blocked, t.x, t.y, t.w, t.h)), HomeStore.said.indexOf("DP-3@patch") > 0], [false, true]);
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
            root.is("three rows stay at the bottom, under the clock", root.places(phone), "a@0,4 1x1 b@3,6 1x1 bigclock@0,0 4x3");
            phone.keep(Rules.settle(phone.items, "t1", 0, 1, 3, 1, 1, 4, 7));
            phone.load();
            root.is("and are only moved down once", root.places(phone), "a@1,3 1x1 b@3,6 1x1 bigclock@0,0 4x3");
            phone.trySize({ columns: 5, rows: 8 });
            phone.keepSize();
            phone.load();
            root.is("another size is kept", [phone.across, phone.rows, phone.items.length], [5, 8, 3]);
            phone.addScreen();
            root.is("a new screen", [phone.page, phone.pages], [1, 2]);
            phone.addWidget("battery");
            root.is("with something on it", [phone.page, phone.pages], [1, 2]);
            phone.screens.show();
            phone.screens.move(-1);
            root.is("it moves to the front", phone.items.find(t => t.id === "battery").page, 0);
            phone.screens.remove(false);
            root.is("it asks first", [phone.screens.asking, phone.items.length], [true, 4]);
            phone.screens.remove(true);
            root.is("then it goes", [phone.screens.count, phone.items.length], [1, 3]);
            phone.screens.close();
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
