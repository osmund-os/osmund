"""Reasoning-trace privacy & replay hardening (mitigations for arXiv:2608.09867).

Cloud LLM APIs return hidden chain-of-thought as client-side opaque encrypted blocks
(`encrypted_content`, `thoughtSignature`, `thinking.signature`, `reasoning_details`).
As demonstrated by Panfilov et al. (arXiv:2608.09867):
  1. Plaintext PII scrubbers cannot inspect opaque ciphertext, causing secrets/PII trapped inside
     encrypted reasoning blocks (including secrets restated during LLM-assisted "cleanup") to leak
     when session logs or datasets are shared.
  2. Replaying foreign/untrusted opaque reasoning blocks across sessions or models enables invisible
     prompt injections that plaintext monitors cannot see.

OSmund AI enforces two strict invariants via this module:
  * Local reasoning is transparent and ephemeral: `<think>...</think>` blocks are stripped before
    persisting to episodic memory, TaskRecorder, macros, or shared logs.
  * Cloud opaque reasoning blobs are stripped on ingest/export/redaction and NEVER replayed in
    outbound cloud requests.
"""
from __future__ import annotations

import re
from typing import Any

OPAQUE_REASONING_KEYS: frozenset[str] = frozenset({
    "encrypted_content",
    "thoughtSignature",
    "thought_signature",
    "reasoning_details",
    "redacted_thinking",
    "thinking_signature",
})

REASONING_BLOCK_TYPES: frozenset[str] = frozenset({
    "thinking",
    "redacted_thinking",
    "reasoning",
    "thought",
})

_THINK_CLOSED_RE = re.compile(r"<think\b[^>]*>.*?</think\s*>", re.IGNORECASE | re.DOTALL)
_THINK_UNCLOSED_RE = re.compile(r"<think\b[^>]*>.*\Z", re.IGNORECASE | re.DOTALL)

# Serialized JSON opaque reasoning blobs inside raw text / pasted transcripts.
_OPAQUE_JSON_PATTERNS: tuple[tuple[re.Pattern[str], str], ...] = (
    (
        re.compile(
            r'(["\'])(encrypted_content|thoughtSignature|thought_signature|thinking_signature|redacted_thinking)\1'
            r'\s*:\s*(["\'])(?:\\.|(?!\3).){8,}\3',
            re.DOTALL,
        ),
        r'\1\2\1: "[redacted-reasoning]"',
    ),
    (
        re.compile(
            r'(["\'])reasoning_details\1\s*:\s*(?:\[[\s\S]*?\]|(["\'])(?:\\.|(?!\2).){8,}\2)',
            re.DOTALL,
        ),
        r'\1reasoning_details\1: "[redacted-reasoning]"',
    ),
    # Anthropic thinking block serialized signature field (`"type": "thinking", ..., "signature": "..."`)
    (
        re.compile(
            r'("type"\s*:\s*"(?:thinking|redacted_thinking)"[^{}]{0,2000}?"signature"\s*:\s*)"(?:\\.|[^"\\]){16,}"',
            re.DOTALL,
        ),
        r'\1"[redacted-reasoning]"',
    ),
    # Anthropic redacted_thinking serialized `data` ciphertext blob
    (
        re.compile(
            r'("type"\s*:\s*"redacted_thinking"[^{}]{0,400}?"data"\s*:\s*)"(?:\\.|[^"\\]){16,}"',
            re.DOTALL,
        ),
        r'\1"[redacted-reasoning]"',
    ),
)

_OPAQUE_DETECT_RE = re.compile(
    r'["\'](?:encrypted_content|thoughtSignature|thought_signature|thinking_signature|'
    r'redacted_thinking|reasoning_details)["\']\s*:',
)


def strip_think_tags(text: str) -> str:
    """Remove closed and unclosed `<think>...</think>` blocks for ephemeral local reasoning."""
    if not text or "<think" not in text.lower():
        return text or ""
    out = _THINK_CLOSED_RE.sub("", text)
    out = _THINK_UNCLOSED_RE.sub("", out)
    return out.strip()


def redact_opaque_reasoning_text(
    text: str,
    counter: list[int] | None = None,
    *,
    strip_think: bool = True,
) -> str:
    """Scrub serialized cloud opaque reasoning blobs (and optionally `<think>` blocks) from text."""
    s = text or ""
    n = 0
    for rx, repl in _OPAQUE_JSON_PATTERNS:
        s, k = rx.subn(repl, s)
        n += k
    if strip_think and "<think" in s.lower():
        s, k1 = _THINK_CLOSED_RE.subn("", s)
        s, k2 = _THINK_UNCLOSED_RE.subn("", s)
        n += k1 + k2
    if counter is not None:
        counter[0] += n
    return s


def _is_reasoning_block(d: dict[str, Any]) -> bool:
    btype = str(d.get("type") or "").strip().lower()
    if btype in REASONING_BLOCK_TYPES:
        return True
    if d.get("thought") is True:
        return True
    return False


def strip_opaque_reasoning_obj(obj: Any, *, drop_thinking_blocks: bool = True) -> Any:
    """Recursively strip opaque reasoning fields and thinking blocks from structured API/log objects.

    Prevents both secret leakage through opaque ciphertext and §4.2 invisible prompt-injection replay.
    """
    if isinstance(obj, dict):
        if drop_thinking_blocks and _is_reasoning_block(obj):
            return None
        btype = str(obj.get("type") or "").strip().lower()
        out: dict[str, Any] = {}
        for k, v in obj.items():
            if k in OPAQUE_REASONING_KEYS:
                continue
            if k == "signature" and btype in REASONING_BLOCK_TYPES:
                continue
            if k == "data" and btype == "redacted_thinking":
                continue
            cleaned = strip_opaque_reasoning_obj(v, drop_thinking_blocks=drop_thinking_blocks)
            if cleaned is None and isinstance(v, dict) and drop_thinking_blocks and _is_reasoning_block(v):
                continue
            out[k] = cleaned
        return out
    if isinstance(obj, list):
        res = []
        for item in obj:
            if drop_thinking_blocks and isinstance(item, dict) and _is_reasoning_block(item):
                continue
            res.append(strip_opaque_reasoning_obj(item, drop_thinking_blocks=drop_thinking_blocks))
        return res
    if isinstance(obj, str):
        return redact_opaque_reasoning_text(obj, strip_think=False)
    return obj


def contains_opaque_reasoning(obj_or_text: Any) -> bool:
    """Return True if a structured object or raw string contains cloud opaque reasoning artifacts."""
    if isinstance(obj_or_text, str):
        if _OPAQUE_DETECT_RE.search(obj_or_text):
            return True
        if '"type"' in obj_or_text and '"redacted_thinking"' in obj_or_text:
            return True
        return False
    if isinstance(obj_or_text, dict):
        btype = str(obj_or_text.get("type") or "").strip().lower()
        if btype == "redacted_thinking":
            return True
        if btype in REASONING_BLOCK_TYPES and "signature" in obj_or_text:
            return True
        for k, v in obj_or_text.items():
            if k in OPAQUE_REASONING_KEYS and v not in (None, "", [], {}):
                return True
            if contains_opaque_reasoning(v):
                return True
        return False
    if isinstance(obj_or_text, (list, tuple)):
        return any(contains_opaque_reasoning(x) for x in obj_or_text)
    return False
