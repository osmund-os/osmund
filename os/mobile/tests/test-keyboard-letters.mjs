// SPDX-License-Identifier: MIT
// Moving and deleting by whole letters in the phone's text boxes: Theme.letterBefore and letterAfter, run as plain
// JavaScript. Our own engine counts bytes for now; `test-keyboard.py` runs the same cases in it.
import { readFileSync } from "node:fs";
import assert from "node:assert";

const file = readFileSync(new URL("../../../core/ui/quickshell/theme/Theme.qml", import.meta.url), "utf8");
const part = file.slice(file.indexOf("readonly property string flagLetters"), file.indexOf("signal keysHeard()"));
const t = {};
new Function("t", part.replace(/readonly property string (\w+): (.*)/g, "t.$1 = $2;").replace(/function (\w+)\(/g, "t.$1 = function("))(t);
for (const letter of ["a", "£", "é", "😀", "🇬🇧", "👍🏽", "👩‍💻", "e\u0301"])
    for (const pre of ["", "x", "é", "😀", "🇫🇷"])
        for (const post of ["", "z", "£"]) {
            const all = pre + letter + post, from = pre.length, to = from + letter.length;
            assert.equal(t.letterBefore(all, to), from, all);
            assert.equal(t.letterAfter(all, from), to, all);
        }
console.log("OK: letters");
