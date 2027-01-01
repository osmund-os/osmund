// What the home grid's rules must do, told once and run three times: in node, in Quickshell and in OSmund Shell.
// check(G) gives back what went wrong, nothing when all is well.
function check(G) {
    const bad = [];
    function is(what, got, want) { const a = JSON.stringify(got), b = JSON.stringify(want); if (a !== b) bad.push(what + ": " + a + ", not " + b); }
    function app(key, id, page, x, y) { return { key: key, kind: "app", id: id, page: page, x: x, y: y, w: 1, h: 1 }; }
    function three0() { return [app("t1", "a", 0, 0, 0), app("t2", "b", 1, 0, 0), app("t3", "c", 2, 0, 0)]; }
    function spots(items) { const out = []; for (let i = 0; i < items.length; i++) { const t = items[i]; out.push(t.key + "@" + t.page + "," + t.x + "," + t.y + " " + t.w + "x" + t.h); } return out.join(" "); }
    // No two tiles share a cell and none hangs over the edge
    function sound(what, items, columns, rows) {
        const taken = {};
        for (let i = 0; i < items.length; i++) {
            const t = items[i];
            let ok = t.page >= 0 && t.x >= 0 && t.y >= 0 && t.x + t.w <= columns && t.y + t.h <= rows;
            for (let x = t.x; x < t.x + t.w; x++) for (let y = t.y; y < t.y + t.h; y++) {
                const cell = t.page + "," + x + "," + y;
                if (taken[cell]) ok = false;
                taken[cell] = true;
            }
            if (!ok) bad.push(what + ": " + t.key + " overlaps or sticks out: " + spots(items));
        }
    }
    sound("one over another is noticed", [{ key: "x", page: 0, x: 0, y: 0, w: 2, h: 1 }, { key: "y", page: 0, x: 1, y: 0, w: 1, h: 1 }], 4, 3);
    is("the check itself", bad.length, 1);
    bad.length = 0;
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

    // A kind from a newer version has its own way to say what it is; the same app has one tile
    const later = G.tidy([{ kind: "hologram", spin: 4, page: 0, x: 1, y: 0 }, app("t1", "a", 0, 0, 0), app("t2", "a", 0, 2, 0), { kind: "widget" }], 4, 3);
    is("kept without an id, and no app twice", [later.length, later[0].kind, later[0].spin, later[1].id], [2, "hologram", 4, "a"]);

    // A smaller screen shows a fitted copy, and what was arranged is still saved
    const wide = [{ key: "t1", kind: "widget", id: "calendar", page: 0, x: 5, y: 1, w: 2, h: 2 }, app("t2", "a", 0, 7, 0), app("t3", "b", 1, 0, 0), app("t4", "c", 1, 1, 0)];
    const saved = G.clean(wide), low = G.fit(saved, 4, 1);
    is("fitted", [G.find(low, "t1").h, spots(saved)], [1, spots(wide)]);
    sound("fitted", low, 4, 1);
    is("nothing moved", spots(G.carry(saved, low, low)), spots(wide));
    const noted = G.copyAll(low); G.find(noted, "t1").settings = { a: 1 };
    const kept = G.carry(saved, low, noted);
    is("a note is no move", [spots(kept), G.find(kept, "t1").settings], [spots(wide), { a: 1 }]);
    is("nor is taking one away", spots(G.carry(saved, low, G.remove(low, "t4"))), spots(wide.slice(0, 3)));
    is("nor is a new one", G.carry(saved, low, G.add(low, { kind: "app", id: "n", w: 1, h: 1 }, 4, 1, 0)).length, 5);
    const pushed = G.step(low, "t3", 1, 0, 4, 1);
    is("a move is", spots(G.carry(saved, low, pushed)), spots(pushed));
    is("and back on the large one", spots(G.fit(G.carry(saved, low, noted), 8, 4)), spots(wide));
    // Only to another page, in the same cell: that is a move as well
    const pair = [app("t1", "a", 0, 0, 0), app("t2", "b", 1, 1, 0)];
    is("to the page before, same cell", spots(G.carry(pair, pair, G.settle(pair, "t2", 0, 1, 0, 1, 1, 4, 3))), "t1@0,0,0 1x1 t2@0,1,0 1x1");
    const both = [app("t1", "a", 0, 0, 0), app("t2", "b", 1, 0, 0)];
    is("two pages swapped", spots(G.carry(both, both, [app("t1", "a", 1, 0, 0), app("t2", "b", 0, 0, 0)])), "t1@1,0,0 1x1 t2@0,0,0 1x1");
    is("a page that closes is no move", spots(G.carry(three0(), three0(), G.remove(three0(), "t2"))), "t1@0,0,0 1x1 t3@2,0,0 1x1");
    // More than there is room for: what doesn't show is neither lost nor taken for something new
    const crowd = G.clean(Array.from({ length: 22 }, (_, n) => app("t" + (n + 1), "app" + (n + 1), 0, n % 8, Math.floor(n / 8))));
    const few = G.fit(crowd, 1, 1);
    is("twenty pages of one", few.length, 20);
    const swapped = G.rekey(crowd, few, G.add(G.remove(few, "t3"), { kind: "app", id: "new", w: 1, h: 1 }, 1, 1, 0));
    const left = G.carry(crowd, few, swapped).map(t => t.id);
    is("a new one takes nobody's place", [left.length, left.indexOf("app21") >= 0, left.indexOf("app22") >= 0, left.indexOf("new") >= 0, left.indexOf("app3")], [22, true, true, true, -1]);
    const crowd2 = G.clean(Array.from({ length: 42 }, (_, n) => app("t" + (n + 1), "app" + (n + 1), 0, n % 8, Math.floor(n / 8))));
    const few2 = G.fit(crowd2, 2, 1), turned = G.carry(crowd2, few2, G.settle(few2, "t1", 0, 1, 0, 1, 1, 2, 1)).map(t => t.id);
    is("and a move keeps those that don't show", [few2.length, turned.length, turned.indexOf("app41") >= 0, turned.indexOf("app42") >= 0], [40, 42, true, true]);

    const full = G.clean([app("t1", "a", 0, 0, 0)].concat(Array.from({ length: 30 }, (_, n) => app("t" + (n + 2), "x" + n, 0, n % 8, 1 + Math.floor(n / 8)))));
    is("one without room here stays in the list", G.carry(full, G.fit(full, 1, 1), G.fit(full, 1, 1)).length, 31);

    // The size of the grid
    const sized = G.write(two, "phone", "osmund", home, null, { columns: 4, rows: 7 }, { columns: 5, rows: 7 });
    is("a chosen size", [G.readSize(sized, "phone", "osmund"), G.readSize(two, "phone", ""), G.readSize("{", "phone", "")], [{ grid: { columns: 5, rows: 7 }, cells: { columns: 4, rows: 7 } }, { grid: null, cells: null }, { grid: null, cells: null }]);
    is("the usual one again", G.readSize(G.write(sized, "phone", "osmund", home, null, { columns: 4, rows: 7 }, null), "phone", "osmund").grid, null);
    is("an odd size", G.readSize(JSON.stringify({ schema: G.SCHEMA, phone: { grid: { columns: 0, rows: "x" }, cells: 4 } }), "phone", ""), { grid: null, cells: null });
    const grids = G.gridsFor(456, 830, { columns: 4, rows: 7 });
    is("sizes to choose from", [grids.some(g => g.columns === 4 && g.rows === 7), grids.some(g => g.columns === 5 && g.rows === 7), grids.some(g => g.columns === 6 && g.rows === 8), grids.every(g => 456 / g.columns >= 72 && 830 / g.rows >= 84)], [true, true, true, true]);
    const many = G.tidy(Array.from({ length: 40 }, (_, n) => ({ kind: "app", id: "x" + n, page: Math.floor(n / 28), x: n % 4, y: Math.floor(n % 28 / 4) })), 4, 7);
    for (const g of grids) { const other = G.fit(many, g.columns, g.rows); is("none is lost in " + g.columns + "x" + g.rows, other.length, 40); sound("another size", other, g.columns, g.rows); }
    is("and they stay where they fit", spots(G.fit(G.fit(many, 5, 7), 4, 7)), spots(many));
    is("three rows at the bottom", spots(G.lower([app("t1", "a", 0, 0, 0), app("t2", "b", 1, 3, 2), { key: "t3", y: -1, page: -1, x: -1, w: 1, h: 1 }], 4)), "t1@0,0,4 1x1 t2@1,3,6 1x1 t3@-1,-1,-1 1x1");

    // Holes: a dead patch nothing may lie under
    const hole = G.cellsUnder([{ x: 130, y: 120, width: 150, height: 60 }], 4, 7, 114, 112);
    is("cells under a patch", hole, [{ x: 1, y: 1 }, { x: 2, y: 1 }]);
    is("only what it touches", [G.cellsUnder([{ x: 114, y: 112, width: 114, height: 112 }], 4, 7, 114, 112), G.cellsUnder([{ x: 5, y: 5, width: 0, height: 9 }], 4, 7, 114, 112), G.cellsUnder([], 4, 7, 114, 112)], [[{ x: 1, y: 1 }], [], []]);
    const clear = (what, list) => { sound(what, list, 4, 7); is(what + ": nothing under it", list.filter(t => G.isBlocked(hole, t.x, t.y, t.w, t.h)).length, 0); };
    const patched = G.fit(many, 4, 7, hole);
    clear("around a patch", patched);
    is("and none lost", patched.length, 40);
    const near = G.fit([app("t1", "a", 0, 1, 1), app("t2", "b", 0, 0, 0)], 4, 7, hole);
    is("the nearest free place", spots(near), "t2@0,0,0 1x1 t1@0,1,0 1x1");
    is("not dropped on it", G.settle(near, "t2", 0, 2, 1, 1, 1, 4, 7, hole), null);
    is("nor grown over it", G.resize(near, "t2", 2, 2, 4, 7, hole), null);
    is("a step goes over it", spots(G.step(near, "t1", 0, 1, 4, 7, hole)), "t2@0,0,0 1x1 t1@0,1,2 1x1");
    is("nor is a new one put there", G.isBlocked(hole, 1, 1, 1, 1) && !G.add(G.fit(Array.from({ length: 5 }, (_, n) => app("t" + (n + 1), "y" + n, 0, n % 4, Math.floor(n / 4))), 4, 7, hole), { kind: "app", id: "n" }, 4, 7, 0, hole).some(t => G.isBlocked(hole, t.x, t.y, 1, 1)), true);
    const middle = G.cellsUnder([{ x: 200, y: 300, width: 60, height: 300 }], 4, 7, 114, 112);
    const wideOne = G.fit([{ key: "t1", kind: "widget", id: "bigclock", page: 0, x: 0, y: 0, w: 4, h: 7 }], 4, 7, middle);
    is("too large for what is left: smaller, not gone", [wideOne.length, G.isBlocked(middle, wideOne[0].x, wideOne[0].y, wideOne[0].w, wideOne[0].h), wideOne[0].w * wideOne[0].h > 1], [1, false, true]);
    is("and as it was without the patch", spots(G.fit(many, 4, 7)), spots(many));
    is("all dead: nothing to show, nothing lost", [G.fit(many, 4, 7, G.cellsUnder([{ x: 0, y: 0, width: 999, height: 999 }], 4, 7, 114, 112)).length, G.carry(many, [], []).length], [0, 40]);

    // A dead line across the top, through the clock: it gets smaller and stays on its page, and nothing else moves
    const usual = G.tidy([{ kind: "widget", id: "bigclock", page: 0, x: 0, y: 0, w: 4, h: 3 }].concat(Array.from({ length: 12 }, (_, n) => ({ kind: "app", id: "a" + n, page: 0, x: n % 4, y: 4 + Math.floor(n / 4) }))), 4, 7);
    const line = G.cellsUnder([{ x: -12, y: 108, width: 480, height: 16 }], 4, 7, 114, 112);
    const lined = G.fit(usual, 4, 7, line), clock = G.find(lined, "t1");
    // Half the screen is broken: too few rows for the clock and the apps it was arranged with
    is("a low page: the clock in one row, apps under it", spots(G.fit(usual, 4, 2).filter(t => t.page === 0)), "t1@0,0,0 4x1 t2@0,0,1 1x1 t3@0,1,1 1x1 t4@0,2,1 1x1 t5@0,3,1 1x1");
    is("the rest on the next, nothing lost", [G.fit(usual, 4, 2).length, G.pageCount(G.fit(usual, 4, 2))], [13, 2]);
    is("and nothing on top of anything", G.fit(usual, 4, 1).every((a, i, all) => all.every((b, j) => i === j || a.page !== b.page || a.y !== b.y || a.x + a.w <= b.x || b.x + b.w <= a.x)), true);
    is("a tile with a page to itself fills it", spots(G.fit([{ key: "t1", kind: "widget", id: "bigclock", page: 0, x: 0, y: 0, w: 4, h: 7 }], 4, 2)), "t1@0,0,0 4x2");
    is("seven rows need room", [G.isRoomy({ columns: 4, rows: 7 }, 456, 830), G.isRoomy({ columns: 4, rows: 7 }, 456, 310), G.isRoomy({ columns: 5, rows: 7 }, 456, 800)], [true, false, true]);
    is("under the line", [clock.page, clock.x, clock.y, clock.w, clock.h], [0, 0, 2, 4, 2]);
    is("the apps stay", spots(lined.filter(t => t.key !== "t1")), spots(usual.filter(t => t.key !== "t1")));
    is("one page", G.pageCount(lined), 1);

    // What opens over the page keeps clear of them too
    const page = { x: 0, y: 40, width: 480, height: 940 }, spot = [{ x: 150, y: 400, width: 180, height: 120 }];
    const over = (r, w, holes) => holes.some(o => o.x < r.x + w && r.x < o.x + o.width && o.y < r.y + r.height && r.y < o.y + o.height);
    is("nothing in the way: where it was", [G.clearSpot(260, 300, 100, 600, spot, page), G.clearSpot(260, 300, 100, 450, [], page)], [{ x: 100, y: 600, height: 300 }, { x: 100, y: 450, height: 300 }]);
    is("the nearest place beside a hole", G.clearSpot(260, 300, 100, 500, spot, page), { x: 100, y: 520, height: 300 });
    is("never past the edge", G.clearSpot(260, 300, 400, 900, spot, page), { x: 220, y: 680, height: 300 });
    for (const [w, h, x, y] of [[260, 700, 10, 100], [456, 160, 12, 800], [456, 160, 12, 420], [260, 420, 200, 390], [140, 900, 0, 50]]) {
        const r = G.clearSpot(w, h, x, y, spot, page);
        is("clear: " + [w, h, x, y], [over(r, w, spot), r.x >= 0 && r.x + w <= 480 && r.y >= 40 && r.y + r.height <= 980], [false, true]);
    }
    is("too high for it all: the highest strip", G.clearSpot(260, 700, 10, 100, spot, page), { x: 10, y: 520, height: 460 });
    is("room to scroll clear", [G.roomUnder({ x: 12, y: 300, width: 456, height: 400 }, spot), G.roomUnder({ x: 12, y: 600, width: 456, height: 300 }, spot), G.roomUnder({ x: 0, y: 0, width: 9, height: 9 }, [])], [300, 0, 0]);

    // Whole screens
    const three = [app("t1", "a", 0, 0, 0), app("t2", "b", 1, 0, 0), app("t3", "c", 2, 0, 0)];
    is("a screen moves", [G.movePage(three, 0, 2).map(t => t.page), G.movePage(three, 2, 0).map(t => t.page), G.movePage(three, 0, 3)], [[2, 0, 1], [1, 2, 0], null]);
    is("a screen goes", [spots(G.removePage(three, 1)), G.onPage(three, 1).length], ["t1@0,0,0 1x1 t3@1,0,0 1x1", 1]);

    is("who an app can join", G.partners(G.join(home, "t1", "t2", "Work").concat([app("t9", "z", 1, 0, 0)]), "t3").map(t => t.key), ["t2"]);
    is("and who can't", G.partners(wide, "t1"), []);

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
