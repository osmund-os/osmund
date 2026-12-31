#![forbid(unsafe_code)]
//! Universal smartphone hardware profile model, built-in cross-vendor registry
//! (Native Linux FIRST across ANY phone, with Google Pixel 6 Pro `google-raven` as
//! Reference Device #1), zero-dependency TOML parser, and automatic Track classifier.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::Path;
use std::str::FromStr;

/// OSmund Mobile deployment tracks — **Native Linux is the primary OS architecture**,
/// hosting Android apps inside an inverted zero-trust sandbox (`osmund-android-sandbox`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MobileTrack {
    /// **Primary Architecture (`native-mainline`)**: Pure mainline Linux ARM64 host OS
    /// (`osmund-wm` + `osmund-shell` QML + `0 MiB` idle AI) with optional `osmund-android-sandbox`
    /// (Waydroid LXC / KVM microVM) running INSIDE Linux.
    NativeMainline,
    /// **Universal Linux Bridge (`native-halium`)**: Native OSmund ARM64 Linux host userspace
    /// (`systemd`, `osmund-wm`, `osmund-shell`, `osmund-android-sandbox`) over a thin vendor-kernel
    /// Halium/`libhybris` hardware bridge — brings Native Linux to phones lacking finished mainline drivers.
    NativeHalium,
    /// **Transitional Only (`transitional-avb`)**: Optional relocked custom-AVB hardened AOSP base
    /// with a pKVM/AVF Linux VM for hardware like Pixel 6 Pro *only* while mainline/Halium drivers are WIP
    /// or when on-phone Curve Pay Android HCE is temporarily required.
    TransitionalAvb,
    /// **Locked-Bootloader Fallback (`companion-locked`)**: Strictly for OEM phones that physically
    /// forbid bootloader unlocking, running OSmund Linux inside stock AVF / sandboxed space.
    CompanionLocked,
}

impl MobileTrack {
    pub const ALL: [MobileTrack; 4] = [
        MobileTrack::NativeMainline,
        MobileTrack::NativeHalium,
        MobileTrack::TransitionalAvb,
        MobileTrack::CompanionLocked,
    ];

    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            MobileTrack::NativeMainline => "native-mainline",
            MobileTrack::NativeHalium => "native-halium",
            MobileTrack::TransitionalAvb => "transitional-avb",
            MobileTrack::CompanionLocked => "companion-locked",
        }
    }

    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            MobileTrack::NativeMainline => {
                "Native Mainline Linux ARM64 + Sandboxed Android Layer (Primary OSmund)"
            }
            MobileTrack::NativeHalium => {
                "Native Linux Userspace over Thin Halium HAL Bridge + Sandboxed Android"
            }
            MobileTrack::TransitionalAvb => {
                "Transitional Relocked Custom-AVB Base + pKVM/AVF OSmund Linux (Temporary Bridge)"
            }
            MobileTrack::CompanionLocked => {
                "Locked-Bootloader Companion (Stock OEM + AVF OSmund Linux)"
            }
        }
    }

    #[inline]
    pub const fn is_native_linux_host(self) -> bool {
        matches!(
            self,
            MobileTrack::NativeMainline | MobileTrack::NativeHalium
        )
    }

    #[inline]
    pub const fn has_host_android_hce_runtime(self) -> bool {
        matches!(
            self,
            MobileTrack::TransitionalAvb | MobileTrack::CompanionLocked
        )
    }
}

impl fmt::Display for MobileTrack {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for MobileTrack {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "native-mainline" | "mainline" | "native" | "linux" | "1" | "track-b" | "b" => {
                Ok(MobileTrack::NativeMainline)
            }
            "native-halium" | "halium" | "2" | "track-c" | "c" => Ok(MobileTrack::NativeHalium),
            "transitional-avb" | "transitional" | "avb" | "3" | "track-a" | "a" => {
                Ok(MobileTrack::TransitionalAvb)
            }
            "companion-locked" | "companion" | "locked" | "4" | "track-d" | "d" => {
                Ok(MobileTrack::CompanionLocked)
            }
            other => Err(format!("unknown OSmund mobile track: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SocFamily {
    Tensor,
    Qualcomm,
    Rockchip,
    Exynos,
    MediaTek,
    GenericArm64,
}

impl SocFamily {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            SocFamily::Tensor => "tensor",
            SocFamily::Qualcomm => "qualcomm",
            SocFamily::Rockchip => "rockchip",
            SocFamily::Exynos => "exynos",
            SocFamily::MediaTek => "mediatek",
            SocFamily::GenericArm64 => "generic-arm64",
        }
    }
}

impl FromStr for SocFamily {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "tensor" | "gs101" | "gs201" | "zuma" => Ok(SocFamily::Tensor),
            "qualcomm" | "snapdragon" | "qcom" => Ok(SocFamily::Qualcomm),
            "rockchip" | "rk3399" | "rk3399s" => Ok(SocFamily::Rockchip),
            "exynos" | "samsung" => Ok(SocFamily::Exynos),
            "mediatek" | "dimensity" | "mtk" => Ok(SocFamily::MediaTek),
            "generic" | "generic-arm64" | "arm64" | "other" => Ok(SocFamily::GenericArm64),
            other => Err(format!("unknown SoC family: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SupportLevel {
    Full,
    Partial,
    Broken,
    Unsupported,
}

impl SupportLevel {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            SupportLevel::Full => "full",
            SupportLevel::Partial => "partial",
            SupportLevel::Broken => "broken",
            SupportLevel::Unsupported => "unsupported",
        }
    }

    #[inline]
    pub const fn is_daily_driver_ready(self) -> bool {
        matches!(self, SupportLevel::Full)
    }
}

impl FromStr for SupportLevel {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "full" | "working" => Ok(SupportLevel::Full),
            "partial" | "wip" => Ok(SupportLevel::Partial),
            "broken" | "missing" => Ok(SupportLevel::Broken),
            "unsupported" | "none" | "n/a" => Ok(SupportLevel::Unsupported),
            other => Err(format!("unknown hardware support level: {other}")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubsystemMatrix {
    pub display: SupportLevel,
    pub gpu: SupportLevel,
    pub modem_5g_volte: SupportLevel,
    pub wifi_bt: SupportLevel,
    pub cameras: SupportLevel,
    pub gps: SupportLevel,
    pub nfc: SupportLevel,
    pub audio: SupportLevel,
    pub deep_sleep: SupportLevel,
}

impl SubsystemMatrix {
    pub const fn all_full() -> Self {
        Self {
            display: SupportLevel::Full,
            gpu: SupportLevel::Full,
            modem_5g_volte: SupportLevel::Full,
            wifi_bt: SupportLevel::Full,
            cameras: SupportLevel::Full,
            gps: SupportLevel::Full,
            nfc: SupportLevel::Full,
            audio: SupportLevel::Full,
            deep_sleep: SupportLevel::Full,
        }
    }

    pub const fn all_unsupported() -> Self {
        Self {
            display: SupportLevel::Unsupported,
            gpu: SupportLevel::Unsupported,
            modem_5g_volte: SupportLevel::Unsupported,
            wifi_bt: SupportLevel::Unsupported,
            cameras: SupportLevel::Unsupported,
            gps: SupportLevel::Unsupported,
            nfc: SupportLevel::Unsupported,
            audio: SupportLevel::Unsupported,
            deep_sleep: SupportLevel::Unsupported,
        }
    }

    /// Daily-driver readiness requires working display, GPU, modem, Wi-Fi/BT, audio, and usable sleep.
    pub fn is_daily_driver_viable(&self) -> bool {
        self.display.is_daily_driver_ready()
            && self.gpu.is_daily_driver_ready()
            && matches!(
                self.modem_5g_volte,
                SupportLevel::Full | SupportLevel::Partial
            )
            && self.wifi_bt.is_daily_driver_ready()
            && self.audio.is_daily_driver_ready()
            && matches!(self.deep_sleep, SupportLevel::Full | SupportLevel::Partial)
    }

    pub fn rows(&self) -> [(&'static str, SupportLevel); 9] {
        [
            ("display", self.display),
            ("gpu", self.gpu),
            ("modem_5g_volte", self.modem_5g_volte),
            ("wifi_bt", self.wifi_bt),
            ("cameras", self.cameras),
            ("gps", self.gps),
            ("nfc", self.nfc),
            ("audio", self.audio),
            ("deep_sleep", self.deep_sleep),
        ]
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DisplaySpec {
    pub panel: String,
    pub width_px: u32,
    pub height_px: u32,
    pub scale_factor: f32,
    pub min_refresh_hz: u32,
    pub max_refresh_hz: u32,
    pub vrr_ltpo: bool,
    pub oled: bool,
    pub dp_alt_mode: bool,
    pub top_safe_inset_dp: u32,
    pub bottom_gesture_inset_dp: u32,
    /// Inset on each long side for curved/waterfall edges and rounded corners (0 = flat panel).
    pub side_edge_inset_dp: u32,
}

impl DisplaySpec {
    #[inline]
    pub fn logical_width_dp(&self) -> u32 {
        let scale = if self.scale_factor > 0.1 {
            self.scale_factor
        } else {
            2.0
        };
        ((self.width_px as f32) / scale).round() as u32
    }

    #[inline]
    pub fn logical_height_dp(&self) -> u32 {
        let scale = if self.scale_factor > 0.1 {
            self.scale_factor
        } else {
            2.0
        };
        ((self.height_px as f32) / scale).round() as u32
    }

    #[inline]
    pub fn frame_budget_ms(&self) -> f64 {
        let hz = self.max_refresh_hz.max(30) as f64;
        1000.0 / hz
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResourceBudgets {
    pub osmund_idle_ram_mb: u64,
    pub ai_idle_ram_mb: u64,
    pub ai_active_peak_ram_mb: u64,
    pub target_frame_budget_ms: f64,
    pub overnight_drain_pct_per_hour: f64,
    pub cold_boot_ms: u64,
    pub warm_vm_resume_ms: u64,
    pub max_skin_temp_c: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DeviceProfile {
    pub codename: String,
    pub display_name: String,
    pub vendor: String,
    pub soc: String,
    pub soc_family: SocFamily,
    pub ram_mb: u64,
    pub battery_mah: u32,
    /// ISO date `YYYY-MM-DD` when OEM vendor firmware updates end.
    pub vendor_eol_date: String,
    pub eol_advisory: String,
    pub display: DisplaySpec,
    pub hardware_security_module: String,
    pub supports_custom_avb_relock: bool,
    pub avb_key_partition: String,
    pub supports_pkvm_avf: bool,
    pub hardware_kill_switches: bool,
    pub default_track: MobileTrack,
    pub supported_tracks: Vec<MobileTrack>,
    pub track_a_hw: SubsystemMatrix,
    pub track_b_mainline_hw: SubsystemMatrix,
    pub mainline_kernel_package: String,
    pub nfc_controller: String,
    pub hce_capable_track_a: bool,
    pub budgets: ResourceBudgets,
}

impl DeviceProfile {
    /// Returns `true` when `current_date_iso` (`YYYY-MM-DD`) is strictly after `vendor_eol_date`.
    pub fn is_vendor_eol(&self, current_date_iso: &str) -> bool {
        !self.vendor_eol_date.is_empty() && current_date_iso > self.vendor_eol_date.as_str()
    }

    pub fn supports_track(&self, track: MobileTrack) -> bool {
        self.supported_tracks.contains(&track)
    }

    pub fn subsystem_matrix_for(&self, track: MobileTrack) -> &SubsystemMatrix {
        match track {
            MobileTrack::NativeMainline => &self.track_b_mainline_hw,
            MobileTrack::NativeHalium
            | MobileTrack::TransitionalAvb
            | MobileTrack::CompanionLocked => &self.track_a_hw,
        }
    }

    /// Reference Device #1: Google Pixel 6 Pro (`google-raven`, Tensor GS101).
    /// Target architecture is Native Linux (`native-mainline` GS101 bring-up / `native-halium` bridge)
    /// with `osmund-android-sandbox`, while honestly documenting `transitional-avb` until GS101 drivers complete.
    pub fn pixel_6_pro() -> Self {
        Self {
            codename: "google-raven".into(),
            display_name: "Google Pixel 6 Pro".into(),
            vendor: "Google".into(),
            soc: "Google Tensor GS101 (Whitechapel)".into(),
            soc_family: SocFamily::Tensor,
            ram_mb: 12_288,
            battery_mah: 5003,
            vendor_eol_date: "2026-10-31".into(),
            eol_advisory: "Google 5-year vendor firmware/baseband support ended October 2026; native GS101 mainline (linux-postmarketos-gs101) is active dev bring-up while Fairphone 5 / SHIFTphone 8 / OnePlus 6 lead daily-driver Native Linux today.".into(),
            display: DisplaySpec {
                panel: "Samsung S6E3HC3 6.7-inch LTPO OLED".into(),
                width_px: 1440,
                height_px: 3120,
                scale_factor: 3.0,
                min_refresh_hz: 10,
                max_refresh_hz: 120,
                vrr_ltpo: true,
                oled: true,
                dp_alt_mode: false,
                top_safe_inset_dp: 36,
                bottom_gesture_inset_dp: 24,
                side_edge_inset_dp: 10,
            },
            hardware_security_module: "Google Titan M2".into(),
            supports_custom_avb_relock: true,
            avb_key_partition: "avb_custom_key".into(),
            supports_pkvm_avf: true,
            hardware_kill_switches: false,
            default_track: MobileTrack::NativeMainline,
            supported_tracks: vec![
                MobileTrack::NativeMainline,
                MobileTrack::NativeHalium,
                MobileTrack::TransitionalAvb,
                MobileTrack::CompanionLocked,
            ],
            track_a_hw: SubsystemMatrix::all_full(),
            track_b_mainline_hw: SubsystemMatrix {
                display: SupportLevel::Partial,
                gpu: SupportLevel::Broken,
                modem_5g_volte: SupportLevel::Broken,
                wifi_bt: SupportLevel::Broken,
                cameras: SupportLevel::Broken,
                gps: SupportLevel::Broken,
                nfc: SupportLevel::Broken,
                audio: SupportLevel::Broken,
                deep_sleep: SupportLevel::Partial,
            },
            mainline_kernel_package: "linux-postmarketos-gs101".into(),
            nfc_controller: "STMicroelectronics ST21NFC".into(),
            hce_capable_track_a: true,
            budgets: ResourceBudgets {
                osmund_idle_ram_mb: 340,
                ai_idle_ram_mb: 0,
                ai_active_peak_ram_mb: 2200,
                target_frame_budget_ms: 8.33,
                overnight_drain_pct_per_hour: 0.90,
                cold_boot_ms: 5200,
                warm_vm_resume_ms: 250,
                max_skin_temp_c: 42,
            },
        }
    }

    /// Modern Google Pixel 8 / 9 / 10 family (Native Halium 16 / Mainline bring-up + optional Transitional AVB).
    pub fn pixel_modern() -> Self {
        Self {
            codename: "google-pixel-modern".into(),
            display_name: "Google Pixel 8 / 9 / 10 Series (Tensor G3/G4/G5)".into(),
            vendor: "Google".into(),
            soc: "Google Tensor G3 / G4 / G5".into(),
            soc_family: SocFamily::Tensor,
            ram_mb: 12_288,
            battery_mah: 5050,
            vendor_eol_date: "2031-10-31".into(),
            eol_advisory: "Active 7-year vendor firmware window; supports Native Linux via Halium 16 bridge + osmund-android-sandbox (or transitional AVB).".into(),
            display: DisplaySpec {
                panel: "LTPO Actua OLED".into(),
                width_px: 1344,
                height_px: 2992,
                scale_factor: 3.0,
                min_refresh_hz: 1,
                max_refresh_hz: 120,
                vrr_ltpo: true,
                oled: true,
                dp_alt_mode: true,
                top_safe_inset_dp: 38,
                bottom_gesture_inset_dp: 24,
                side_edge_inset_dp: 0,
            },
            hardware_security_module: "Google Titan M2".into(),
            supports_custom_avb_relock: true,
            avb_key_partition: "avb_custom_key".into(),
            supports_pkvm_avf: true,
            hardware_kill_switches: false,
            default_track: MobileTrack::NativeHalium,
            supported_tracks: vec![
                MobileTrack::NativeHalium,
                MobileTrack::NativeMainline,
                MobileTrack::TransitionalAvb,
                MobileTrack::CompanionLocked,
            ],
            track_a_hw: SubsystemMatrix::all_full(),
            track_b_mainline_hw: SubsystemMatrix {
                display: SupportLevel::Partial,
                gpu: SupportLevel::Broken,
                modem_5g_volte: SupportLevel::Broken,
                wifi_bt: SupportLevel::Broken,
                cameras: SupportLevel::Broken,
                gps: SupportLevel::Broken,
                nfc: SupportLevel::Broken,
                audio: SupportLevel::Broken,
                deep_sleep: SupportLevel::Broken,
            },
            mainline_kernel_package: "linux-postmarketos-tensor-wip".into(),
            nfc_controller: "STMicroelectronics ST21NFC".into(),
            hce_capable_track_a: true,
            budgets: ResourceBudgets {
                osmund_idle_ram_mb: 340,
                ai_idle_ram_mb: 0,
                ai_active_peak_ram_mb: 2400,
                target_frame_budget_ms: 8.33,
                overnight_drain_pct_per_hour: 0.85,
                cold_boot_ms: 4800,
                warm_vm_resume_ms: 220,
                max_skin_temp_c: 42,
            },
        }
    }

    /// Best Native Mainline Linux Daily-Driver Family: Qualcomm (Fairphone 5, SHIFTphone 8, OnePlus 6/6T).
    pub fn qualcomm_fairphone5() -> Self {
        Self {
            codename: "qualcomm-fairphone5".into(),
            display_name: "Fairphone 5 / Qualcomm Mainline Family (Adreno/Turnip)".into(),
            vendor: "Fairphone / Qualcomm Ecosystem".into(),
            soc: "Qualcomm QCM6490 (Adreno 643 / Mesa Turnip)".into(),
            soc_family: SocFamily::Qualcomm,
            ram_mb: 8_192,
            battery_mah: 4200,
            vendor_eol_date: "2031-08-31".into(),
            eol_advisory: "Flagship Native Mainline Linux target: Adreno/Turnip GPU, Wi-Fi, audio & upstream Linux kernel + Waydroid/KVM Android sandbox.".into(),
            display: DisplaySpec {
                panel: "6.46-inch 90Hz OLED".into(),
                width_px: 1224,
                height_px: 2700,
                scale_factor: 2.5,
                min_refresh_hz: 60,
                max_refresh_hz: 90,
                vrr_ltpo: false,
                oled: true,
                dp_alt_mode: true,
                top_safe_inset_dp: 34,
                bottom_gesture_inset_dp: 22,
                side_edge_inset_dp: 0,
            },
            hardware_security_module: "Qualcomm StrongBox / TEE".into(),
            supports_custom_avb_relock: true,
            avb_key_partition: "avb_custom_key".into(),
            supports_pkvm_avf: false,
            hardware_kill_switches: false,
            default_track: MobileTrack::NativeMainline,
            supported_tracks: vec![
                MobileTrack::NativeMainline,
                MobileTrack::NativeHalium,
                MobileTrack::TransitionalAvb,
                MobileTrack::CompanionLocked,
            ],
            track_a_hw: SubsystemMatrix::all_full(),
            track_b_mainline_hw: SubsystemMatrix {
                display: SupportLevel::Full,
                gpu: SupportLevel::Full,
                modem_5g_volte: SupportLevel::Partial,
                wifi_bt: SupportLevel::Full,
                cameras: SupportLevel::Partial,
                gps: SupportLevel::Partial,
                nfc: SupportLevel::Partial,
                audio: SupportLevel::Full,
                deep_sleep: SupportLevel::Partial,
            },
            mainline_kernel_package: "linux-postmarketos-qcom-sc7280".into(),
            nfc_controller: "NXP SN110T NFC".into(),
            hce_capable_track_a: true,
            budgets: ResourceBudgets {
                osmund_idle_ram_mb: 360,
                ai_idle_ram_mb: 0,
                ai_active_peak_ram_mb: 1800,
                target_frame_budget_ms: 11.11,
                overnight_drain_pct_per_hour: 1.10,
                cold_boot_ms: 6000,
                warm_vm_resume_ms: 0,
                max_skin_temp_c: 42,
            },
        }
    }

    /// Open-hardware Linux-first phones (PinePhone Pro, Librem 5, FuriPhone FLX1).
    pub fn linux_first_pinephonepro() -> Self {
        Self {
            codename: "linux-first-pinephonepro".into(),
            display_name: "PinePhone Pro / Open-Hardware Linux Phone Family".into(),
            vendor: "PINE64 / Open Hardware".into(),
            soc: "Rockchip RK3399S (ARM Mali-T860 / Panfrost)".into(),
            soc_family: SocFamily::Rockchip,
            ram_mb: 4_096,
            battery_mah: 3000,
            vendor_eol_date: "2035-12-31".into(),
            eol_advisory: "Pure mainline Linux hardware with physical kill-switches + optional frozen Waydroid sandbox.".into(),
            display: DisplaySpec {
                panel: "6.0-inch 60Hz IPS LCD".into(),
                width_px: 720,
                height_px: 1440,
                scale_factor: 2.0,
                min_refresh_hz: 60,
                max_refresh_hz: 60,
                vrr_ltpo: false,
                oled: false,
                dp_alt_mode: true,
                top_safe_inset_dp: 24,
                bottom_gesture_inset_dp: 20,
                side_edge_inset_dp: 0,
            },
            hardware_security_module: "Software LUKS2 + Optional Smartcard/OpenPGP".into(),
            supports_custom_avb_relock: false,
            avb_key_partition: "none-uboot-luks2".into(),
            supports_pkvm_avf: false,
            hardware_kill_switches: true,
            default_track: MobileTrack::NativeMainline,
            supported_tracks: vec![MobileTrack::NativeMainline],
            track_a_hw: SubsystemMatrix::all_unsupported(),
            track_b_mainline_hw: SubsystemMatrix {
                display: SupportLevel::Full,
                gpu: SupportLevel::Full,
                modem_5g_volte: SupportLevel::Full,
                wifi_bt: SupportLevel::Full,
                cameras: SupportLevel::Partial,
                gps: SupportLevel::Full,
                nfc: SupportLevel::Unsupported,
                audio: SupportLevel::Full,
                deep_sleep: SupportLevel::Partial,
            },
            mainline_kernel_package: "linux-postmarketos-rockchip".into(),
            nfc_controller: "None (Use Decoupled EMV Wearable or Physical Card)".into(),
            hce_capable_track_a: false,
            budgets: ResourceBudgets {
                osmund_idle_ram_mb: 320,
                ai_idle_ram_mb: 0,
                ai_active_peak_ram_mb: 1100,
                target_frame_budget_ms: 16.67,
                overnight_drain_pct_per_hour: 1.80,
                cold_boot_ms: 6500,
                warm_vm_resume_ms: 0,
                max_skin_temp_c: 41,
            },
        }
    }

    /// Universal onboarding profile for ANY ARM64 smartphone (Sony, Motorola, Xiaomi, Nothing, OnePlus, Samsung).
    /// Prefers Native Linux via Halium bridge whenever bootloader unlockable; falls back to Companion only if locked.
    pub fn generic_arm64_phone() -> Self {
        Self {
            codename: "generic-arm64-phone".into(),
            display_name: "Generic ARM64 Smartphone (Universal Native Linux Onboarding)".into(),
            vendor: "Generic OEM".into(),
            soc: "ARM64 SoC (Snapdragon / Dimensity / Exynos / Tensor)".into(),
            soc_family: SocFamily::GenericArm64,
            ram_mb: 8_192,
            battery_mah: 4500,
            vendor_eol_date: "2029-12-31".into(),
            eol_advisory: "Defaults to Native Linux via Halium bridge (+ osmund-android-sandbox) on unlockable phones, or Companion mode if OEM locks bootloader.".into(),
            display: DisplaySpec {
                panel: "Generic 1080p+ Touch Display".into(),
                width_px: 1080,
                height_px: 2400,
                scale_factor: 2.5,
                min_refresh_hz: 60,
                max_refresh_hz: 120,
                vrr_ltpo: false,
                oled: true,
                dp_alt_mode: false,
                top_safe_inset_dp: 32,
                bottom_gesture_inset_dp: 22,
                side_edge_inset_dp: 0,
            },
            hardware_security_module: "OEM TEE / StrongBox".into(),
            supports_custom_avb_relock: false,
            avb_key_partition: "stock-or-halium-unlocked".into(),
            supports_pkvm_avf: true,
            hardware_kill_switches: false,
            default_track: MobileTrack::NativeHalium,
            supported_tracks: vec![
                MobileTrack::NativeHalium,
                MobileTrack::NativeMainline,
                MobileTrack::CompanionLocked,
            ],
            track_a_hw: SubsystemMatrix::all_full(),
            track_b_mainline_hw: SubsystemMatrix::all_unsupported(),
            mainline_kernel_package: "none".into(),
            nfc_controller: "OEM NFC Controller".into(),
            hce_capable_track_a: false,
            budgets: ResourceBudgets {
                osmund_idle_ram_mb: 340,
                ai_idle_ram_mb: 0,
                ai_active_peak_ram_mb: 1800,
                target_frame_budget_ms: 8.33,
                overnight_drain_pct_per_hour: 1.00,
                cold_boot_ms: 5500,
                warm_vm_resume_ms: 280,
                max_skin_temp_c: 42,
            },
        }
    }

    /// Loads any custom phone profile from a declarative `os/mobile/profiles/devices/*.toml` file.
    pub fn from_toml_file(path: impl AsRef<Path>) -> Result<Self, String> {
        let raw = fs::read_to_string(path.as_ref()).map_err(|e| {
            format!(
                "failed to read device profile {}: {e}",
                path.as_ref().display()
            )
        })?;
        Self::from_toml_str(&raw)
    }

    /// Zero-dependency parser for flat-section OSmund Mobile device TOML manifests.
    pub fn from_toml_str(raw: &str) -> Result<Self, String> {
        let table = parse_simple_toml(raw);
        let get = |key: &str| -> Result<&str, String> {
            table
                .get(key)
                .map(String::as_str)
                .ok_or_else(|| format!("missing required device profile key: {key}"))
        };
        let get_u64 = |key: &str| -> Result<u64, String> {
            get(key)?
                .parse::<u64>()
                .map_err(|_| format!("invalid integer for {key}"))
        };
        let get_u32 = |key: &str| -> Result<u32, String> {
            get(key)?
                .parse::<u32>()
                .map_err(|_| format!("invalid u32 for {key}"))
        };
        let get_f64 = |key: &str| -> Result<f64, String> {
            get(key)?
                .parse::<f64>()
                .map_err(|_| format!("invalid float for {key}"))
        };
        let get_bool = |key: &str| -> Result<bool, String> {
            match get(key)? {
                "true" => Ok(true),
                "false" => Ok(false),
                other => Err(format!("invalid boolean for {key}: {other}")),
            }
        };

        let parse_matrix = |section: &str| -> Result<SubsystemMatrix, String> {
            let lvl = |field: &str| -> Result<SupportLevel, String> {
                SupportLevel::from_str(get(&format!("{section}.{field}"))?)
            };
            Ok(SubsystemMatrix {
                display: lvl("display")?,
                gpu: lvl("gpu")?,
                modem_5g_volte: lvl("modem_5g_volte")?,
                wifi_bt: lvl("wifi_bt")?,
                cameras: lvl("cameras")?,
                gps: lvl("gps")?,
                nfc: lvl("nfc")?,
                audio: lvl("audio")?,
                deep_sleep: lvl("deep_sleep")?,
            })
        };

        let supported_tracks_raw = get("security.supported_tracks")?;
        let mut supported_tracks = Vec::new();
        for item in parse_toml_string_array(supported_tracks_raw) {
            supported_tracks.push(MobileTrack::from_str(&item)?);
        }
        if supported_tracks.is_empty() {
            return Err("security.supported_tracks must contain at least one track".into());
        }

        Ok(Self {
            codename: get("device.codename")?.to_string(),
            display_name: get("device.display_name")?.to_string(),
            vendor: get("device.vendor")?.to_string(),
            soc: get("device.soc")?.to_string(),
            soc_family: SocFamily::from_str(get("device.soc_family")?)?,
            ram_mb: get_u64("device.ram_mb")?,
            battery_mah: get_u32("device.battery_mah")?,
            vendor_eol_date: get("device.vendor_eol_date")?.to_string(),
            eol_advisory: get("device.eol_advisory")?.to_string(),
            display: DisplaySpec {
                panel: get("display.panel")?.to_string(),
                width_px: get_u32("display.width_px")?,
                height_px: get_u32("display.height_px")?,
                scale_factor: get_f64("display.scale_factor")? as f32,
                min_refresh_hz: get_u32("display.min_refresh_hz")?,
                max_refresh_hz: get_u32("display.max_refresh_hz")?,
                vrr_ltpo: get_bool("display.vrr_ltpo")?,
                oled: get_bool("display.oled")?,
                dp_alt_mode: get_bool("display.dp_alt_mode")?,
                top_safe_inset_dp: get_u32("display.top_safe_inset_dp")?,
                bottom_gesture_inset_dp: get_u32("display.bottom_gesture_inset_dp")?,
                side_edge_inset_dp: get_u32("display.side_edge_inset_dp").unwrap_or(0),
            },
            hardware_security_module: get("security.hardware_security_module")?.to_string(),
            supports_custom_avb_relock: get_bool("security.supports_custom_avb_relock")?,
            avb_key_partition: get("security.avb_key_partition")?.to_string(),
            supports_pkvm_avf: get_bool("security.supports_pkvm_avf")?,
            hardware_kill_switches: get_bool("security.hardware_kill_switches")?,
            default_track: MobileTrack::from_str(get("security.default_track")?)?,
            supported_tracks,
            track_a_hw: parse_matrix("hardware_track_a")?,
            track_b_mainline_hw: parse_matrix("hardware_track_b_mainline")?,
            mainline_kernel_package: get("hardware_track_b_mainline.kernel_package")?.to_string(),
            nfc_controller: get("nfc_payments.controller")?.to_string(),
            hce_capable_track_a: get_bool("nfc_payments.hce_capable_track_a")?,
            budgets: ResourceBudgets {
                osmund_idle_ram_mb: get_u64("budgets.osmund_idle_ram_mb")?,
                ai_idle_ram_mb: get_u64("budgets.ai_idle_ram_mb")?,
                ai_active_peak_ram_mb: get_u64("budgets.ai_active_peak_ram_mb")?,
                target_frame_budget_ms: get_f64("budgets.target_frame_budget_ms")?,
                overnight_drain_pct_per_hour: get_f64("budgets.overnight_drain_pct_per_hour")?,
                cold_boot_ms: get_u64("budgets.cold_boot_ms")?,
                warm_vm_resume_ms: get_u64("budgets.warm_vm_resume_ms")?,
                max_skin_temp_c: get_u32("budgets.max_skin_temp_c")?,
            },
        })
    }
}

/// Returns all built-in OSmund Mobile reference profiles spanning Pixel, Qualcomm, Linux-first, and Generic ARM64 phones.
pub fn builtin_device_profiles() -> Vec<DeviceProfile> {
    vec![
        DeviceProfile::pixel_6_pro(),
        DeviceProfile::pixel_modern(),
        DeviceProfile::qualcomm_fairphone5(),
        DeviceProfile::linux_first_pinephonepro(),
        DeviceProfile::generic_arm64_phone(),
    ]
}

/// Resolves a built-in device profile by codename or common alias (`raven`, `pixel6pro`, `fairphone5`, `pinephone`, `generic`).
pub fn resolve_builtin_device(name: &str) -> Option<DeviceProfile> {
    match name.trim().to_ascii_lowercase().as_str() {
        "google-raven" | "raven" | "pixel6pro" | "pixel-6-pro" => {
            Some(DeviceProfile::pixel_6_pro())
        }
        "google-pixel-modern" | "pixel8" | "pixel9" | "pixel10" | "shiba" | "tokay" => {
            Some(DeviceProfile::pixel_modern())
        }
        "qualcomm-fairphone5" | "fairphone5" | "fairphone" | "oneplus6" | "shiftphone8" => {
            Some(DeviceProfile::qualcomm_fairphone5())
        }
        "linux-first-pinephonepro" | "pinephonepro" | "pinephone" | "librem5" | "furiphone" => {
            Some(DeviceProfile::linux_first_pinephonepro())
        }
        "generic-arm64-phone" | "generic" | "any" | "samsung" | "sony" | "motorola" | "xiaomi" => {
            Some(DeviceProfile::generic_arm64_phone())
        }
        _ => None,
    }
}

/// Input attributes for classifying ANY smartphone into a Native-Linux-first track.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArbitraryPhoneCapabilities {
    pub soc_family: SocFamily,
    pub bootloader_unlockable: bool,
    pub supports_custom_avb_relock: bool,
    pub supports_pkvm_avf: bool,
    pub mainline_daily_driver_ready: bool,
    pub halium_port_available: bool,
    pub requires_google_wallet: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassificationOutcome {
    pub recommended_track: MobileTrack,
    pub fallback_track: Option<MobileTrack>,
    pub rationale: String,
}

/// Classifies ANY smartphone with **Native Linux ALWAYS preferred** over base Android.
pub fn classify_any_phone(cap: &ArbitraryPhoneCapabilities) -> ClassificationOutcome {
    if cap.requires_google_wallet {
        return ClassificationOutcome {
            recommended_track: MobileTrack::CompanionLocked,
            fallback_track: if cap.mainline_daily_driver_ready {
                Some(MobileTrack::NativeMainline)
            } else if cap.halium_port_available {
                Some(MobileTrack::NativeHalium)
            } else {
                None
            },
            rationale: "Google Wallet cryptographically requires untouched OEM factory-locked STRONG_INTEGRITY; only Companion mode preserves it (for Native Linux + UK tap-to-pay, pair Garmin Pay / Fidesmo instead).".into(),
        };
    }

    // 1. Primary OSmund Architecture: Pure Mainline Native Linux + Sandboxed Android inside Linux
    if cap.mainline_daily_driver_ready {
        return ClassificationOutcome {
            recommended_track: MobileTrack::NativeMainline,
            fallback_track: if cap.halium_port_available {
                Some(MobileTrack::NativeHalium)
            } else {
                None
            },
            rationale: format!(
                "SoC family '{}' has working mainline Linux drivers; Native Mainline Linux + osmund-android-sandbox (Waydroid LXC / KVM microVM) delivers pure zero-Android-base OSmund.",
                cap.soc_family.as_str()
            ),
        };
    }

    // 2. Universal Native Linux Bridge: Native Linux userspace over thin Halium vendor-kernel HAL
    if cap.bootloader_unlockable && cap.halium_port_available {
        return ClassificationOutcome {
            recommended_track: MobileTrack::NativeHalium,
            fallback_track: if cap.supports_custom_avb_relock {
                Some(MobileTrack::TransitionalAvb)
            } else {
                Some(MobileTrack::CompanionLocked)
            },
            rationale: "Mainline drivers are still WIP, but a Halium HAL bridge enables real Native OSmund ARM64 Linux userspace (osmund-wm + osmund-shell + frozen osmund-android-sandbox) without running Android as host OS.".into(),
        };
    }

    // 3. Transitional relocked-AVB bridge ONLY if bootloader is unlockable but neither mainline nor Halium is ready yet
    if cap.bootloader_unlockable && cap.supports_custom_avb_relock {
        return ClassificationOutcome {
            recommended_track: MobileTrack::TransitionalAvb,
            fallback_track: Some(MobileTrack::NativeMainline),
            rationale: "Neither mainline nor Halium daily-driver drivers exist yet for this SoC; use Native Mainline for lab bring-up and Transitional Custom-AVB + AVF Linux temporarily only until native drivers land.".into(),
        };
    }

    // 4. Physically locked OEM bootloader -> Companion mode is the only safe non-bricking option
    ClassificationOutcome {
        recommended_track: MobileTrack::CompanionLocked,
        fallback_track: None,
        rationale: "Bootloader is locked or lacks Linux/Halium boot support; Companion mode runs OSmund Linux inside stock AVF/sandboxed userland without weakening factory Verified Boot.".into(),
    }
}

fn parse_simple_toml(raw: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let mut section = String::new();

    for line in raw.lines() {
        let trimmed = strip_toml_comment(line).trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(inner) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = inner.trim().to_string();
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            let key = if section.is_empty() {
                k.trim().to_string()
            } else {
                format!("{section}.{}", k.trim())
            };
            let val = unquote_toml_value(v.trim());
            map.insert(key, val);
        }
    }

    map
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_quotes = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_quotes => escaped = true,
            '"' => in_quotes = !in_quotes,
            '#' if !in_quotes => return &line[..idx],
            _ => {}
        }
    }
    line
}

fn unquote_toml_value(v: &str) -> String {
    if let Some(inner) = v.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        inner.replace("\\\"", "\"").replace("\\\\", "\\")
    } else {
        v.to_string()
    }
}

fn parse_toml_string_array(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    let inner = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(trimmed);
    inner
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(unquote_toml_value)
        .collect()
}
