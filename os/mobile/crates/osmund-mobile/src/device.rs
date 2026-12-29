#![forbid(unsafe_code)]
//! Universal smartphone hardware profile model, built-in cross-vendor registry
//! (with Google Pixel 6 Pro `google-raven` as Reference Device #1), zero-dependency
//! TOML profile parser, and automatic Track A/B/C/D device classifier for ANY phone.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::Path;
use std::str::FromStr;

/// The four honest OSmund Mobile deployment tracks spanning any smartphone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MobileTrack {
    /// Track A: Hardened relocked-bootloader AOSP (`avb_custom_key` + hardware Verified Boot)
    /// + native ARM64 OSmund Linux inside pKVM/AVF VM. Recommended daily driver for relockable phones.
    TrackA,
    /// Track B: Pure mainline Linux ARM64 (`osmund-wm` + `osmund-shell`, zero Android userland).
    TrackB,
    /// Track C: Halium / Project Treble hybrid bridge (`libhybris` + Linux userspace).
    TrackC,
    /// Track D: Zero-root OSmund Linux Companion on stock factory-locked Android
    /// (preserves `MEETS_STRONG_INTEGRITY` & Google Wallet on non-relockable phones).
    TrackD,
}

impl MobileTrack {
    pub const ALL: [MobileTrack; 4] = [
        MobileTrack::TrackA,
        MobileTrack::TrackB,
        MobileTrack::TrackC,
        MobileTrack::TrackD,
    ];

    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            MobileTrack::TrackA => "track-a",
            MobileTrack::TrackB => "track-b",
            MobileTrack::TrackC => "track-c",
            MobileTrack::TrackD => "track-d",
        }
    }

    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            MobileTrack::TrackA => "Track A (Hardened Relocked-AVB + pKVM/AVF OSmund Linux)",
            MobileTrack::TrackB => "Track B (Pure Mainline Linux ARM64)",
            MobileTrack::TrackC => "Track C (Halium / Treble Hybrid Linux)",
            MobileTrack::TrackD => "Track D (Zero-Root Companion on Stock Factory-Locked OS)",
        }
    }

    #[inline]
    pub const fn has_android_hce_runtime(self) -> bool {
        matches!(self, MobileTrack::TrackA | MobileTrack::TrackD)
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
            "a" | "track-a" | "track_a" | "hybrid" => Ok(MobileTrack::TrackA),
            "b" | "track-b" | "track_b" | "mainline" => Ok(MobileTrack::TrackB),
            "c" | "track-c" | "track_c" | "halium" => Ok(MobileTrack::TrackC),
            "d" | "track-d" | "track_d" | "companion" => Ok(MobileTrack::TrackD),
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
            MobileTrack::TrackB => &self.track_b_mainline_hw,
            MobileTrack::TrackA | MobileTrack::TrackC | MobileTrack::TrackD => &self.track_a_hw,
        }
    }

    /// Reference Device #1: Google Pixel 6 Pro (`google-raven`, Tensor GS101).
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
            eol_advisory: "Google 5-year vendor firmware/baseband support ended October 2026; extended OS-only legacy support remains available, migrate long-term CE+ daily driver to Pixel 8/9/10 or Fairphone 5.".into(),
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
            },
            hardware_security_module: "Google Titan M2".into(),
            supports_custom_avb_relock: true,
            avb_key_partition: "avb_custom_key".into(),
            supports_pkvm_avf: true,
            hardware_kill_switches: false,
            default_track: MobileTrack::TrackA,
            supported_tracks: vec![MobileTrack::TrackA, MobileTrack::TrackB, MobileTrack::TrackD],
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
                osmund_idle_ram_mb: 260,
                ai_idle_ram_mb: 0,
                ai_active_peak_ram_mb: 2200,
                target_frame_budget_ms: 8.33,
                overnight_drain_pct_per_hour: 0.70,
                cold_boot_ms: 1800,
                warm_vm_resume_ms: 250,
                max_skin_temp_c: 42,
            },
        }
    }

    /// Long-term Track A daily driver: Google Pixel 8 / 9 / 10 family (7-year vendor support).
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
            eol_advisory: "Active 7-year vendor firmware and OS security support window.".into(),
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
            },
            hardware_security_module: "Google Titan M2".into(),
            supports_custom_avb_relock: true,
            avb_key_partition: "avb_custom_key".into(),
            supports_pkvm_avf: true,
            hardware_kill_switches: false,
            default_track: MobileTrack::TrackA,
            supported_tracks: vec![
                MobileTrack::TrackA,
                MobileTrack::TrackC,
                MobileTrack::TrackD,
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
                osmund_idle_ram_mb: 260,
                ai_idle_ram_mb: 0,
                ai_active_peak_ram_mb: 2400,
                target_frame_budget_ms: 8.33,
                overnight_drain_pct_per_hour: 0.60,
                cold_boot_ms: 1600,
                warm_vm_resume_ms: 220,
                max_skin_temp_c: 42,
            },
        }
    }

    /// Mainline-friendly Qualcomm family (Fairphone 5, SHIFTphone 8, OnePlus 6/6T).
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
            eol_advisory: "Long-term industrial QCM6490 support with active upstream Linux mainline enablement.".into(),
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
            },
            hardware_security_module: "Qualcomm StrongBox / TEE".into(),
            supports_custom_avb_relock: true,
            avb_key_partition: "avb_custom_key".into(),
            supports_pkvm_avf: false,
            hardware_kill_switches: false,
            default_track: MobileTrack::TrackB,
            supported_tracks: vec![
                MobileTrack::TrackB,
                MobileTrack::TrackA,
                MobileTrack::TrackC,
                MobileTrack::TrackD,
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
                osmund_idle_ram_mb: 380,
                ai_idle_ram_mb: 0,
                ai_active_peak_ram_mb: 1800,
                target_frame_budget_ms: 11.11,
                overnight_drain_pct_per_hour: 1.10,
                cold_boot_ms: 6200,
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
            eol_advisory:
                "Mainline-first open Linux hardware with continuous upstream kernel maintenance."
                    .into(),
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
            },
            hardware_security_module: "Software LUKS2 + Optional Smartcard/OpenPGP".into(),
            supports_custom_avb_relock: false,
            avb_key_partition: "none-uboot-luks2".into(),
            supports_pkvm_avf: false,
            hardware_kill_switches: true,
            default_track: MobileTrack::TrackB,
            supported_tracks: vec![MobileTrack::TrackB],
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

    /// Universal onboarding profile for ANY ARM64 Android phone (Samsung, Sony, Motorola, Xiaomi, Nothing).
    pub fn generic_arm64_phone() -> Self {
        Self {
            codename: "generic-arm64-phone".into(),
            display_name: "Generic ARM64 Smartphone (Universal Onboarding Profile)".into(),
            vendor: "Generic OEM".into(),
            soc: "ARM64 SoC (Snapdragon / Dimensity / Exynos / Tensor)".into(),
            soc_family: SocFamily::GenericArm64,
            ram_mb: 8_192,
            battery_mah: 4500,
            vendor_eol_date: "2029-12-31".into(),
            eol_advisory: "Check OEM security bulletin schedule; Track D preserves stock factory Verified Boot and Google Wallet.".into(),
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
            },
            hardware_security_module: "OEM TEE / StrongBox".into(),
            supports_custom_avb_relock: false,
            avb_key_partition: "stock-factory-locked".into(),
            supports_pkvm_avf: true,
            hardware_kill_switches: false,
            default_track: MobileTrack::TrackD,
            supported_tracks: vec![MobileTrack::TrackD, MobileTrack::TrackC],
            track_a_hw: SubsystemMatrix::all_unsupported(),
            track_b_mainline_hw: SubsystemMatrix::all_unsupported(),
            mainline_kernel_package: "none".into(),
            nfc_controller: "OEM Android NFC Controller".into(),
            hce_capable_track_a: false,
            budgets: ResourceBudgets {
                osmund_idle_ram_mb: 220,
                ai_idle_ram_mb: 0,
                ai_active_peak_ram_mb: 1800,
                target_frame_budget_ms: 8.33,
                overnight_drain_pct_per_hour: 0.80,
                cold_boot_ms: 1900,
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

/// Input attributes for classifying ANY smartphone that does not yet have a dedicated manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArbitraryPhoneCapabilities {
    pub soc_family: SocFamily,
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

/// Classifies ANY phone into the safest, highest-privacy viable OSmund Mobile track.
pub fn classify_any_phone(cap: &ArbitraryPhoneCapabilities) -> ClassificationOutcome {
    if cap.requires_google_wallet {
        return ClassificationOutcome {
            recommended_track: MobileTrack::TrackD,
            fallback_track: if cap.supports_custom_avb_relock {
                Some(MobileTrack::TrackA)
            } else {
                None
            },
            rationale: "Google Wallet strictly requires untouched OEM factory-locked STRONG_INTEGRITY; Track D keeps stock verified boot intact while running OSmund Linux inside AVF/sandboxed userland with zero spoofing.".into(),
        };
    }

    if cap.mainline_daily_driver_ready && !cap.supports_custom_avb_relock {
        return ClassificationOutcome {
            recommended_track: MobileTrack::TrackB,
            fallback_track: if cap.halium_port_available {
                Some(MobileTrack::TrackC)
            } else {
                Some(MobileTrack::TrackD)
            },
            rationale: format!(
                "SoC family '{}' has daily-driver mainline Linux drivers (GPU/Wi-Fi/audio/calls); Track B delivers pure zero-Android OSmund ARM64.",
                cap.soc_family.as_str()
            ),
        };
    }

    if cap.supports_custom_avb_relock {
        let fallback = if cap.mainline_daily_driver_ready {
            Some(MobileTrack::TrackB)
        } else {
            Some(MobileTrack::TrackD)
        };
        let avf_note = if cap.supports_pkvm_avf {
            "with hardware pKVM/AVF OSmund Linux VM"
        } else {
            "with hardened userspace OSmund Linux container"
        };
        return ClassificationOutcome {
            recommended_track: MobileTrack::TrackA,
            fallback_track: fallback,
            rationale: format!(
                "Device supports custom AVB bootloader relocking (hardware-verified boot); Track A ({avf_note}) delivers full hardware support + native UK Curve Pay HCE."
            ),
        };
    }

    if cap.halium_port_available {
        return ClassificationOutcome {
            recommended_track: MobileTrack::TrackC,
            fallback_track: Some(MobileTrack::TrackD),
            rationale: "No custom AVB relock or mainline drivers, but a mature Halium port exists; Track C provides Linux userspace, or Track D keeps factory verified boot.".into(),
        };
    }

    ClassificationOutcome {
        recommended_track: MobileTrack::TrackD,
        fallback_track: None,
        rationale: "Bootloader cannot be relocked with custom AVB keys and mainline drivers are incomplete; Track D preserves hardware Verified Boot + UK banking/Google Wallet while running OSmund Linux safely in AVF/sandboxed space.".into(),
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
