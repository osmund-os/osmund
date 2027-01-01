// The rules of marking a broken screen (core/ui/quickshell/panels/DamageMarks.js), without a screen.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
const src = readFileSync(new URL("../../../core/ui/quickshell/panels/DamageMarks.js", import.meta.url), "utf8").replace(/^\.pragma.*$/m, "");
const D = new Function(`${src}\nreturn { ${[...src.matchAll(/^(?:function|var) (\w+)/gm)].map(m => m[1]).join(", ")} };`)();
const boxes = m => D.zones(m).map(z => [z.x, z.y, z.width, z.height]);
const covers = (m, x, y) => D.zones(m).some(z => x >= z.x && x < z.x + z.width && y >= z.y && y < z.y + z.height);
const empty = D.blank(481, 1041);

assert.ok(D.isEmpty(empty) && boxes(empty).length === 0);
// Painting goes outwards to whole cells, never over the edge, and leaves the one before alone
assert.deepEqual(boxes(D.paint(empty, 11, 21, 3, 3, true)), [[10, 20, 4, 4]]);
assert.deepEqual(boxes(D.paint(empty, 400, 1000, 500, 500, true)), [[400, 1000, 81, 41]]);
assert.deepEqual(boxes(D.paint(empty, 600, 10, 5, 5, true)), []);
assert.ok(D.isEmpty(empty));
// A brush stroke has no gaps, thin or thick
for (const size of [4, 16, 50]) {
  const m = D.stroke(empty, 40, 60, 300, 700, size, true);
  for (let k = 0; k <= 200; k++) assert.ok(covers(m, 40 + 260 * k / 200, 60 + 640 * k / 200), `size ${size} at ${k}`);
  assert.ok(D.isEmpty(D.stroke(m, 40, 60, 300, 700, size, false)), "and the eraser takes the same away");
}
// Lines: level and upright, moved to the point, never off the screen
let m = D.touchLine(empty, 240, 640, false, 36);
assert.deepEqual(boxes(D.moveLine(m, 0, -1)), [[0, 635, 481, 8]]);
assert.deepEqual(boxes(D.moveLine(m, 99, -5000)), [[0, 0, 481, 8]]);
m = D.touchLine(m, 100, 200, true, 36);
assert.deepEqual(boxes(D.moveLine(m, 3, 50)), [[0, 636, 481, 8], [99, 0, 8, 1041]]);
assert.equal(D.touchLine(m, 240, 645, false, 36).lines.length, 2, "touching one takes hold of it");
assert.equal(D.touchLine(m, 240, 645, false, 36).lines[1].upright, false, "and then the buttons mean that one");
// Points: placed, nudged, sized round their middle, and back to the smallest
m = D.touchPoint(empty, 100, 200, 24);
assert.deepEqual(boxes(D.movePoint(m, 1, -1)), [[97, 195, 8, 8]]);
assert.deepEqual(boxes(D.sizePoint(m)), [[92, 192, 16, 16]]);
assert.equal(D.sizePoint(D.sizePoint(D.sizePoint(m))).points[0].size, 2);
assert.equal(D.erase(m, 104, 204, 50, 24).points.length, 0);
assert.ok(D.isEmpty(D.erase(D.touchLine(empty, 10, 300, false, 36), 200, 302, 50, 24)));
// What was kept comes back as it was
const all = D.touchPoint(D.touchLine(D.paint(D.touchLine(empty, 0, 90, false, 36), 20, 400, 60, 80, true), 300, 0, true, 36), 200, 800, 24);
assert.deepEqual(boxes(D.read(D.zones(all), 481, 1041)), boxes(all));
// A large screen stays quick
const t = process.hrtime.bigint(), big = D.blank(3840, 2160);
for (let i = 0; i < 50; i++) D.zones(D.stroke(big, 0, 40 * i, 3000, 40 * i + 30, 4, true));
const ms = Number(process.hrtime.bigint() - t) / 1e6;
assert.ok(ms < 4000, `50 strokes on a 4K screen took ${ms} ms`);
console.log(`PASS: marking a broken screen (50 strokes at 4K: ${Math.round(ms)} ms)`);
