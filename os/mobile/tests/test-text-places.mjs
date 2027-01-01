// SPDX-License-Identifier: MIT
// The letter and line maths behind picking text, the same checks on Node (which counts UTF-16 units) and on
// OSmund's own engine (which counts bytes today).
//   node test-text-places.mjs [osmund-shell binary]
import assert from "node:assert";
import { execFileSync, spawn } from "node:child_process";
import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const source = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "../../../core/ui/quickshell/controls/TextPlaces.js"), "utf8");
const body = source.replace(".pragma library", "");

// Runs in either engine: only plain things both have. Every letter is half its size wide, a space a quarter
const checks = `
function em(c) { return c === " " ? 0.25 : 0.5; }
function cut(t) { return letters(t).map(l => t.slice(l.at, l.to)); }
function broken(t, wide) { return lines(t, 10, wide, em).map(l => t.slice(l.from, l.to)); }
function picked(t, at) { const w = word(t, t.indexOf(at)); return t.slice(w.a, w.b); }
function check() {
    const out = {};
    const mixed = "a£é😀🇬🇧e\\u0301👨‍👩‍👧👍🏽z";
    out.cut = cut(mixed);
    out.flags = cut("🇬🇧🇫🇷🇬");
    out.whole = cut(mixed).join("") === mixed;
    out.never = true;
    for (let i = 0; i <= mixed.length; i++) { const s = snap(mixed, i); if (mixed.slice(0, s) + mixed.slice(s) !== mixed || s < mixed.length && mixed.charAt(s) === "") out.never = false; }
    out.back = [];
    for (let at = mixed.length; at > 0;) { const b = back(mixed, at); out.back.push(mixed.slice(b, at)); at = b; }
    out.fit = [fit("ab£", 2), fit("ab", 9), fit("a🇬🇧", "a🇬🇧".length - 1), fit("a", -3)];
    out.lines = broken("one two three\\nfour", 40);
    out.long = broken("abcdefghij", 20);
    out.gaps = broken("ab   cd", 12);
    out.ends = [broken("", 40), broken("a\\n", 40), broken("a\\n\\nb", 40), broken("abcd   \\nx", 20)];
    const t = "£10 for café 😀 don't", ls = lines(t, 10, 0, em);
    const s = spot(ls, t.indexOf("for"));
    out.spot = [s.row, s.x];
    out.near = t.slice(near(ls, 0, 20.1), near(ls, 0, 999));
    out.on = t.charAt(on(ls, 0, 3));
    out.words = [picked(t, "é"), picked(t, "😀"), picked(t, "n't"), picked(t, "£"), picked("a, b", ","), picked("hi  ", " "), picked("  hi", " ")];
    out.runs = runs(lines("one two three", 10, 40, em), 4, 13).map(r => [r.row, r.x, r.w]);
    out.one = runs(lines("one", 10, 0, em), 1, 2).map(r => [r.row, r.x, r.w]);
    return JSON.stringify(out);
}
`;
const want = {
    cut: ["a", "£", "é", "😀", "🇬🇧", "e\u0301", "👨‍👩‍👧", "👍🏽", "z"],
    flags: ["🇬🇧", "🇫🇷", "🇬"],
    whole: true, never: true,
    back: ["z", "👍🏽", "👨‍👩‍👧", "e\u0301", "🇬🇧", "😀", "é", "£", "a"],
    fit: ["ab", "ab", "a", ""],
    lines: ["one two", "three", "four"],
    long: ["abcd", "efgh", "ij"],
    gaps: ["ab", "cd"],
    ends: [[""], ["a", ""], ["a", "", "b"], ["abcd", "x"]],
    spot: [0, 17.5],
    near: "or café 😀 don't",
    on: "£",
    words: ["café", "😀", "don't", "£", ",", "hi", "hi"],
    runs: [[0, 17.5, 20], [1, 0, 25]],
    one: [[0, 5, 5]],
};

assert.deepStrictEqual(JSON.parse(new Function(body + checks + "return check();")()), want);
console.log("OK: text places on Node");

const shell = process.argv[2];
if (shell) {
    const dir = mkdtempSync(join(tmpdir(), "otp"));
    let run;
    try {
        mkdirSync(join(dir, "run"), { mode: 0o700 });
        writeFileSync(join(dir, "Places.js"), source + checks);
        writeFileSync(join(dir, "t.qml"), `import Quickshell\nimport Quickshell.Io\nimport QtQuick\nimport "Places.js" as Places\nShellRoot { IpcHandler { target: "t"\n function check(): string { return Places.check(); }\n function slow(): string { const t = "abcdef ghi ".repeat(20), from = Date.now(); for (let i = 0; i < 10; i++) Places.lines(t, 16, 300, c => 0.5); return String((Date.now() - from) / 10); } } }\n`);
        const env = { PATH: "/usr/bin:/bin", HOME: dir, XDG_RUNTIME_DIR: join(dir, "run"), LANG: "C.UTF-8" };
        run = spawn(shell, ["--headless", "-p", join(dir, "t.qml")], { env, stdio: "ignore" });
        const ask = f => {
            for (let i = 0; i < 50; i++) {
                try { const s = execFileSync(shell, ["-p", join(dir, "t.qml"), "ipc", "call", "t", f], { env, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }).trim(); if (s) return s; } catch {}
                Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 100);
            }
            throw new Error("osmund-shell did not answer");
        };
        assert.deepStrictEqual(JSON.parse(ask("check")), want);
        console.log(`OK: text places on osmund-shell (${ask("slow")} ms for 220 letters)`);
    } finally {
        run?.kill();
        rmSync(dir, { recursive: true, force: true });
    }
}
