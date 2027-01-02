#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""What fetching Android's source costs, from the real size of every file at one release.

  android-sizes.py SIZES.jsonl LEAVE-OUT.txt

SIZES.jsonl has one line for each part of the source: {"path", "bytes", "files", "top": [[folder, bytes], ...]}.
LEAVE-OUT.txt has one pattern a line. "path" leaves a whole part out; "path: folder" leaves out a folder in it.
"""
import json
import re
import sys

parts = [json.loads(line) for line in open(sys.argv[1])]
rules = [line.split("#")[0].strip() for line in open(sys.argv[2])]
whole = [re.compile(r + r"(/|$)") for r in rules if r and ": " not in r]
some = [tuple(r.split(": ", 1)) for r in rules if ": " in r]
kept = [p for p in parts if not any(w.match(p["path"]) for w in whole)]
total = 0
for p in kept:
    out = [re.compile(f) for path, f in some if path == p["path"]]
    p["left"] = p["bytes"] - sum(n for folder, n in p["top"] if any(o.match(folder) for o in out))
    total += p["left"]
print(f"all: {len(parts)} parts, {sum(p['bytes'] for p in parts) / 1e9:.1f} GB")
print(f"kept: {len(kept)} parts, {total / 1e9:.1f} GB, {sum(p['files'] for p in kept)} files")
for p in sorted(kept, key=lambda p: -p["left"])[:int(sys.argv[3]) if len(sys.argv) > 3 else 15]:
    print(f"  {p['left'] / 1e9:6.2f}  {p['path']}")
