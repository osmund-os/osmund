// What the home grid's rules must do, told once and run three times: in node, in Quickshell and in OSmund Shell.
// check(G) gives back what went wrong, nothing when all is well.
function check(G) {
    const bad = [];
    function is(what, got, want) { const a = JSON.stringify(got), b = JSON.stringify(want); if (a !== b) bad.push(what + ": " + a + ", not " + b); }
    function app(key, id, page, x, y) { return { key: key, kind: "app", id: id, page: page, x: x, y: y, w: 1, h: 1 }; }
    function spots(items) { const out = []; for (let i = 0; i < items.length; i++) { const t = items[i]; out.push(t.key + "@" + t.page + "," + t.x + "," + t.y + " " + t.w + "x" + t.h); } return out.join(" "); }
    // No two tiles share a cell and none hangs over the edge
    function sound(what, items, columns, rows) {
        for (let i = 0; i < items.length; i++) {
            const t = items[i];
            if (!G.isFree(items, t.page, t.x, t.y, t.w, t.h, columns, rows, t.key)) bad.push(what + ": " + t.key + " overlaps or sticks out: " + spots(items));
        }
    }
    const home = [app("t1", "a", 0, 0, 0), app("t2", "b", 0, 1, 0), app("t3", "c", 0, 0, 1)];

    is("first free place", G.freePlace(home, 1, 1, 4, 3, 0, ""), { page: 0, x: 2, y: 0 });
    is("room for a large one", G.freePlace(home, 4, 2, 4, 3, 0, ""), { page: 1, x: 0, y: 0 });
    is("add", spots(G.add(home, { kind: "widget", id: "clock", w: 2, h: 2 }, 4, 3, 0)), "t1@0,0,0 1x1 t2@0,1,0 1x1 t3@0,0,1 1x1 t4@0,2,0 2x2");
    is("wider than the grid", G.add([], { kind: "widget", id: "x", w: 9, h: 1 }, 4, 3, 0)[0].w, 4);

    is("move to a free cell", spots(G.settle(home, "t1", 0, 3, 2, 1, 1, 4, 3)), "t1@0,3,2 1x1 t2@0,1,0 1x1 t3@0,0,1 1x1");
    is("what is in the way makes room", spots(G.settle(home, "t1", 0, 1, 0, 1, 1, 4, 3)), "t1@0,1,0 1x1 t2@0,0,0 1x1 t3@0,0,1 1x1");
    is("not over the edge", G.settle(home, "t1", 0, 4, 0, 1, 1, 4, 3), null);
    is("the list it got is left alone", spots(home), "t1@0,0,0 1x1 t2@0,1,0 1x1 t3@0,0,1 1x1");

    const big = G.resize(home, "t1", 4, 2, 4, 3);
    is("bigger pushes the others", spots(big), "t1@0,0,0 4x2 t2@0,0,2 1x1 t3@0,1,2 1x1");
    is("bigger at the right edge moves in", spots(G.resize([app("t1", "a", 0, 3, 2)], "t1", 2, 2, 4, 3)), "t1@0,2,1 2x2");
    is("sizes that fit three columns", G.sizesFor(3, 4).length, 3);

    is("only apps join", [G.canJoin(home, "t1", "t2"), G.canJoin(home, "t1", "t1"), G.canJoin([app("t1", "a", 0, 0, 0), { key: "t2", kind: "widget", id: "clock", page: 0, x: 1, y: 0, w: 1, h: 1 }], "t1", "t2")], [true, false, false]);
    const f = G.join(home, "t1", "t2", "Work");
    is("two make a folder", [f.length, f[0].kind, f[0].name, f[0].apps], [2, "folder", "Work", ["b", "a"]]);
    const f3 = G.join(f, "t3", "t2", "");
    is("a third goes in", [f3.length, f3[0].name, f3[0].apps], [1, "Work", ["b", "a", "c"]]);
    const o = G.takeOut(f, "t2", "a", 4, 3);
    is("one taken out ends the folder", [o.length, o[0].kind, o[0].id, o[0].apps === undefined, o[2].id], [3, "app", "b", true, "a"]);
    sound("taken out", o, 4, 3);

    is("steps", [spots(G.step(home, "t2", 1, 0, 4, 3)), G.step(home, "t2", 0, -1, 4, 3), G.step(home, "t1", -1, 0, 4, 3)], ["t1@0,0,0 1x1 t2@0,2,0 1x1 t3@0,0,1 1x1", null, null]);
    is("a step to the next page", spots(G.step([app("t1", "a", 0, 3, 1)], "t1", 1, 0, 4, 3)), "t1@1,0,1 1x1");
    is("an empty page closes", spots(G.remove([app("t1", "a", 0, 0, 0), app("t2", "b", 1, 2, 2)], "t1")), "t2@0,2,2 1x1");

    // From a file somebody else may have written
    const odd = G.tidy([null, 7, { kind: "app" }, { kind: "app", id: "a", page: 0, x: 0, y: 0 }, { kind: "app", id: "b", page: 0, x: 0, y: 0 }, { kind: "folder", apps: [] },
        { kind: "folder", apps: ["x", "x", 3] }, { kind: "hologram", id: "new", page: 0, x: 3, y: 0, w: 1, h: 1, spin: 4 }, { kind: "app", id: "far", page: -3, x: 1e9, y: "no", w: -1 }], 4, 3);
    is("what can be kept is", [odd.length, odd[1].kind, odd[1].spin, odd[3].apps], [5, "hologram", 4, ["x"]]);
    sound("tidied", odd, 4, 3);
    sound("fewer columns", G.tidy(big, 3, 4), 3, 4);
    is("not a list", G.tidy({ length: 3 }, 4, 3), []);

    // The phone's list from before there was a grid
    const old = JSON.stringify({ version: 1, items: [{ kind: "app", id: "dialer" }, { kind: "app", id: "firefox" }] });
    is("the old list", spots(G.read("", old, "phone", "", 4, 3)), "t1@0,0,0 1x1 t2@0,1,0 1x1");
    is("nothing saved", [G.read("", "{}", "phone", "", 4, 3), G.read("{", old, "desktop", "DP-1", 8, 5)], [null, null]);
    const one = G.write("", "phone", "", home);
    const two = G.write(one, "desktop", "DP-1", big);
    is("each form keeps its own", [spots(G.read(two, old, "phone", "", 4, 3)), spots(G.read(two, "", "desktop", "DP-1", 4, 3))], [spots(home), spots(big)]);
    is("a new screen starts like the last", spots(G.read(two, "", "desktop", "HDMI-1", 4, 3)), spots(big));
    is("saved empty stays empty", G.read(G.write(two, "phone", "", []), old, "phone", "", 4, 3), []);
    is("a newer file is left alone", G.write("{\"schema\":\"osmund.home-grid/v2\"}", "phone", "", home), null);

    // The dock
    is("into the dock", G.dockPut(["a", "b"], "c", 1, 4), ["a", "c", "b"]);
    is("moved along it", G.dockPut(["a", "b", "c"], "a", 2, 3), ["b", "c", "a"]);
    is("a full one takes no more", G.dockPut(["a", "b"], "c", 0, 2), null);
    is("out of it", G.dockTake(["a", "b"], "a"), ["b"]);
    const docked = G.write(two, "phone", "", home, ["a", "b"]);
    is("the dock is kept", [G.readDock(docked, "phone", ""), G.readDock(docked, "desktop", "DP-1"), spots(G.read(docked, "", "phone", "", 4, 3))], [["a", "b"], null, spots(home)]);
    is("and stays when only tiles change", G.readDock(G.write(docked, "phone", "", big), "phone", ""), ["a", "b"]);
    is("an odd one", G.readDock(JSON.stringify({ schema: G.SCHEMA, phone: { dock: [1, "a", "a", null, ""] } }), "phone", ""), ["a"]);

    // The phone's three styles are arranged each on its own, and start from the old list
    const ios = G.write(two, "phone", "ios", big, ["a"]);
    is("a style of its own", [spots(G.read(ios, "", "phone", "ios", 4, 3)), G.readDock(ios, "phone", "ios"), G.read(ios, "", "phone", "android", 5, 3), spots(G.read(ios, old, "phone", "android", 5, 3)), spots(G.read(ios, "", "phone", "", 4, 3))], [spots(big), ["a"], null, "t1@0,0,0 1x1 t2@0,1,0 1x1", spots(home)]);
    is("the old list's dock", [G.olderDock(old, 1), G.olderDock("{}", 4), spots(G.tidy(G.without(G.read("", old, "phone", "", 4, 3), ["dialer"]), 4, 3))], [["dialer"], null, "t2@0,1,0 1x1"]);
    is("damaged or not", [G.isDamaged(""), G.isDamaged("{"), G.isDamaged("[1]"), G.isDamaged("{}"), G.isDamaged(two), G.isDamaged("{\"schema\":\"osmund.home-grid/v9\"}")], [false, true, true, true, false, false]);
    is("from the bottom", spots(G.tidy(G.fromBottom([{ kind: "app", id: "a", page: 0, x: 1, y: -1 }], 3), 4, 3)), "t1@0,1,2 1x1");

    // Many random changes, never a tile over another and never one lost
    let list = [], seed = 7, made = 0;
    for (let n = 0; n < 300; n++) {
        seed = (seed * 1103 + 12345) % 65536;
        const pick = list.length ? list[seed % list.length].key : "";
        const how = Math.floor(seed / 8) % 5;
        let next = null;
        if (how === 0 || !pick) { next = G.add(list, { kind: "app", id: "app" + n, w: 1, h: 1 }, 4, 5, 0); if (next) made++; }
        else if (how === 1) { const s = G.SIZES[seed % 4]; next = G.resize(list, pick, s.w, s.h, 4, 5); }
        else if (how === 2) next = G.settle(list, pick, seed % 3, seed % 4, Math.floor(seed / 4) % 5, 1, 1, 4, 5);
        else if (how === 3) next = G.step(list, pick, seed % 2 ? 1 : -1, 0, 4, 5);
        else next = G.step(list, pick, 0, seed % 2 ? 1 : -1, 4, 5);
        if (next) list = next;
        sound("after change " + n, list, 4, 5);
        if (list.length !== made) bad.push("after change " + n + " there are " + list.length + " tiles, not " + made);
        if (bad.length > 5) return bad;
    }
    return bad;
}
