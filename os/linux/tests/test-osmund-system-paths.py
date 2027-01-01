#!/usr/bin/env python3
"""The code names the system folders /etc/osmund, /usr/share/osmund and /usr/local/lib/osmund.

People's own config files still name the obuntu ones, so whatever looks for a line in those files
has to know both, or it adds the line again. Exceptions to the first rule are listed with the reason.
"""
import os
import pathlib
import re
import subprocess
import tempfile
import unittest

LINUX = pathlib.Path(__file__).resolve().parents[1]
OVERLAY = LINUX / "overlay"
LEGACY = re.compile(r"(?<![\w.})\]*%-])(?:/usr/share|/usr/local/lib|/etc)/obuntu(?![\w-])(?!\.)")
ALLOWED = (
    ("", re.compile(r"/usr/share/obuntu/quickshell")),             # a running shell is only found by the path it was started with
    ("", re.compile(r"pkexec|exec\.path")),                        # polkit compares the real path
    ("etc/apparmor.d/", re.compile("")),                           # so does AppArmor
    ("usr/share/obuntu/migrations/", re.compile("")),              # they edit files written by older versions
    ("", re.compile(r"osmund")),                                   # names both on purpose
)
READS_BOTH = {                                                     # osmund first, then the old folder
    "usr/local/bin/obuntu-flea-setup", "usr/local/bin/obuntu-theme-set", "usr/local/bin/osmund-layout",
    "usr/local/bin/osmund-mcp-router", "usr/local/lib/obuntu/sh/common.sh", "usr/local/lib/obuntu/sh/migrate-apt-domain.sh",
}


class SystemPaths(unittest.TestCase):
    def test_no_new_use_of_the_old_system_folders(self):
        found = []
        for f in sorted(OVERLAY.rglob("*")):
            rel = f.relative_to(OVERLAY).as_posix()
            if not f.is_file() or f.is_symlink() or rel in READS_BOTH or "__pycache__" in rel or rel.endswith("_tests.py"):
                continue
            try:
                text = f.read_text(encoding="utf-8")
            except UnicodeDecodeError:
                continue
            for n, line in enumerate(text.splitlines(), 1):
                if LEGACY.search(line) and not any(rel.startswith(p) and rx.search(line) for p, rx in ALLOWED):
                    found.append(f"{rel}:{n}: {line.strip()[:120]}")
        self.assertEqual(found, [], "use the osmund folder:\n" + "\n".join(found))

    def test_lines_already_in_a_persons_files_are_not_added_again(self):
        init = (OVERLAY / "usr/local/lib/obuntu/sh/init-user.sh").read_text()
        guard = next(ln for ln in init.splitlines() if "/shell/bashrc" in ln and "grep" in ln)
        pattern = re.search(r'grep -qE "([^"]+)"', guard).group(1)
        for name in ("osmund", "obuntu"):
            self.assertRegex(f"source /usr/share/{name}/shell/bashrc.sh", pattern)
        self.assertIn("/usr/share/osmund/shell/bashrc.sh", init)

        script = OVERLAY / "usr/share/obuntu/migrations/20261215180000-hypr-input-conf.sh"
        for name in ("osmund", "obuntu"):
            with self.subTest(name), tempfile.TemporaryDirectory() as td:
                conf = pathlib.Path(td) / "hypr/hyprland.conf"
                conf.parent.mkdir()
                before = f"source = /usr/share/{name}/hypr/input.conf\nsource = ~/.config/hypr/user.conf\n"
                conf.write_text(before)
                sysfile = pathlib.Path(td) / "input.conf"
                sysfile.touch()
                body = script.read_text().replace("sys=/usr/share/obuntu/hypr/input.conf", f"sys={sysfile}")
                subprocess.run(["bash", "-c", body], check=True, env={**os.environ, "XDG_CONFIG_HOME": td, "HOME": td})
                self.assertEqual(conf.read_text(), before)


if __name__ == "__main__":
    unittest.main()
