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
const stroke = gp.computeHealthyViewport(1920, 1080, { insets: {}, dead_zones: [{ x: 500, y: 300, width: 60, height: 40 }, { x: 540, y: 340, width: 60, height: 40 }] }, desktop);
assert.equal(stroke.kept.length, 2);
assert.deepEqual(stroke.kept[0].round, { x: 500, y: 300, width: 100, height: 80 });
const marked = { enabled: true, insets: {}, dead_zones: [{ x: 0, y: 0, width: 301, height: 960 }], marked_on: { width: 1536, height: 960 } };
assert.equal(gp.fittedTo(1536, 960, marked), marked);
assert.deepEqual(gp.fittedTo(1920, 1200, marked).dead_zones, [{ x: 0, y: 0, width: 377, height: 1200 }]);
assert.equal(gp.fittedTo(960, 1536, marked), null);
console.log(`PASS: ${cases.length} screen damage cases`);
