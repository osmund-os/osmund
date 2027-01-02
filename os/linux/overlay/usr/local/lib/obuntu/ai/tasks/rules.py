#!/usr/bin/env python3
"""AI threads: rules. Standing instructions in plain text, for everything, for a group or
for a thread (its sub-threads have them too). ai/docs/AI-THREADS-API.md, "Rules".

A project's own CLAUDE.md / AGENTS.md / GEMINI.md is never changed: each AI tool reads the
one it knows by itself, and `block()` says what goes first when they disagree.
"""
from __future__ import annotations

import contextlib
import hashlib
import os
import pathlib
import re
from typing import Any

from ai import usage as au
from ai.tasks import store

MAX_RULE = 16 * 1024
HEAD = ("Standing rules from the person you work for. The project may have its own instructions file; follow that too. "
        "Where they disagree, the person's message comes first, then these rules (a later one over an earlier one), "
        "then the project's file.")


class Error(ValueError):
    pass


def _dir() -> pathlib.Path:
    return pathlib.Path(os.environ.get("XDG_CONFIG_HOME") or pathlib.Path.home() / ".config") / "osmund" / "ai-rules"


def _path(scope: str, target: str = "") -> pathlib.Path:
    if scope == "global":
        return _dir() / "global.md"
    if scope == "group" and target:
        slug = re.sub(r"[^a-z0-9]+", "-", target.lower()).strip("-")[:40]
        return _dir() / "groups" / f"{slug}-{hashlib.sha256(target.encode()).hexdigest()[:10]}.md"
    if scope == "thread" and target:
        return store.task_dir(target) / "rules.md"
    raise Error("rules are for everything, a group or a thread")


def get(scope: str, target: str = "") -> list[dict[str, Any]]:
    p = _path(scope, target)
    try:
        text, when = p.read_text(encoding="utf-8", errors="replace").strip(), p.stat().st_mtime
    except OSError:
        return []
    return [{"scope": scope, "target": target, "text": text[:MAX_RULE], "updated_at": au.iso(when)}] if text else []


def put(scope: str, target: str, text: str) -> None:
    text = "".join(c for c in text or "" if c in "\n\t" or c >= " ").strip()
    if len(text.encode()) > MAX_RULE:
        raise Error(f"rules can be {MAX_RULE // 1024} KB at most")
    p = _path(scope, target)
    if text:
        store.write_private(p, text + "\n")
    else:
        with contextlib.suppress(FileNotFoundError):
            p.unlink()


def effective(t: dict[str, Any]) -> list[dict[str, Any]]:
    """All that apply to a thread, outermost first: global, group, the threads above it, its own."""
    chain, seen, cur = [t["id"]], {t["id"]}, t
    while cur and cur.get("parent") and cur["parent"] not in seen:
        chain.append(cur["parent"])
        seen.add(cur["parent"])
        cur = store.load(cur["parent"])
    out = get("global") + (get("group", t["group"]) if t.get("group") else [])
    for tid in reversed(chain):
        out += get("thread", tid)
    return out


def block(rules: list[dict[str, Any]]) -> str:
    """What an AI is given; "" without rules."""
    names = {"global": "FOR EVERYTHING", "group": "FOR THIS GROUP", "thread": "FOR THIS THREAD"}
    return "\n\n".join([HEAD] + [f"{names[r['scope']]}:\n{r['text']}" for r in rules]) if rules else ""
