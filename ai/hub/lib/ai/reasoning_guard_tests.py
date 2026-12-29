#!/usr/bin/env python3
"""Unit tests for reasoning-trace privacy & replay hardening (arXiv:2608.09867)."""
from __future__ import annotations

import pathlib as _pl
import sys as _sys

_LIB = next(p for p in _pl.Path(__file__).resolve().parents if (p / "obuntu_testenv.py").is_file())
if str(_LIB) not in _sys.path:
    _sys.path.insert(0, str(_LIB))
import obuntu_testenv  # noqa: E402,F401

import json  # noqa: E402
import unittest  # noqa: E402
from unittest import mock  # noqa: E402

from ai import providers as ap  # noqa: E402
from ai import reasoning_guard as rg  # noqa: E402
from ai.tasks import importers  # noqa: E402
from computer import episodic_memory as em  # noqa: E402
from computer import trainrec  # noqa: E402

_AI_ROOT = _LIB.parents[1]
_DATASETS_DIR = _AI_ROOT / "tools/datasets"
if str(_DATASETS_DIR) not in _sys.path:
    _sys.path.insert(0, str(_DATASETS_DIR))
import decontam  # noqa: E402


class ReasoningGuardTests(unittest.TestCase):
    def test_strip_think_tags_closed_and_unclosed(self) -> None:
        self.assertEqual(rg.strip_think_tags("<think>secret token=abc</think>Done"), "Done")
        self.assertEqual(rg.strip_think_tags("Answer<think>unclosed hidden chain"), "Answer")
        self.assertEqual(rg.strip_think_tags("Plain text"), "Plain text")

    def test_redact_opaque_reasoning_text_scrubs_all_provider_formats(self) -> None:
        raw = json.dumps({
            "encrypted_content": "gAAAAABmOpaqueEncryptedOpenAIReasoningBlob1234567890",
            "thoughtSignature": "CiQBGeminiSignedThoughtPayloadXYZ9876543210",
            "reasoning_details": [{"type": "reasoning.encrypted", "data": "secretblob"}],
            "block": {
                "type": "thinking",
                "thinking": "internal",
                "signature": "EqQBCkYICxgCKkAnthropicSignedThinkingBlockPayload123456",
            },
            "redacted": {
                "type": "redacted_thinking",
                "data": "AnthropicRedactedThinkingCiphertextBlob1234567890",
            },
        }) + "\n<think>leaked api key</think>visible answer"
        cnt = [0]
        clean = rg.redact_opaque_reasoning_text(raw, counter=cnt)
        self.assertGreaterEqual(cnt[0], 5)
        for leak in (
            "gAAAAABmOpaqueEncrypted",
            "CiQBGeminiSignedThought",
            "secretblob",
            "EqQBCkYICxgCKkAnthropicSigned",
            "AnthropicRedactedThinkingCiphertext",
            "leaked api key",
        ):
            self.assertNotIn(leak, clean)
        self.assertIn("visible answer", clean)

    def test_strip_opaque_reasoning_obj_removes_thinking_blocks_and_signatures(self) -> None:
        payload = [
            {
                "role": "assistant",
                "encrypted_content": "opaque_openai_blob_123456789",
                "content": [
                    {"type": "thinking", "thinking": "hidden", "signature": "sig_12345678901234567890"},
                    {"type": "redacted_thinking", "data": "cipher_12345678901234567890"},
                    {"text": "hidden gemini thought", "thought": True, "thoughtSignature": "gsig_1234567890"},
                    {"type": "text", "text": "safe visible reply", "thoughtSignature": "gsig_trailing_1234"},
                ],
            }
        ]
        self.assertTrue(rg.contains_opaque_reasoning(payload))
        cleaned = rg.strip_opaque_reasoning_obj(payload)
        self.assertFalse(rg.contains_opaque_reasoning(cleaned))
        self.assertNotIn("encrypted_content", cleaned[0])
        self.assertEqual(cleaned[0]["content"], [{"type": "text", "text": "safe visible reply"}])

    def test_providers_strip_outbound_signatures_and_gemini_thought_parts(self) -> None:
        captured: list[dict] = []

        def fake_post(url, body, headers, timeout=30):
            captured.append(body)
            if "generateContent" in url:
                return {
                    "candidates": [{
                        "content": {
                            "parts": [
                                {"text": "internal secret chain", "thought": True, "thoughtSignature": "gsig_abc"},
                                {"text": "Final answer"},
                            ]
                        }
                    }]
                }
            if "/messages" in url:
                return {"content": [{"type": "thinking", "thinking": "x", "signature": "s"}, {"type": "text", "text": "Ant OK"}]}
            return {"choices": [{"message": {"content": "OAI OK"}}]}

        poisoned_msgs = [
            {
                "role": "user",
                "content": 'Check {"encrypted_content": "gAAAAABmPoisonedInjectedBlob123456"}',
                "thoughtSignature": "gsig_replay_attempt_123456789",
            }
        ]
        with mock.patch.object(ap, "_http_post_json", side_effect=fake_post):
            t_oai, _ = ap._call_openai_compat("openai", "https://api.openai.com/v1", "k", poisoned_msgs, "", "gpt-5", None, None, 0.0, 10)
            t_ant, _ = ap._call_anthropic("https://api.anthropic.com/v1/messages", "k", poisoned_msgs, "", "claude", None, None, 0.0, 10)
            t_gem, _ = ap._call_gemini("https://generativelanguage.googleapis.com/v1beta", "k", poisoned_msgs, "", "gemini-2.5-flash", None, None, 0.0, 10)

        self.assertEqual(t_oai, "OAI OK")
        self.assertEqual(t_ant, "Ant OK")
        self.assertEqual(t_gem, "Final answer")
        self.assertNotIn("internal secret chain", t_gem)
        for body in captured:
            dumped = json.dumps(body)
            self.assertNotIn("gAAAAABmPoisonedInjectedBlob123456", dumped)
            self.assertNotIn("gsig_replay_attempt_123456789", dumped)

    def test_importers_episodic_memory_trainrec_and_decontam_block_opaque_blobs(self) -> None:
        # Importers redact() + _text_of()
        cnt = [0]
        s = importers.redact('<think>hidden</think>{"thoughtSignature": "CiQBGeminiBlob123456789"} ok', cnt)
        self.assertGreaterEqual(cnt[0], 2)
        self.assertNotIn("hidden", s)
        self.assertNotIn("CiQBGeminiBlob123456789", s)
        self.assertEqual(
            importers._text_of([
                {"type": "thinking", "text": "skip"},
                {"text": "skip gemini thought", "thought": True},
                {"type": "text", "text": "keep"},
            ]),
            "keep",
        )

        # Episodic memory + TaskRecorder ephemeral <think> stripping
        self.assertEqual(em.scrub_text("<think>private plan</think>Open Settings"), "Open Settings")
        self.assertNotIn("private plan", trainrec._redact("<think>private plan</think>Click Save", 80))

        # Decontam rejects rows containing leaked cloud opaque reasoning signatures
        dec = decontam.Decontaminator([])
        self.assertEqual(
            dec.why_drop({"messages": [{"role": "assistant", "encrypted_content": "gAAAAABmLeak123456"}]}, _pl.Path(".")),
            "opaque-reasoning",
        )
        self.assertEqual(
            dec.why_drop({"messages": [{"role": "assistant", "content": [{"type": "thinking", "signature": "sig_123456"}]}]}, _pl.Path(".")),
            "opaque-reasoning",
        )
        self.assertIsNone(dec.why_drop({"messages": [{"role": "user", "content": "Open calculator"}]}, _pl.Path(".")))


if __name__ == "__main__":
    unittest.main()
