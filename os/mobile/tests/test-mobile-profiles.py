#!/usr/bin/env python3
"""Validate OSmund Mobile device manifests, UK payment sandbox policy, QML tokens, and theme parity."""

from __future__ import annotations

import json
import pathlib
import sys
import tomllib

REPO_ROOT = pathlib.Path(__file__).resolve().parents[3]
MOBILE_ROOT = REPO_ROOT / "os" / "mobile"
DEVICES_DIR = MOBILE_ROOT / "profiles" / "devices"
SANDBOX_TOML = MOBILE_ROOT / "profiles" / "uk-payment-sandbox.toml"
ANDROID_SANDBOX_TOML = MOBILE_ROOT / "profiles" / "android-sandbox.toml"
APP_RUNTIMES_TOML = MOBILE_ROOT / "profiles" / "app-runtimes.toml"
THEME_MANIFEST = REPO_ROOT / "core" / "themes" / "manifest.json"
SHELL_QML = MOBILE_ROOT / "shell" / "MobileShell.qml"
GLASS_RIM_QML = MOBILE_ROOT / "shell" / "MobileGlassRim.qml"
PAYMENT_QML = MOBILE_ROOT / "shell" / "PaymentSandboxCard.qml"
WM_CONF = MOBILE_ROOT / "compositor" / "osmund-wm-mobile.conf"

REQUIRED_DEVICES = [
    "google-raven.toml",
    "google-pixel-modern.toml",
    "qualcomm-fairphone5.toml",
    "linux-first-pinephonepro.toml",
    "generic-arm64-phone.toml",
]


def assert_true(cond: bool, msg: str) -> None:
    if not cond:
        raise AssertionError(msg)


def validate_themes_and_qml() -> None:
    manifest = json.loads(THEME_MANIFEST.read_text(encoding="utf-8"))
    admiralty = manifest["themes"]["osmund-admiralty"]["colors"]
    assert_true(admiralty["bg"] == "#040b1c", "canonical admiralty bg mismatch")
    assert_true(admiralty["accent"] == "#c8102e", "canonical admiralty accent mismatch")

    shell_text = SHELL_QML.read_text(encoding="utf-8")
    pay_text = PAYMENT_QML.read_text(encoding="utf-8")
    wm_text = WM_CONF.read_text(encoding="utf-8")

    for key, hex_val in admiralty.items():
        assert_true(
            hex_val in shell_text,
            f"MobileShell.qml missing canonical Admiralty token {key}={hex_val}",
        )
        assert_true(
            hex_val in pay_text,
            f"PaymentSandboxCard.qml missing canonical Admiralty token {key}={hex_val}",
        )

    assert_true("c8102eff" in wm_text, "osmund-wm-mobile.conf missing Admiralty accent border")
    assert_true("noscreenshare" in wm_text, "osmund-wm-mobile.conf missing payment noscreenshare rule")
    assert_true("vfr = true" in wm_text, "osmund-wm-mobile.conf must enable VFR for mobile battery life")
    assert_true("rounding = 22" in wm_text, "osmund-wm-mobile.conf must align with Liquid Glass radius 22")
    assert_true(GLASS_RIM_QML.is_file(), "missing Apple-grade MobileGlassRim.qml")
    for req_qml in ("LockScreen.qml", "QuickSettingsDrawer.qml", "VirtualKeyboard.qml", "AppLauncherGrid.qml"):
        qml_path = MOBILE_ROOT / "shell" / req_qml
        assert_true(qml_path.is_file(), f"missing mobile shell screen: {req_qml}")
        qml_txt = qml_path.read_text(encoding="utf-8")
        assert_true("Accessible.name:" in qml_txt, f"{req_qml} must expose semantic Accessible.name for zero-vision MCP")
        assert_true("objectName:" in qml_txt, f"{req_qml} must expose deterministic semantic objectName")
    assert_true("Accessible.name:" in shell_text, "MobileShell.qml must expose semantic Accessible.name")
    assert_true("mobile-ipc-cmd.json" in shell_text, "MobileShell.qml must wire live MCP local IPC FileView")
    assert_true("display-safe-areas.json" in shell_text, "MobileShell.qml must load shared display-safe-areas.json contract")
    assert_true("safeViewport" in shell_text, "MobileShell.qml must wrap touch UI inside safeViewport")
    assert_true("dead-zone-mask" in shell_text, "MobileShell.qml must render OLED dead-zone touch masks")
    assert_true("addreserved" in wm_text, "osmund-wm-mobile.conf must include Display Safe Area addreserved hook")
    assert_true("Accessible.name:" in pay_text, "PaymentSandboxCard.qml must expose semantic Accessible.name")
    assert_true("MobileGlassRim" in shell_text, "MobileShell.qml must render MobileGlassRim")
    assert_true("LockScreen" in shell_text, "MobileShell.qml must integrate LockScreen")
    assert_true("QuickSettingsDrawer" in shell_text, "MobileShell.qml must integrate QuickSettingsDrawer")
    assert_true("VirtualKeyboard" in shell_text, "MobileShell.qml must integrate VirtualKeyboard")
    assert_true("AppLauncherGrid" in shell_text, "MobileShell.qml must integrate AppLauncherGrid")
    assert_true("osmund-logo-dark.svg" in shell_text, "MobileShell.qml must reference canonical OSmund brand SVG")
    assert_true("obuntu" not in shell_text.lower(), "MobileShell.qml must not carry legacy obuntu branding")


def validate_device_profiles() -> None:
    manifest = json.loads(THEME_MANIFEST.read_text(encoding="utf-8"))
    valid_themes = set(manifest["themes"].keys())

    for fname in REQUIRED_DEVICES:
        path = DEVICES_DIR / fname
        assert_true(path.is_file(), f"missing device profile: {path}")
        data = tomllib.loads(path.read_text(encoding="utf-8"))

        assert_true(data["schema_version"] == "1.0.0", f"{fname}: unexpected schema_version")
        assert_true(data["budgets"]["ai_idle_ram_mb"] == 0, f"{fname}: local AI idle RAM must be 0")
        assert_true(
            0 < data["budgets"]["osmund_idle_ram_mb"] <= 400,
            f"{fname}: idle RAM budget must be <= 400 MiB",
        )
        assert_true(
            data["theme"]["default_dark"] in valid_themes
            and data["theme"]["default_light"] in valid_themes,
            f"{fname}: theme IDs must exist in core/themes/manifest.json",
        )
        assert_true(
            data["security"]["default_track"] in ("native-mainline", "native-halium"),
            f"{fname}: default_track must be Native Linux (native-mainline or native-halium), not base Android",
        )
        assert_true(
            data["security"]["default_track"] in data["security"]["supported_tracks"],
            f"{fname}: default_track must be in supported_tracks",
        )
        assert_true(
            data["nfc_payments"]["google_wallet_on_custom_avb"] is False,
            f"{fname}: honesty invariant failed — Google Wallet never works on custom AVB",
        )

    # Specific technical honesty checks on Pixel 6 Pro (raven)
    raven = tomllib.loads((DEVICES_DIR / "google-raven.toml").read_text(encoding="utf-8"))
    assert_true(raven["device"]["codename"] == "google-raven", "raven codename mismatch")
    assert_true(raven["security"]["supports_custom_avb_relock"] is True, "raven supports custom AVB")
    assert_true(raven["hardware_track_b_mainline"]["modem_5g_volte"] == "broken", "raven mainline modem must be marked broken")
    assert_true(raven["hardware_track_b_mainline"]["gpu"] == "broken", "raven mainline GPU must be marked broken")
    assert_true(raven["device"]["vendor_eol_date"] == "2026-10-31", "raven Oct 2026 EOL must be documented")


def validate_payment_sandbox() -> None:
    data = tomllib.loads(SANDBOX_TOML.read_text(encoding="utf-8"))
    assert_true(data["region"] == "GB", "UK payment sandbox must target GB")
    charter = data["attestation_charter"]
    assert_true(charter["forbid_integrity_spoofing"] is True, "must forbid integrity spoofing")
    assert_true(charter["forbid_leaked_keyboxes"] is True, "must forbid leaked keyboxes")
    assert_true(charter["forbid_unlocked_bootloader_payments"] is True, "must forbid unlocked bootloader payments")

    nfc = data["nfc_hardening"]
    assert_true(nfc["require_device_unlock"] is True, "NFC must require device unlock")
    assert_true(nfc["block_mcp_on_payment_ui"] is True, "MCP must be blocked on payment UI")

    sandbox = data["payment_profile_sandbox"]
    assert_true(sandbox["allow_contacts"] is False, "payment profile must deny contacts")
    assert_true(sandbox["allow_background_location"] is False, "payment profile must deny background location")
    assert_true(sandbox["allow_microphone"] is False, "payment profile must deny microphone")

    rails = data["rails"]
    assert_true("native-mainline" in rails["garmin_pay_direct"]["tracks"], "Garmin Pay works on Native Mainline Linux")
    assert_true("native-halium" in rails["garmin_pay_direct"]["tracks"], "Garmin Pay works on Native Halium Linux")
    assert_true("transitional-avb" in rails["curve_pay_hce"]["tracks"], "Curve Pay host HCE works on transitional-avb")
    assert_true(rails["sandbox_curve_hce_experimental"]["tracks"] == [], "Sandbox Curve HCE stays honestly experimental")
    assert_true(rails["google_wallet_stock"]["tracks"] == ["companion-locked"], "Google Wallet is companion-locked only")
    assert_true(rails["linux_neard_hce"]["tracks"] == [], "neard/libnfc EMV HCE must honestly list zero tracks")


def validate_android_sandbox() -> None:
    assert_true(ANDROID_SANDBOX_TOML.is_file(), "missing android-sandbox.toml")
    data = tomllib.loads(ANDROID_SANDBOX_TOML.read_text(encoding="utf-8"))
    assert_true(data["sandbox"]["freeze_on_background"] is True, "sandbox must freeze on background")
    zt = data["zero_trust_isolation"]
    assert_true(zt["isolated_netns"] is True, "sandbox must use isolated netns")
    assert_true(zt["mount_host_home"] is False, "sandbox must never mount host /home")
    assert_true(zt["allow_privileged_gms"] is False, "sandbox must forbid privileged GMS")
    assert_true(zt["forbid_integrity_spoofing"] is True, "sandbox must forbid Play Integrity spoofing")
    assert_true(data["nfc_bridge"]["mode"] == "disabled", "sandbox NFC passthrough defaults to disabled")


def validate_app_runtimes_and_brand() -> None:
    assert_true(APP_RUNTIMES_TOML.is_file(), "missing app-runtimes.toml")
    data = tomllib.loads(APP_RUNTIMES_TOML.read_text(encoding="utf-8"))
    assert_true(data["execution"]["cpu_emulation"] is False, "zero CPU emulation invariant failed")
    assert_true(data["execution"]["enforce_wx_memory"] is True, "W^X memory protection must be enforced")
    assert_true(data["ecosystems"]["apple_ios_aot"]["mount_host_home"] is False, "Apple AOT must not mount host /home")
    assert_true(data["ecosystems"]["apple_ios_aot"]["fairplay_drm_bypass"] is False, "DRM bypass forbidden")
    assert_true(data["ecosystems"]["android_apk_aot"]["mount_host_home"] is False, "Android AOT must not mount host /home")
    assert_true(data["ecosystems"]["android_apk_aot"]["allow_privileged_gms"] is False, "privileged GMS forbidden")
    assert_true(data["wallet"]["apple_pkpass_native"] is True, "Apple .pkpass must be native on Linux")
    assert_true(data["wallet"]["google_wallet_passes_native"] is True, "Google Wallet passes must be native on Linux")
    assert_true(data["wallet"]["forbid_integrity_spoofing"] is True, "Wallet must forbid integrity spoofing")
    brand = data["ui_brand"]
    assert_true(brand["visual_system"] == "osmund-liquid-glass", "must align with osmund-liquid-glass")
    assert_true((REPO_ROOT / brand["brand_logo_dark"]).is_file(), "missing canonical dark OSmund logo SVG")
    assert_true((REPO_ROOT / brand["brand_logo_light"]).is_file(), "missing canonical light OSmund logo SVG")


def validate_brand_and_links() -> None:
    """Enforce zero leftover obuntu.dev links or obuntu logos across os/mobile/."""
    for sub in ("shell", "compositor", "profiles", "rootfs-overlay", "image"):
        base = MOBILE_ROOT / sub
        if not base.exists():
            continue
        for p in base.rglob("*"):
            if not p.is_file():
                continue
            txt = p.read_text(encoding="utf-8", errors="ignore").lower()
            assert_true("obuntu.dev" not in txt, f"{p}: leftover obuntu.dev link forbidden")
            assert_true("obuntu-logo" not in txt, f"{p}: leftover obuntu logo forbidden")


def main() -> int:
    validate_themes_and_qml()
    validate_device_profiles()
    validate_payment_sandbox()
    validate_android_sandbox()
    validate_app_runtimes_and_brand()
    validate_brand_and_links()
    print("OK: OSmund Mobile Native-Linux profiles, zero-emulation Apple/Android AOT, Liquid Glass brand parity, and Wallet specs validated.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
