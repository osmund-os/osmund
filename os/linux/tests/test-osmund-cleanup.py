#!/usr/bin/env python3
"""Unit tests for `osmund-cleanup` (safe cache/temp cleanup & QLC SSD headroom guard)."""
from __future__ import annotations

import json
import os
import pathlib
import subprocess
import tempfile
import time
import unittest

LINUX_DIR = pathlib.Path(__file__).resolve().parents[1]
CLEANUP_BIN = LINUX_DIR / "overlay/usr/local/bin/osmund-cleanup"


class OsmundCleanupTests(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(prefix="osmund-cleanup-test-")
        self.root = pathlib.Path(self._tmp.name)
        self.tmp_dir = self.root / "tmp"
        self.core_dir = self.root / "coredump"
        self.apt_dir = self.root / "apt"
        self.tmp_dir.mkdir()
        self.core_dir.mkdir()
        self.apt_dir.mkdir()
        self.env = {
            "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
            "HOME": str(self.root),
            "OBUNTU_TESTING": "1",
            "OSMUND_CLEANUP_TMP_DIR": str(self.tmp_dir),
            "OSMUND_CLEANUP_COREDUMP_DIR": str(self.core_dir),
            "OSMUND_CLEANUP_APT_DIR": str(self.apt_dir),
            "OSMUND_CLEANUP_ROOT": str(self.root),
        }

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def run_cli(self, *args: str) -> dict[str, object]:
        res = subprocess.run(
            [str(CLEANUP_BIN), *args],
            env=self.env,
            capture_output=True,
            text=True,
            check=True,
        )
        return json.loads(res.stdout)

    def test_removes_only_stale_osmund_tmp_and_coredumps_and_preserves_active_files(self) -> None:
        now = time.time()
        old_ts = now - (30 * 3600)
        old_core_ts = now - (10 * 86400)

        stale_dir = self.tmp_dir / "osmund-debs-old"
        stale_dir.mkdir()
        (stale_dir / "pkg.deb").write_bytes(b"x" * 4096)
        os.utime(stale_dir, (old_ts, old_ts))

        fresh_dir = self.tmp_dir / "osmund-debs-active"
        fresh_dir.mkdir()
        (fresh_dir / "live.deb").write_bytes(b"y" * 4096)

        unrelated = self.tmp_dir / "user-important-file.txt"
        unrelated.write_text("keep me", encoding="utf-8")
        os.utime(unrelated, (old_ts, old_ts))

        old_core = self.core_dir / "core.old.zst"
        old_core.write_bytes(b"z" * 2048)
        os.utime(old_core, (old_core_ts, old_core_ts))

        fresh_core = self.core_dir / "core.recent.zst"
        fresh_core.write_bytes(b"w" * 2048)

        # Dry-run must leave everything intact
        dry = self.run_cli("run", "--dry-run", "--json")
        self.assertTrue(dry["dry_run"])
        self.assertEqual(dry["removed_tmp_count"], 1)
        self.assertEqual(dry["removed_coredumps_count"], 1)
        self.assertTrue(stale_dir.exists())
        self.assertTrue(old_core.exists())

        # Real run removes ONLY stale osmund-* tmp & >7d coredumps
        real = self.run_cli("run", "--json")
        self.assertFalse(real["dry_run"])
        self.assertEqual(real["removed_tmp_count"], 1)
        self.assertEqual(real["removed_coredumps_count"], 1)
        self.assertFalse(stale_dir.exists())
        self.assertFalse(old_core.exists())
        self.assertTrue(fresh_dir.exists(), "Active osmund-* tmp dir (<24h) must not be removed")
        self.assertTrue(unrelated.exists(), "Unrelated /tmp file must never be removed")
        self.assertTrue(fresh_core.exists(), "Recent coredump (<7d) must not be removed")

    def test_status_reports_disk_headroom_and_systemd_units_exist(self) -> None:
        st = self.run_cli("status", "--json")
        self.assertIn("disk", st)
        self.assertIn("used_pct", st["disk"])
        self.assertIn("low_headroom", st["disk"])

        svc = (LINUX_DIR / "overlay/etc/systemd/system/osmund-cleanup.service").read_text(encoding="utf-8")
        tmr = (LINUX_DIR / "overlay/etc/systemd/system/osmund-cleanup.timer").read_text(encoding="utf-8")
        self.assertIn("IOSchedulingClass=idle", svc)
        self.assertIn("IOWeight=10", svc)
        self.assertIn("OnCalendar=weekly", tmr)


if __name__ == "__main__":
    unittest.main()
