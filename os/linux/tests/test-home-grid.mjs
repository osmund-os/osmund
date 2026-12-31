// The home grid's rules (core/ui/quickshell/home/GridModel.js) in node. The same cases run in Quickshell and
// OSmund Shell through qml-smoke-home-grid.sh.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
const here = dirname(fileURLToPath(import.meta.url));
const model = readFileSync(join(here, "../../../core/ui/quickshell/home/GridModel.js"), "utf8").replace(/^\.pragma.*$/m, "");
const names = [...model.matchAll(/^(?:function|var) (\w+)/gm)].map(m => m[1]);
const G = new Function(`${model}\nreturn { ${names.join(", ")} };`)();
const check = new Function(`${readFileSync(join(here, "home-grid-cases.js"), "utf8")}\nreturn check;`)();
const bad = check(G);
if (bad.length) { console.error("FAIL: home grid\n  " + bad.join("\n  ")); process.exit(1); }
console.log("PASS: home grid rules");
