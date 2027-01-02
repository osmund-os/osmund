#!/usr/bin/env python3
"""Unit tests for OSmund for Windows (`os/windows/`) inside `osmund-os/osmund`:
manifests, safety guards, shared `core/ui/quickshell/` & `core/themes/` 1:1 wiring
(zero manual sync scripts), `osmund-win` + `obuntu-win` alias migration, zero `dyn`
enforcement, PowerShell StrictMode safety, and native Rust workspace tests (`-D warnings`).
"""
from __future__ import annotations

import json
import os
import pathlib
import re
import shutil
import subprocess
import unittest

OS_WIN_ROOT = pathlib.Path(__file__).resolve().parents[1]
REPO_ROOT = OS_WIN_ROOT.parents[1]
WIN_ROOT = OS_WIN_ROOT / "windows"
MANIFESTS = WIN_ROOT / "manifests"
CORE_QS = REPO_ROOT / "core" / "ui" / "quickshell"
CORE_WIN_THEMES = REPO_ROOT / "core" / "themes" / "windows" / "osmund-themes.json"


class OsmundWindowsTests(unittest.TestCase):
    def test_required_files_and_shared_core_quickshell_exist(self) -> None:
        expected = [
            OS_WIN_ROOT / "README.md",
            OS_WIN_ROOT / "PRIVACY.md",
            OS_WIN_ROOT / "scripts/osmund-windows.ps1",
            OS_WIN_ROOT / "scripts/obuntu-windows.ps1",
            OS_WIN_ROOT / "scripts/rollback-osmund-windows.ps1",
            OS_WIN_ROOT / "scripts/build-osmund-windows.sh",
            OS_WIN_ROOT / "scripts/build-obuntu-windows.sh",
            WIN_ROOT / "manifests/bloat-appx.json",
            WIN_ROOT / "manifests/services.json",
            WIN_ROOT / "manifests/privacy-policies.json",
            WIN_ROOT / "manifests/ceplus-hardening.json",
            WIN_ROOT / "manifests/packages.json",
            WIN_ROOT / "modules/Snapshot.psm1",
            WIN_ROOT / "modules/Debloat.psm1",
            WIN_ROOT / "modules/PrivacyAndSecurity.psm1",
            WIN_ROOT / "modules/Desktop.psm1",
            WIN_ROOT / "modules/ThemeSync.psm1",
            WIN_ROOT / "flea/PORTING-PLAN.md",
            WIN_ROOT / "scripts/build-slim-iso.ps1",
            WIN_ROOT / "scripts/run-win-vm.sh",
            WIN_ROOT / "themes/themes.json",
            OS_WIN_ROOT / "upstream/SOURCE.json",
            OS_WIN_ROOT / "upstream/hypr/hyprland.conf",
            OS_WIN_ROOT / "upstream/menu/obuntu-menu.json",
            # Canonical shared Quickshell consumed 1:1 from core/ui/quickshell/ (zero copies!)
            CORE_QS / "shell.qml",
            CORE_QS / "security-center.qml",
            CORE_QS / "theme/Theme.qml",
            CORE_QS / "panels/TopBar.qml",
            CORE_QS / "panels/Dock.qml",
            CORE_QS / "overlays/SecurityCenter.qml",
            CORE_QS / "overlays/ComputerOverlay.qml",
            CORE_WIN_THEMES,
            # Rust workspace & shared trait wiring
            OS_WIN_ROOT / "rust/obuntu-win/Cargo.toml",
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-core/src/lib.rs",
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-core/src/osmund_adapter.rs",
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-core/src/ai_control.rs",
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-core/src/browsers.rs",
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-core/src/driver_prune.rs",
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-core/src/flea_compat.rs",
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-core/src/linux_compat.rs",
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-core/src/ntfs_index.rs",
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-core/src/obuntu_config.rs",
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-core/src/plugins.rs",
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-core/src/qml_bridge.rs",
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-core/src/redact.rs",
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-core/src/replacements.rs",
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-core/src/simd_ops.rs",
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-core/src/subsystems.rs",
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-core/src/updates.rs",
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-core/src/win_phase5_core.rs",
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-core/src/win_utils.rs",
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-core/src/wm_config.rs",
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-wm/src/win_wm.rs",
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-shell/src/win_shell.rs",
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-shell/src/greeter.rs",
            OS_WIN_ROOT / "windows/greeter/ObuntuCredentialProvider/ObuntuCredentialProvider.cpp",
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-files/src/win_gui.rs",
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win/src/main.rs",
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win/src/bin/osmund_compat.rs",
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win/src/bin/obuntu_win_compat.rs",
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-core/examples/bench_hotpaths.rs",
            REPO_ROOT / ".github/workflows/ci-windows.yml",
            REPO_ROOT / ".github/workflows/release-windows.yml",
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win/src/win_ai.rs",
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win/src/win_index.rs",
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win/src/win_linux.rs",
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win/src/win_ops.rs",
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win/src/win_phase4.rs",
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win/src/win_phase5.rs",
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win/src/win_qml_bridge.rs",
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win/src/win_sys.rs",
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win/src/win_update.rs",
            OS_WIN_ROOT / "docs/OBUNTU-WINDOWS.md",
            OS_WIN_ROOT / "docs/OSMUND-REBRAND-PLAN.md",
            OS_WIN_ROOT / "docs/REBOOTLESS-PATCHING.md",
            OS_WIN_ROOT / "docs/RUST-SUBSYSTEMS-AND-EXTREME-SLIM-PLAN.md",
            # OSmund packaging + backward-compat shims
            OS_WIN_ROOT / "packaging/shims/osmund.cmd",
            OS_WIN_ROOT / "packaging/shims/obuntu-win.cmd",
            OS_WIN_ROOT / "packaging/inno/osmund-windows.iss",
            OS_WIN_ROOT / "packaging/inno/obuntu-windows.iss",
            OS_WIN_ROOT / "packaging/dsc/osmund.dsc.yaml",
            OS_WIN_ROOT / "packaging/winget/OSmund.OSmund.yaml",
            OS_WIN_ROOT / "packaging/winget/OSmund.OSmund.installer.yaml",
            OS_WIN_ROOT / "packaging/winget/OSmund.OSmund.locale.en-US.yaml",
            OS_WIN_ROOT / "packaging/winget/OSmund.OSmundForWindows.yaml",
            OS_WIN_ROOT / "packaging/winget/OSmund.OSmundForWindows.installer.yaml",
            OS_WIN_ROOT / "packaging/winget/OSmund.OSmundForWindows.locale.en-US.yaml",
            OS_WIN_ROOT / "packaging/winget/Obuntu.ObuntuWindows.yaml",
        ]
        for path in expected:
            self.assertTrue(path.is_file(), f"Missing required file: {path}")

    def test_zero_manual_sync_scripts_and_zero_duplicate_quickshell(self) -> None:
        self.assertFalse(
            (OS_WIN_ROOT / "upstream/quickshell").exists(),
            "os/windows/upstream/quickshell must not exist; consume core/ui/quickshell/ directly",
        )
        self.assertFalse(
            (OS_WIN_ROOT / "scripts/sync-from-obuntu.py").exists(),
            "Manual sync-from-obuntu.py script must not exist inside monorepo",
        )
        self.assertFalse(
            (WIN_ROOT / "scripts/sync-themes.py").exists(),
            "Manual sync-themes.py script must not exist inside monorepo",
        )

    def test_zero_dyn_dispatch_in_windows_rust_crates(self) -> None:
        dyn_re = re.compile(r"(^|[^A-Za-z0-9_])dyn\s+")
        rust_root = OS_WIN_ROOT / "rust"
        for rs in rust_root.rglob("*.rs"):
            for idx, line in enumerate(rs.read_text(encoding="utf-8").splitlines(), start=1):
                code = line.split("//", 1)[0]
                self.assertIsNone(
                    dyn_re.search(code),
                    f"Dynamic dispatch 'dyn' forbidden in os/windows/rust: {rs}:{idx}: {line}",
                )

    def test_appx_never_removes_protected_packages(self) -> None:
        data = json.loads((MANIFESTS / "bloat-appx.json").read_text(encoding="utf-8"))
        protected = [p.lower() for p in data["protected_never_remove"]]
        self.assertIn("microsoft.sechealthui", protected)
        self.assertIn("microsoft.vclibs", protected)
        self.assertIn("microsoft.windowsappruntime", protected)

        for cat_name, cat in data["categories"].items():
            for pkg in cat["packages"]:
                low = pkg.lower()
                for guard in protected:
                    self.assertNotIn(
                        guard,
                        low,
                        f"Removable AppX '{pkg}' in '{cat_name}' collides with protected guard '{guard}'",
                    )

    def test_services_never_touch_critical_security_or_update_services(self) -> None:
        data = json.loads((MANIFESTS / "services.json").read_text(encoding="utf-8"))
        protected = {s.lower() for s in data["protected_never_touch"]}
        for critical in (
            "wuauserv",
            "usosvc",
            "windefend",
            "mpssvc",
            "bdesvc",
            "securityhealthservice",
            "trustedinstaller",
            "clipsvc",
            "webthreatdefsvc",
        ):
            self.assertIn(critical, protected, f"Critical service {critical} must be protected")

        for svc in data["services"]:
            self.assertNotIn(svc["name"].lower(), protected)
            self.assertIn(svc["target_startup"], ("Disabled", "Manual"))

        prot_al = {a.lower() for a in data.get("protected_autologgers", [])}
        self.assertIn("defenderapilogger", prot_al)
        self.assertIn("eventlog-security", prot_al)
        for al in data.get("safe_autologgers_disable", []):
            self.assertNotIn(al.lower(), prot_al)

        waste = {p.lower() for p in data.get("ram_waste_processes_kill_in_shell_replace", [])}
        for must_kill in ("explorer", "searchhost", "widgets", "msedgewebview2", "onedrive"):
            self.assertIn(must_kill, waste)

    def test_themes_match_core_osmund_palettes_and_privacy_optouts_present(self) -> None:
        themes = json.loads((WIN_ROOT / "themes/themes.json").read_text(encoding="utf-8"))
        core_themes = json.loads(CORE_WIN_THEMES.read_text(encoding="utf-8"))
        self.assertGreaterEqual(themes["count"], 29)
        self.assertIn("obuntu-obsidian", themes["themes"])
        for tid in ("osmund-admiralty", "osmund-dover-chalk"):
            self.assertIn(tid, themes["themes"])
            self.assertEqual(
                themes["themes"][tid]["colors"],
                core_themes["themes"][tid]["colors"],
                f"Windows theme '{tid}' drifted from core/themes/windows/osmund-themes.json",
            )

        privacy = json.loads((MANIFESTS / "privacy-policies.json").read_text(encoding="utf-8"))
        self.assertGreaterEqual(len(privacy["cli_env_optouts"]), 17)

    def test_rust_workspace_unit_tests_pass_with_deny_warnings(self) -> None:
        rust_ws = OS_WIN_ROOT / "rust/obuntu-win"
        env = dict(os.environ)
        env["RUSTFLAGS"] = "-D warnings"
        cargo_bin = shutil.which("cargo")
        if not cargo_bin:
            self.skipTest("cargo toolchain not installed in this container")
        cargo_home = pathlib.Path(cargo_bin).resolve().parents[1]
        if cargo_home.name == ".cargo":
            env.setdefault("CARGO_HOME", str(cargo_home))
            rustup_home = cargo_home.parent / ".rustup"
            if rustup_home.is_dir():
                env.setdefault("RUSTUP_HOME", str(rustup_home))
        res = subprocess.run(
            ["cargo", "test", "--workspace", "--all-targets"],
            cwd=rust_ws,
            env=env,
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(res.returncode, 0, f"Rust workspace tests failed:\n{res.stdout}\n{res.stderr}")

    def test_ceplus_manifest_and_packages_schema(self) -> None:
        ce = json.loads((MANIFESTS / "ceplus-hardening.json").read_text(encoding="utf-8"))
        ids = {r["id"] for r in ce["registry_hardening"]}
        for req in ("uac-secure-desktop", "disable-autorun", "disable-smbv1", "defender-pua"):
            self.assertIn(req, ids)

        pkgs = json.loads((MANIFESTS / "packages.json").read_text(encoding="utf-8"))["packages"]
        for req in ("windows-terminal", "ripgrep", "fd"):
            self.assertIn(req, pkgs)
            self.assertTrue(pkgs[req]["winget_id"])

    def test_powershell_scripts_safety_and_no_iso_redistribution(self) -> None:
        entry = (OS_WIN_ROOT / "scripts/obuntu-windows.ps1").read_text(encoding="utf-8")
        for required_flag in ("-DryRun", "-Restore", "-RestoreShell", "-Audit", "-BackupOnly"):
            self.assertIn(required_flag.lstrip("-"), entry)

        ps_files = (
            list(WIN_ROOT.rglob("*.ps1"))
            + list(WIN_ROOT.rglob("*.psm1"))
            + list((OS_WIN_ROOT / "scripts").glob("*.ps1"))
            + list((OS_WIN_ROOT / "packaging").rglob("*.ps1"))
        )
        for ps in ps_files:
            text = ps.read_text(encoding="utf-8")
            self.assertIn("Set-StrictMode -Version Latest", text, f"{ps} missing StrictMode")
            self.assertNotRegex(
                text,
                r"https?://[^\s\"']+\.iso\b",
                f"{ps} must never hardcode or redistribute a Windows ISO URL",
            )

    def test_osmund_brand_inno_winget_and_compat_aliases(self) -> None:
        for brand_file in ("packaging/brand.json", "packaging/brand.osmund.json"):
            brand_path = OS_WIN_ROOT / brand_file
            self.assertTrue(brand_path.is_file(), f"{brand_file} missing")
            brand = json.loads(brand_path.read_text(encoding="utf-8"))
            self.assertEqual(brand["package_identifier"], "OSmund.OSmund")
            self.assertEqual(brand["primary_exe"], "osmund-win.exe")
            self.assertEqual(brand["legacy_alias_exe"], "obuntu-win.exe")
            for key in (
                "app_name",
                "short_name",
                "publisher",
                "package_identifier",
                "install_dir_name",
                "installer_base_prefix",
                "app_guid",
                "privacy_url",
                "store_switches",
                "azure_trusted_signing",
            ):
                self.assertIn(key, brand, f"{brand_file} missing {key}")

        iss = (OS_WIN_ROOT / "packaging/inno/osmund-windows.iss").read_text(encoding="utf-8")
        for req in (
            "#ifndef MyAppName",
            "#ifndef MyInstallerPrefix",
            "osmund-wm-win.exe",
            "osmund-shell.exe",
            "osmund-win-shell.exe",
            "osmund-win.exe",
            "osmund.exe",
            "obuntu-win.exe",
            "flea-gui.exe",
            "osmund-win-files.exe",
            "rollback-osmund-windows.ps1",
            "RestoreWinlogonShellSafe",
            "OSmundCredentialProvider.dll",
            r"core\brand\icons\osmund.ico",
            r"..\..\..\..\core\ui\quickshell\*",
            "skipifsilent",
            "greeter uninstall",
            "shell restore",
        ):
            self.assertIn(req, iss, f"Inno Setup OSmund / Store hook missing: {req}")

        rollback_ps1 = (OS_WIN_ROOT / "scripts/rollback-osmund-windows.ps1").read_text(encoding="utf-8")
        for req in (
            "Set-StrictMode -Version Latest",
            "explorer.exe",
            "osmund-wm-win",
            "osmund-shell",
            "osmund-win-shell",
            "osmund-win-wm.exe",
            "Winlogon",
            "AutoRestartShell",
            "Test-IsAdmin",
            '-Mode',
        ):
            self.assertIn(req, rollback_ps1, f"rollback-osmund-windows.ps1 missing {req}")

        readme = (OS_WIN_ROOT / "README.md").read_text(encoding="utf-8")
        for req in (
            "osmund-wm-win.exe",
            "osmund-shell.exe",
            "osmund-win-shell.exe",
            "flea-gui.exe",
            "osmund-win-files.exe",
            "--ipc-token",
            "osmund pqc apply|status",
            "osmund audit --pqc",
            "osmund audit --ce-plus",
            "osmund privacy",
            "flea-layout.json",
            "Crash-to-Explorer",
            "rollback-osmund-windows.ps1",
        ):
            self.assertIn(req, readme, f"os/windows/README.md missing documentation for: {req}")

        winget_inst = (
            OS_WIN_ROOT / "packaging/winget/OSmund.OSmund.installer.yaml"
        ).read_text(encoding="utf-8")
        for cmd in ("osmund-win", "osmund", "obuntu-win"):
            self.assertIn(f"  - {cmd}", winget_inst)

        # Ensure WinGet locale YAML never emits unquoted ": " mapping values (breaks `winget validate`)
        for yml_path in (OS_WIN_ROOT / "packaging/winget").glob("*.yaml"):
            text = yml_path.read_text(encoding="utf-8")
            for lineno, line in enumerate(text.splitlines(), start=1):
                if line.startswith("ShortDescription:"):
                    val = line.split(":", 1)[1].strip()
                    if ": " in val:
                        self.assertTrue(
                            (val.startswith('"') and val.endswith('"'))
                            or (val.startswith("'") and val.endswith("'")),
                            f"{yml_path}:{lineno} has unquoted ': ' in ShortDescription",
                        )
            try:
                import yaml  # type: ignore[import-untyped]
            except ImportError:
                pass
            else:
                parsed = yaml.safe_load(text)
                self.assertIsInstance(parsed, dict, f"{yml_path} did not parse to a YAML mapping")

        store_ps1 = (OS_WIN_ROOT / "packaging/store/build-store-release.ps1").read_text(encoding="utf-8")
        self.assertIn("Format-YamlDoubleQuoted", store_ps1)
        self.assertIn("ShortDescription: $ShortDescYaml", store_ps1)
        self.assertIn("releases/download/windows-v$Version/", store_ps1)
        self.assertIn("OSmundCredentialProvider.dll", store_ps1)

        menu_txt = (OS_WIN_ROOT / "upstream/menu/obuntu-menu.json").read_text(encoding="utf-8")
        self.assertNotIn("https://obuntu.dev", menu_txt, "Legacy obuntu.dev URL still in obuntu-menu.json")
        self.assertIn("https://osmund.uk", menu_txt)

    def test_custom_login_greeter_and_fast_boot_optimizations(self) -> None:
        cp_cpp = (
            WIN_ROOT / "greeter/ObuntuCredentialProvider/ObuntuCredentialProvider.cpp"
        ).read_text(encoding="utf-8")
        cp_code = "\n".join(line.split("//", 1)[0] for line in cp_cpp.splitlines())
        self.assertNotIn(
            "std::sqrt",
            cp_code,
            "ObuntuCredentialProvider.cpp must use squared-distance arithmetic (zero std::sqrt)",
        )
        self.assertIn("theme.ini", cp_cpp, "Credential Provider must sync active theme via theme.ini")
        self.assertIn(r"ProgramData\\OSmund\\greeter\\theme.ini", cp_cpp)
        self.assertIn("CredPackAuthenticationBufferW", cp_cpp)
        cp_cmake = (
            WIN_ROOT / "greeter/ObuntuCredentialProvider/CMakeLists.txt"
        ).read_text(encoding="utf-8")
        self.assertIn('OUTPUT_NAME "OSmundCredentialProvider"', cp_cmake)
        self.assertTrue((REPO_ROOT / "core/brand/icons/osmund.ico").is_file())

        shell_main = (
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-shell/src/main.rs"
        ).read_text(encoding="utf-8")
        self.assertIn("--greeter", shell_main)
        self.assertIn("--lock", shell_main)
        self.assertNotIn(
            'let eco_qos = matches!(mode, "--wallpaper" | "--supervisor")',
            shell_main,
            "Supervisor must NEVER run under EcoQoS during post-logon handoff",
        )

        boot_rs = (
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-core/src/boot_greeter.rs"
        ).read_text(encoding="utf-8")
        for key in ("OSMUND_FAST_LOGIN_POLICIES", "SyncForegroundPolicy", "WaitForNetwork", "DelayedDesktopSwitchTimeout"):
            self.assertIn(key, boot_rs)

    def test_zero_redundant_runtime_embedded_json_reparses(self) -> None:
        emb_re = re.compile(
            r"\b(ThemeCatalog|ServicesManifest|BloatAppxManifest|PrivacyManifest|CePlusManifest)::embedded\(\)"
        )
        rust_ws = OS_WIN_ROOT / "rust/obuntu-win"
        for crate in ("obuntu-win", "obuntu-win-shell", "obuntu-win-wm", "obuntu-win-files"):
            for rs in (rust_ws / crate / "src").rglob("*.rs"):
                for idx, line in enumerate(rs.read_text(encoding="utf-8").splitlines(), start=1):
                    code = line.split("//", 1)[0]
                    self.assertIsNone(
                        emb_re.search(code),
                        f"Use OnceLock ::shared() instead of ::embedded() at {rs}:{idx}: {line}",
                    )

    def test_shell_layout_adapter_and_windows_11_preset(self) -> None:
        win11_json = REPO_ROOT / "core/layouts/windows-11.json"
        self.assertTrue(win11_json.is_file(), "core/layouts/windows-11.json missing")
        win11 = json.loads(win11_json.read_text(encoding="utf-8"))
        self.assertEqual(win11["id"], "windows-11")
        self.assertEqual(win11["bar"], "bottom")
        self.assertEqual(win11["bar_height_px"], 48)
        self.assertEqual(win11["taskbar"], "centered")
        self.assertEqual(win11["dock"], "hidden")
        self.assertEqual(win11["window_layout"], "freedom")

        adapter_rs = (
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-core/src/osmund_adapter.rs"
        ).read_text(encoding="utf-8")
        self.assertIn("impl ShellLayoutAdapter for WindowsOsAdapter", adapter_rs)
        self.assertIn("compute_workarea_insets", adapter_rs)
        self.assertIn("wm_layout_mode_for_spec", adapter_rs)

        main_rs = (
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win/src/main.rs"
        ).read_text(encoding="utf-8")
        self.assertIn('"layout" =>', main_rs)
        self.assertIn("osmund-win layout list|current|set", main_rs)

        ops_rs = (
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win/src/win_ops.rs"
        ).read_text(encoding="utf-8")
        self.assertIn("pub fn apply_layout_live", ops_rs)
        self.assertIn("apply_layout_with_package_report", ops_rs)
        self.assertIn("SPI_SETWORKAREA", ops_rs)
        self.assertIn("sync_modular_layout_packages", adapter_rs)
        self.assertIn("osmund-layout-windows", adapter_rs)
        self.assertIn("osmund-layout-macos", adapter_rs)

    def test_zero_vision_semantic_ui_and_native_mcp(self) -> None:
        sem_rs = (
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-core/src/semantic_ui.rs"
        ).read_text(encoding="utf-8")
        self.assertIn("#![forbid(unsafe_code)]", sem_rs)
        self.assertIn("osmund.semantic-ui/v1", sem_rs)
        self.assertIn("osmund-semantic-ui", sem_rs)
        self.assertIn("TakeoverGate", sem_rs)
        self.assertIn("redact_pii", sem_rs)
        self.assertIn("impl SemanticUiBackend for WindowsSemanticUiBackend", sem_rs)
        self.assertIn("serve_semantic_mcp_stdio", sem_rs)
        for tool in (
            '"observe"',
            '"find"',
            '"click"',
            '"right_click"',
            '"hover"',
            '"type"',
            '"key"',
            '"scroll"',
            '"focus"',
            '"set_prop"',
            '"ipc_call"',
            '"set_layout"',
        ):
            self.assertIn(tool, sem_rs, f"semantic_ui.rs missing canonical tool {tool}")

        win_ai_rs = (
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win/src/win_ai.rs"
        ).read_text(encoding="utf-8")
        self.assertIn("pub fn observe_semantic_tree", win_ai_rs)
        self.assertIn("pub fn dispatch_semantic_ipc_call", win_ai_rs)
        self.assertIn("pub fn apply_semantic_set_prop", win_ai_rs)
        self.assertIn("content-length:", win_ai_rs)

        shell_rs = (
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-shell/src/win_shell.rs"
        ).read_text(encoding="utf-8")
        self.assertIn("spawn_semantic_ui_pipe_server", shell_rs)

    def test_display_safe_area_and_dead_zone_workaround(self) -> None:
        sa_rs = (
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-core/src/display_safe_area.rs"
        ).read_text(encoding="utf-8")
        self.assertIn("#![forbid(unsafe_code)]", sa_rs)
        self.assertIn("display-safe-areas.json", sa_rs)
        self.assertIn("MIN_USABLE_WIDTH: i32 = 320", sa_rs)
        self.assertIn("MIN_USABLE_HEIGHT: i32 = 240", sa_rs)
        self.assertIn("pub fn usable_rect", sa_rs)

        wm_rs = (
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-wm/src/win_wm.rs"
        ).read_text(encoding="utf-8")
        self.assertIn("compute_monitor_safe_work_rect", wm_rs)

        ops_rs = (
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win/src/win_ops.rs"
        ).read_text(encoding="utf-8")
        self.assertIn("pub fn apply_display_safe_area_live", ops_rs)
        self.assertIn("reset_windows_workarea_full", ops_rs)

        p4_rs = (
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win/src/win_phase4.rs"
        ).read_text(encoding="utf-8")
        self.assertIn('"safe-area"', p4_rs)
        self.assertIn("qs://safearea/toggle", p4_rs)

        shell_rs = (
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-shell/src/win_shell.rs"
        ).read_text(encoding="utf-8")
        self.assertIn("pub fn run_safe_area_mask", shell_rs)

    def test_fast_windows_app_search_and_linux_menu_visual_parity(self) -> None:
        menu_qml = (
            REPO_ROOT / "core/ui/quickshell/overlays/MenuOverlay.qml"
        ).read_text(encoding="utf-8")
        self.assertIn(
            "surfaceFormat.opaque: false",
            menu_qml,
            "MenuOverlay.qml must set surfaceFormat.opaque: false so Windows renders a floating Liquid Glass card instead of a black backdrop",
        )
        self.assertIn("function isInstallAction", menu_qml)
        self.assertIn("function hasInstallIntent", menu_qml)
        self.assertIn("installed-apps.json", menu_qml)
        self.assertIn("launch-app", menu_qml)

        win_idx_rs = (
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win/src/win_app_index.rs"
        ).read_text(encoding="utf-8")
        for needle in (
            "scan_start_menu",
            "scan_uwp_apps",
            "scan_app_paths",
            "scan_local_programs",
            "scan_desktop_and_pinned",
            "scan_path_gui_tools",
            "shell:AppsFolder",
            "spawn_async_app_index_refresh",
        ):
            self.assertIn(needle, win_idx_rs)

        shell_rs = (
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-shell/src/win_shell.rs"
        ).read_text(encoding="utf-8")
        self.assertIn("load_indexed_app_palette_items", shell_rs)
        self.assertIn("search_palette_with_frecency", shell_rs)
        self.assertIn("spawn_async_app_index_refresh", shell_rs)

    def test_zero_injection_flea_file_picker_redirector(self) -> None:
        picker_rs = (
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-core/src/flea_picker.rs"
        ).read_text(encoding="utf-8")
        self.assertIn("#![forbid(unsafe_code)]", picker_rs)
        self.assertIn("classify_windows_dialog", picker_rs)
        self.assertIn("format_win32_file_dialog_edit_text", picker_rs)

        wm_rs = (
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-wm/src/win_wm.rs"
        ).read_text(encoding="utf-8")
        self.assertIn("maybe_intercept_file_dialog", wm_rs)
        self.assertIn("DIALOG_CLS", wm_rs)

        files_main = (
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-files/src/main.rs"
        ).read_text(encoding="utf-8")
        self.assertIn('"--pick"', files_main)

        cli_main = (
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win/src/main.rs"
        ).read_text(encoding="utf-8")
        self.assertIn('"dialog-picker"', cli_main)
        self.assertIn('"pick-file"', cli_main)

    def test_aero_shake_and_linux_parity_ui_toggles(self) -> None:
        cfg_rs = (
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-core/src/obuntu_config.rs"
        ).read_text(encoding="utf-8")
        for needle in (
            "pub show_layout: bool",
            "pub show_workspaces: Option<bool>",
            "pub fn effective_show_workspaces",
            "pub struct WindowGesturesConfig",
            "pub struct TitlebarUiConfig",
            "pub struct AeroShakeDetector",
            "window-gestures.json",
        ):
            self.assertIn(needle, cfg_rs)

        wm_rs = (
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-wm/src/win_wm.rs"
        ).read_text(encoding="utf-8")
        self.assertIn("EVENT_OBJECT_LOCATIONCHANGE", wm_rs)
        self.assertIn("execute_aero_shake", wm_rs)
        self.assertIn("WmCommand::AeroShake", wm_rs)

        shell_rs = (
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-shell/src/win_shell.rs"
        ).read_text(encoding="utf-8")
        self.assertIn("Show Window Layout Indicator", shell_rs)
        self.assertIn("Aero Shake (Shake to Minimize Others)", shell_rs)
        self.assertIn("Edge Snap (Drag to Screen Edge)", shell_rs)
        self.assertIn("Use Spacedock (Switch OSmund / Spacedock)", shell_rs)

    def test_spacedock_windows_host_and_flea_plugins_osmund_rebrand(self) -> None:
        sd_qml = (
            REPO_ROOT / "core/ui/quickshell/spacedock/shell.qml"
        ).read_text(encoding="utf-8")
        self.assertIn('import "Commons" as Commons', sd_qml)
        self.assertIn("function fileUrl(", sd_qml)

        pv_qml = (
            REPO_ROOT / "core/ui/quickshell/spacedock/AppWindowPreview.qml"
        ).read_text(encoding="utf-8")
        self.assertIn('import "Commons" as Commons', pv_qml)

        dock_qml = (
            REPO_ROOT / "core/ui/quickshell/panels/Dock.qml"
        ).read_text(encoding="utf-8")
        self.assertIn("nativeSpacedockMode", dock_qml)
        self.assertIn("isWindowsHost || dockStyle !== \"spacedock\"", dock_qml)

        bridge_rs = (
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win/src/win_qml_bridge.rs"
        ).read_text(encoding="utf-8")
        self.assertIn("fn handle_obuntu_spacedock", bridge_rs)
        self.assertIn("native-windows-dock", bridge_rs)

        plugins_dir = OS_WIN_ROOT / "upstream/flea/plugins"
        for legacy in ("obuntu.tailscale", "obuntu.appimage", "obuntu.android"):
            self.assertFalse((plugins_dir / legacy).exists(), f"Legacy plugin {legacy} must be rebranded")
        for plugin_id in ("osmund.tailscale", "osmund.appimage", "osmund.android"):
            mf_path = plugins_dir / plugin_id / "manifest.json"
            self.assertTrue(mf_path.is_file(), f"Missing {mf_path}")
            mf = json.loads(mf_path.read_text(encoding="utf-8"))
            self.assertEqual(mf["id"], plugin_id)
            self.assertEqual(mf["author"], "OSmund")
            self.assertTrue(mf["name"].startswith("OSmund "))

    def test_real_flea_gui_discovery_wired_everywhere(self) -> None:
        theme_rs = (
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-core/src/theme.rs"
        ).read_text(encoding="utf-8")
        self.assertIn("pub fn find_flea_gui_exe()", theme_rs)
        self.assertIn("pub fn resolve_files_gui_exe()", theme_rs)

        for rel in (
            "rust/obuntu-win/obuntu-win-wm/src/win_wm.rs",
            "rust/obuntu-win/obuntu-win-shell/src/win_shell.rs",
            "rust/obuntu-win/obuntu-win/src/win_qml_bridge.rs",
            "rust/obuntu-win/obuntu-win/src/win_ops.rs",
            "rust/obuntu-win/obuntu-win/src/win_linux.rs",
            "rust/obuntu-win/obuntu-win/src/win_ai.rs",
        ):
            src = (OS_WIN_ROOT / rel).read_text(encoding="utf-8")
            self.assertIn(
                "resolve_files_gui_exe",
                src,
                f"{rel} must use obuntu_win_core::theme::resolve_files_gui_exe()",
            )

    def test_morphglass_windows_wm_and_overlay_wiring(self) -> None:
        mg_core = (
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-core/src/morphglass_win.rs"
        ).read_text(encoding="utf-8")
        self.assertIn("#![forbid(unsafe_code)]", mg_core)
        for needle in (
            "WindowsMorphGlassController",
            "on_drag_move",
            "on_drag_drop",
            "on_resize_shared_edge",
            "on_cluster_minimize_toggle",
        ):
            self.assertIn(needle, mg_core)

        wm_rs = (
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-wm/src/win_wm.rs"
        ).read_text(encoding="utf-8")
        for needle in (
            "Win32MorphGlassAdapter",
            "MorphGlassWmAdapter",
            'try_qs_ipc("morphglass"',
            "on_drag_move",
            "on_drag_drop",
            "on_resize_shared_edge",
            "on_cluster_minimize_toggle",
        ):
            self.assertIn(needle, wm_rs)

        shell_rs = (
            OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-shell/src/win_shell.rs"
        ).read_text(encoding="utf-8")
        self.assertIn("MorphGlass Magnetic Window Fusion", shell_rs)
        self.assertIn("DesktopEngineConfig::load", shell_rs)
        self.assertIn("wm_candidates", shell_rs)
        self.assertIn("shell_candidates", shell_rs)

    def test_windows_shell_user_visible_titles_use_osmund_brand(self) -> None:
        shell_root = OS_WIN_ROOT / "rust/obuntu-win/obuntu-win-shell/src"
        sources = {
            name: (shell_root / name).read_text(encoding="utf-8")
            for name in (
                "win_shell.rs",
                "main.rs",
                "setup_app.rs",
                "security_center.rs",
                "wallpaper.rs",
                "snip.rs",
            )
        }
        combined = "\n".join(sources.values())
        for stale in (
            '"Obuntu Launcher"',
            '"Obuntu Dock"',
            '"Obuntu Clipboard"',
            '"Obuntu Clipboard (',
            '"Obuntu Notes',
            '"Obuntu Shortcuts"',
            '"Obuntu Switcher"',
            '"Obuntu Window Switcher',
            '"Obuntu AI Control"',
            '"Obuntu OSD"',
            '"Obuntu Wallpaper"',
            '"Obuntu Capture"',
            '"Obuntu Session & Power',
            "Open Obuntu Flea",
            "Obuntu Notes & Scratchpad",
            "Explorer-Free Obuntu",
            "alongside Obuntu",
            "Hot-Swap Obuntu",
            "Obuntu / Flea",
        ):
            self.assertNotIn(stale, combined, f"stale user-visible Windows shell brand: {stale}")
        for required in (
            '"OSmund Launcher"',
            '"OSmund Dock"',
            '"OSmund Clipboard"',
            '"OSmund Notes',
            '"OSmund Shortcuts"',
            '"OSmund Switcher"',
            '"OSmund AI Control"',
            '"OSmund OSD"',
            '"OSmund Wallpaper"',
            '"OSmund Capture"',
            "OSmund Notes & Scratchpad",
        ):
            self.assertIn(required, combined, f"missing OSmund Windows shell title: {required}")
        # Internal class, mutex, and CLI names stay backward-compatible.
        self.assertIn("ObuntuPaletteClass", sources["win_shell.rs"])
        self.assertIn("ObuntuDockClass", sources["win_shell.rs"])
        self.assertIn("ObuntuClipClass", sources["win_shell.rs"])
        self.assertIn("ObuntuNotesClass", sources["win_shell.rs"])
        self.assertIn("ObuntuCheatClass", sources["win_shell.rs"])
        self.assertIn("--clipboard", sources["main.rs"])
        self.assertIn("--notes", sources["main.rs"])
        self.assertIn("--cheatsheet", sources["main.rs"])
        self.assertIn("osmund-win-shell.exe", sources["setup_app.rs"])


if __name__ == "__main__":
    unittest.main(verbosity=2)
