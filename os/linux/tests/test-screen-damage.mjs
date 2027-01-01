// The QML side of a screen that is broken in part (GesturePhysics.js) against the cases every implementation has to
// pass: core/crates/osmund-core/tests/screen-damage-cases.json.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
const at = path => new URL("../../../" + path, import.meta.url);
const gp = createRequire(import.meta.url)(at("os/mobile/shell/GesturePhysics.js").pathname);
const cases = JSON.parse(readFileSync(at("core/crates/osmund-core/tests/screen-damage-cases.json"), "utf8"));
const desktop = { width: 320, height: 240 };
for (const c of cases) {
  const [w, h] = c.screen ?? [480, 1040];
  const area = { enabled: true, insets: {}, dead_zones: c.zones.map(([x, y, width, height]) => ({ x, y, width, height })), choice: c.beside ? "beside" : "clear" };
  const p = gp.computeHealthyViewport(w, h, area, c.screen ? desktop : undefined);
  assert.equal(p.clamped, c.clamped === true, c.name);
  if (!p.clamped) assert.deepEqual([p.x, p.y, p.width, p.height], c.want, c.name);
  if (!p.clamped) assert.deepEqual(p.kept.filter((k, i) => i === 0 || p.kept[i - 1].piece !== k.piece).map(k => k.kind), c.kept, c.name);
}
// A compositor that made the screen the good part itself: nothing is added again, and what is black stays where it is
for (const c of cases) {
  const [w, h] = c.screen ?? [480, 1040];
  const p = gp.computeHealthyViewport(w, h, { enabled: true, insets: {}, dead_zones: c.zones.map(([x, y, width, height]) => ({ x, y, width, height })), choice: c.beside ? "beside" : "clear" }, c.screen ? desktop : undefined);
  if (p.clamped) continue;
  const on = gp.withinCut(p, p);
  assert.deepEqual([on.insets, on.x, on.y, on.width, on.height], [{ top: 0, bottom: 0, left: 0, right: 0 }, 0, 0, p.width, p.height], c.name);
  assert.deepEqual(on.kept.map(k => [k.x + p.x, k.y + p.y, k.width, k.height, k.round.x + p.x]), p.kept.map(k => [k.x, k.y, k.width, k.height, k.round.x]), c.name);
}
// A page that needs a smaller part than that gets the rest as a margin
assert.deepEqual(gp.withinCut({ x: 0, y: 520, width: 480, height: 300, kept: [] }, { x: 0, y: 500, width: 480, height: 540 }).insets, { top: 20, bottom: 220, left: 0, right: 0 });
const stroke = gp.computeHealthyViewport(1920, 1080, { insets: {}, dead_zones: [{ x: 500, y: 300, width: 60, height: 40 }, { x: 540, y: 340, width: 60, height: 40 }] }, desktop);
assert.equal(stroke.kept.length, 2);
assert.deepEqual(stroke.kept[0].round, { x: 500, y: 300, width: 100, height: 80 });
// Very many marks: all of them stay covered, by no more than 256 rectangles
for (const [count, size] of [[257, 3], [2000, 9], [20000, 2]]) {
  let seed = count;
  const next = below => (seed = (Math.imul(seed, 1103515245) + 12345) >>> 0, (seed >>> 8) % below);
  const marks = Array.from({ length: count }, () => ({ x: next(600), y: next(1070), width: size, height: size }));
  const out = gp.merged(marks.map(m => ({ x0: m.x, y0: m.y, x1: m.x + size, y1: m.y + size })), 1920, 1080);
  assert.ok(out.length > 0 && out.length <= 256, `${count}: ${out.length}`);
  for (const m of marks) assert.ok([[m.x, m.y], [m.x + size - 1, m.y + size - 1]].every(([x, y]) => out.some(o => x >= o.x0 && x < o.x1 && y >= o.y0 && y < o.y1)), `${count}: ${m.x},${m.y}`);
  assert.ok(gp.computeHealthyViewport(1920, 1080, { insets: {}, dead_zones: marks }, desktop).kept.length <= 256);
}
const marked = { enabled: true, insets: {}, dead_zones: [{ x: 0, y: 0, width: 301, height: 960 }], marked_on: { width: 1536, height: 960 } };
assert.equal(gp.fittedTo(1536, 960, marked), marked);
assert.deepEqual(gp.fittedTo(1920, 1200, marked).dead_zones, [{ x: 0, y: 0, width: 377, height: 1200 }]);
assert.equal(gp.fittedTo(960, 1536, marked), null);
console.log(`PASS: ${cases.length} screen damage cases`);
