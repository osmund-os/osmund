#![forbid(unsafe_code)]
//! `osmund-android-sandbox`: inverted zero-trust Android app sandbox running **INSIDE**
//! Native OSmund Mobile Linux (never Android as the host OS).
//!
//! Supports three isolation backends:
//! - `WaydroidLxc`: lightweight Linux LXC + binderfs + Wayland container (`cgroup v2` freezer -> 0% idle CPU)
//! - `KvmMicroVm`: hardware-isolated ARM64 KVM/crosvm microVM (zero shared kernel attack surface)
//! - `BubblewrapPwaOnly`: pure native Linux browser PWAs with zero Android userland (`0 MiB` Android RAM)

use std::fmt;
use std::str::FromStr;

use crate::device::{DeviceProfile, MobileTrack};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AndroidSandboxBackend {
    /// Linux LXC + binderfs + Wayland container hosted inside Native Linux (Waydroid architecture).
    WaydroidLxc,
    /// Hardware-isolated ARM64 KVM / crosvm microVM hosted inside Native Linux (strongest kernel isolation).
    KvmMicroVm,
    /// Pure Native Linux Bubblewrap PWA sandbox — zero Android image loaded (`0 MiB` Android RAM).
    BubblewrapPwaOnly,
}

impl AndroidSandboxBackend {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            AndroidSandboxBackend::WaydroidLxc => "waydroid-lxc",
            AndroidSandboxBackend::KvmMicroVm => "kvm-microvm",
            AndroidSandboxBackend::BubblewrapPwaOnly => "bubblewrap-pwa-only",
        }
    }

    #[inline]
    pub const fn active_ram_overhead_mb(self) -> u64 {
        match self {
            AndroidSandboxBackend::WaydroidLxc => 220,
            AndroidSandboxBackend::KvmMicroVm => 340,
            AndroidSandboxBackend::BubblewrapPwaOnly => 0,
        }
    }

    #[inline]
    pub const fn frozen_cpu_pct(self) -> u8 {
        // cgroup v2 freezer (LXC) or VM suspend (KVM) holds idle CPU at 0%.
        0
    }
}

impl fmt::Display for AndroidSandboxBackend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for AndroidSandboxBackend {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "waydroid" | "waydroid-lxc" | "lxc" => Ok(AndroidSandboxBackend::WaydroidLxc),
            "kvm" | "kvm-microvm" | "microvm" | "crosvm" => Ok(AndroidSandboxBackend::KvmMicroVm),
            "bwrap" | "bubblewrap" | "bubblewrap-pwa-only" | "pwa" | "none" => {
                Ok(AndroidSandboxBackend::BubblewrapPwaOnly)
            }
            other => Err(format!("unknown Android sandbox backend: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NfcPassthroughMode {
    /// Default safest mode: NFC radio is never exposed to the Android sandbox (use Garmin Pay / Fidesmo wearable).
    Disabled,
    /// Experimental NCI ISO-DEP passthrough via host `osmund-nfcd`, gated strictly on unlocked screen (15s auto-disarm).
    NciOnUnlockExperimental,
}

impl NfcPassthroughMode {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            NfcPassthroughMode::Disabled => "disabled",
            NfcPassthroughMode::NciOnUnlockExperimental => "nci-on-unlock-experimental",
        }
    }
}

/// Zero-trust isolation policy for Android apps running inside Native OSmund Linux.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AndroidSandboxPolicy {
    pub backend: AndroidSandboxBackend,
    pub freeze_on_background: bool,
    pub isolated_netns: bool,
    pub mount_host_home: bool,
    pub allow_privileged_gms: bool,
    pub allow_unprivileged_microg: bool,
    pub nfc_passthrough: NfcPassthroughMode,
    pub nfc_auto_disarm_secs: u32,
    pub forbid_integrity_spoofing: bool,
    pub block_mcp_on_sandbox_payment_ui: bool,
    pub memory_max_mb: u64,
}

impl Default for AndroidSandboxPolicy {
    fn default() -> Self {
        Self {
            backend: AndroidSandboxBackend::WaydroidLxc,
            freeze_on_background: true,
            isolated_netns: true,
            mount_host_home: false,
            allow_privileged_gms: false,
            allow_unprivileged_microg: true,
            nfc_passthrough: NfcPassthroughMode::Disabled,
            nfc_auto_disarm_secs: 15,
            forbid_integrity_spoofing: true,
            block_mcp_on_sandbox_payment_ui: true,
            memory_max_mb: 1536,
        }
    }
}

impl AndroidSandboxPolicy {
    /// Verifies strict `TRUST.md` isolation invariants: zero host `/home` mount,
    /// zero privileged GMS, cgroup freezer enabled, isolated netns, and zero attestation spoofing.
    pub fn is_zero_trust_compliant(&self) -> bool {
        self.freeze_on_background
            && self.isolated_netns
            && !self.mount_host_home
            && !self.allow_privileged_gms
            && self.forbid_integrity_spoofing
            && self.block_mcp_on_sandbox_payment_ui
            && self.nfc_auto_disarm_secs > 0
            && self.nfc_auto_disarm_secs <= 30
            && self.memory_max_mb >= 512
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxCapabilityAssessment {
    pub device_codename: String,
    pub track: MobileTrack,
    pub recommended_backend: AndroidSandboxBackend,
    pub everyday_android_apps_work: bool,
    pub uk_bank_web_pwa_works: bool,
    pub google_wallet_in_sandbox_works: bool,
    pub curve_hce_in_sandbox_status: &'static str,
    pub reliable_uk_tap_to_pay_today: &'static str,
}

/// Evaluates the Native-Linux-hosted Android sandbox capabilities honestly for ANY phone.
pub fn assess_android_sandbox(
    device: &DeviceProfile,
    track: MobileTrack,
    policy: &AndroidSandboxPolicy,
) -> SandboxCapabilityAssessment {
    let recommended_backend = if device.ram_mb <= 4096 {
        // 4 GiB phones (e.g., PinePhone Pro) stay lean with Waydroid LXC or Bubblewrap PWAs
        AndroidSandboxBackend::WaydroidLxc
    } else if device.supports_pkvm_avf && policy.backend == AndroidSandboxBackend::KvmMicroVm {
        AndroidSandboxBackend::KvmMicroVm
    } else {
        policy.backend
    };

    let everyday_android_apps_work = matches!(
        recommended_backend,
        AndroidSandboxBackend::WaydroidLxc | AndroidSandboxBackend::KvmMicroVm
    );

    let curve_hce_in_sandbox_status = match policy.nfc_passthrough {
        NfcPassthroughMode::Disabled => {
            "Disabled by policy (NFC isolated from Android sandbox; use decoupled Garmin Pay / Fidesmo EMV wearable)."
        }
        NfcPassthroughMode::NciOnUnlockExperimental => {
            "EXPERIMENTAL LAB ONLY: requires working Linux host NCI NFC driver + osmund-nfcd ISO-DEP bridge AND Curve anti-tamper compatibility without spoofing (not reliable for daily checkout today)."
        }
    };

    SandboxCapabilityAssessment {
        device_codename: device.codename.clone(),
        track,
        recommended_backend,
        everyday_android_apps_work,
        uk_bank_web_pwa_works: true,
        google_wallet_in_sandbox_works: false,
        curve_hce_in_sandbox_status,
        reliable_uk_tap_to_pay_today:
            "Garmin Pay (direct Starling/Monzo/Chase/Revolut/Santander watch SE) or Fidesmo Pay passive ring/strap (via Curve) or physical card — 100% OS-independent on pure Native Linux.",
    }
}

/// Renders a systemd `cgroup v2` freezer + memory-capped slice for `osmund-android-sandbox`.
pub fn render_sandbox_systemd_slice(
    device: &DeviceProfile,
    policy: &AndroidSandboxPolicy,
) -> String {
    let mem_max = policy.memory_max_mb.min(device.ram_mb / 2).max(512);
    let mem_high = (mem_max * 85) / 100;
    format!(
        "# Generated by osmund-mobile for {} ({})\n\
# Native-Linux-hosted Android Sandbox (`osmund-android-sandbox`, backend={})\n\
[Unit]\n\
Description=OSmund Mobile Isolated Android App Sandbox Slice (cgroup v2 freezer)\n\
Before=slices.target\n\
\n\
[Slice]\n\
MemoryHigh={}M\n\
MemoryMax={}M\n\
CPUWeight=40\n\
IOWeight=40\n\
ManagedOOMMemoryPressure=kill\n\
# Host daemon freezes this slice (`systemctl freeze osmund-android-sandbox.slice`)\n\
# whenever the sandbox window is backgrounded -> 0% idle CPU, 0 background wakeups.\n",
        device.display_name,
        device.codename,
        policy.backend.as_str(),
        mem_high,
        mem_max,
    )
}

/// Renders default-deny `nftables` network-namespace isolation rules for the Android sandbox.
pub fn render_sandbox_nftables_rules(policy: &AndroidSandboxPolicy) -> String {
    let nfc_comment = format!(
        "# NFC passthrough: {} (auto-disarm={}s, spoofing_forbidden={})",
        policy.nfc_passthrough.as_str(),
        policy.nfc_auto_disarm_secs,
        policy.forbid_integrity_spoofing
    );
    format!(
        "#!/usr/sbin/nft -f\n\
# OSmund Mobile Android Sandbox Network Namespace Policy (Zero-Trust)\n\
{nfc_comment}\n\
\n\
table inet osmund_android_sandbox {{\n\
    chain input {{\n\
        type filter hook input priority 0; policy drop;\n\
        ct state established,related accept\n\
        iifname \"lo\" accept\n\
    }}\n\
\n\
    chain forward {{\n\
        type filter hook forward priority 0; policy drop;\n\
    }}\n\
\n\
    chain output {{\n\
        type filter hook output priority 0; policy accept;\n\
        # Block sandboxed Android apps from probing host Linux LAN/Tailscale MCP daemons\n\
        ip daddr {{ 127.0.0.0/8, 100.64.0.0/10, 169.254.0.0/16 }} drop\n\
        ip6 daddr {{ ::1/128, fe80::/10 }} drop\n\
    }}\n\
}}\n"
    )
}
