#!/usr/bin/env python3
"""AI threads: attachments. Pictures, files and selected text on a message, copied into the
thread's private folder and gone with it. ai/docs/AI-THREADS-API.md, "Attachments", has the
limits and what each AI tool can take; `for_provider` is that table.
"""
from __future__ import annotations

import os
import pathlib
import re
import secrets
import stat
import unicodedata
from typing import Any

from ai.tasks import store

MAX_FILE = 20 * 1024 * 1024
MAX_SELECTION = 64 * 1024
MAX_INLINE = 64 * 1024          # text put into the prompt for an AI that can't open files
MAX_PER_MESSAGE = 10
MAX_PER_THREAD = 200 * 1024 * 1024


class Error(ValueError):
    pass


def clean_name(name: str) -> str:
    """The name to show: no path, no control characters, nothing that reverses or hides text."""
    name = re.split(r"[/\\]", unicodedata.normalize("NFC", name or ""))[-1]
    name = "".join(c for c in name if unicodedata.category(c)[0] != "C" and unicodedata.category(c) not in ("Zl", "Zp"))
    name = re.sub(r"\s+", " ", name).strip(" .")
    stem, dot, ext = name.rpartition(".")
    if dot and len(ext) <= 12:
        name = stem[:100 - len(ext)] + "." + ext
    return name[:101] or "attachment"


def sniff(data: bytes) -> tuple[str, str, str] | None:
    """(kind, mime, extension) by the contents, never by the name. None: not a type we take."""
    for magic, mime, ext in ((b"\x89PNG\r\n\x1a\n", "image/png", "png"), (b"\xff\xd8\xff", "image/jpeg", "jpg"),
                             (b"GIF87a", "image/gif", "gif"), (b"GIF89a", "image/gif", "gif")):
        if data.startswith(magic):
            return "picture", mime, ext
    if data[:4] == b"RIFF" and data[8:12] == b"WEBP":
        return "picture", "image/webp", "webp"
    if data.startswith(b"%PDF-"):
        return "file", "application/pdf", "pdf"
    try:
        text = data.decode("utf-8")
    except UnicodeDecodeError:
        return None
    return None if "\0" in text else ("file", "text/plain", "")


def _read(path: str) -> bytes:
    try:
        fd = os.open(os.path.expanduser(path), os.O_RDONLY | os.O_NONBLOCK | os.O_CLOEXEC)
    except (OSError, ValueError) as e:
        raise Error(f"can't open {clean_name(path)}: {getattr(e, 'strerror', None) or 'bad name'}") from None
    if not stat.S_ISREG(os.fstat(fd).st_mode):
        os.close(fd)
        raise Error(f"{clean_name(path)} isn't a file")
    with os.fdopen(fd, "rb") as f:
        data = f.read(MAX_FILE + 1)
    if len(data) > MAX_FILE:
        raise Error(f"{clean_name(path)} is over {MAX_FILE // 1024 ** 2} MB")
    return data


def read_all(paths: list[str] | None, selections: list[str] | None) -> list[tuple[dict[str, Any], bytes]]:
    """Reads and checks everything first, so a bad one stops the message and not half of it."""
    out = []
    if len(paths or []) + len(selections or []) > MAX_PER_MESSAGE:
        raise Error(f"{MAX_PER_MESSAGE} attachments on a message at most")
    for p in paths or []:
        data, name = _read(p), clean_name(p)
        if not data:
            raise Error(f"{name} is empty")
        kind = sniff(data)
        if not kind:
            raise Error(f"{name}: only pictures (PNG, JPEG, GIF, WebP), PDF and text files can be attached")
        out.append(({"id": "a" + secrets.token_hex(6), "name": name, "kind": kind[0], "mime": kind[1], "size": len(data)},
                    data))
    for s in selections or []:
        data = s.replace("\0", "").strip("\n").encode("utf-8", "replace")
        if not data.strip():
            raise Error("the selected text is empty")
        if len(data) > MAX_SELECTION:
            raise Error(f"the selected text is over {MAX_SELECTION // 1024} KB: attach it as a file")
        out.append(({"id": "a" + secrets.token_hex(6), "name": "Selected text", "kind": "text", "mime": "text/plain",
                     "size": len(data), "text": data.decode()}, data))
    return out


def folder(tid: str) -> pathlib.Path:
    return store.task_dir(tid) / "attachments"


def path_of(tid: str, aid: str) -> pathlib.Path | None:
    if not re.fullmatch(r"a[0-9a-f]{12}", aid or ""):
        return None
    return next(folder(tid).glob(aid + "-*"), None)


def keep(tid: str, items: list[tuple[dict[str, Any], bytes]]) -> list[dict[str, Any]]:
    """Copies them into the thread. Returns what goes in the message's `data.attachments`."""
    if not items:
        return []
    d = folder(tid)
    d.mkdir(mode=0o700, exist_ok=True)
    if sum(p.stat().st_size for p in d.iterdir()) + sum(len(b) for _, b in items) > MAX_PER_THREAD:
        raise Error(f"a thread holds {MAX_PER_THREAD // 1024 ** 2} MB of attachments at most")
    for meta, data in items:
        kind = sniff(data)
        stem, _, ext = meta["name"].rpartition(".")
        slug = re.sub(r"[^A-Za-z0-9]+", "-", stem or ext).strip("-")[:40] or "file"
        ext = (kind[2] if kind else "") or (ext if stem and re.fullmatch(r"[A-Za-z0-9]{1,10}", ext) else "txt")
        fd = os.open(d / f"{meta['id']}-{slug}.{ext}", os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
        with os.fdopen(fd, "wb") as f:
            f.write(data)
    return [m for m, _ in items]


def of(t: dict[str, Any], pending_only: bool = False) -> list[dict[str, Any]]:
    return [a for e in t.get("events", []) if e["kind"] == "user" and (e["data"].get("pending") or not pending_only)
            for a in e["data"].get("attachments") or []]


def for_provider(tid: str, pid: str, claude_cli: bool, atts: list[dict[str, Any]]) -> tuple[str, list[str], list[str]]:
    """How this AI tool gets them: (added to the prompt, added to the command line, what it can't take)."""
    parts, argv, cant, listed = [], [], [], []
    room = MAX_INLINE
    for a in atts:
        p = path_of(tid, a["id"])
        if a["kind"] == "text":
            parts.append("SELECTED TEXT:\n<<<\n" + (a.get("text") or "") + "\n>>>")
            continue
        if not p:
            cant.append(f"{a['name']} (its copy is gone)")
        elif claude_cli:
            listed.append(f"- {a['name']}: {p}")
        elif pid in ("codex-sub", "openai") and a["kind"] == "picture":
            argv += ["--image", str(p)]
        elif pid == "gemini-sub":
            listed.append(f"- {a['name']}: @{str(p).replace(' ', chr(92) + ' ')}")
        elif pid == "opencode-sub":
            argv += ["--file", str(p)]
        elif pid != "ollama":
            listed.append(f"- {a['name']}: {p}")
        elif a["kind"] == "picture":            # `ollama run` finds the path in the prompt, for models that see
            parts.append(str(p))
        elif a["mime"] == "application/pdf":
            cant.append(f"{a['name']} (it can't open PDF files)")
        else:
            text = p.read_text(encoding="utf-8", errors="replace")
            if len(text.encode()) > room:
                cant.append(f"{a['name']} (too long for it)")
                continue
            room -= len(text.encode())
            parts.append(f"ATTACHED FILE {a['name']}:\n<<<\n{text}\n>>>")
    if listed:
        parts.append("ATTACHED FILES (open them with your file reading tool):\n" + "\n".join(listed))
        flag = "--include-directories" if pid == "gemini-sub" else \
            "--add-dir" if claude_cli or pid in ("antigravity-sub", "grok-sub") else None
        if flag:
            argv += [flag, str(folder(tid))]
    return "\n\n".join(parts), argv, cant
