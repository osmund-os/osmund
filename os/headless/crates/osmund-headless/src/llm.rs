//! Built-in `osmund-llm` 4-tier GPU/RAM/NVMe/Tailscale-RPC router sleeping at 0% idle.
//!
//! Aligns `os/headless` directly with `ai/llm-tune/SKILL.md` and `os/headless/DESIGN.md`:
//! - 4-tier tensor placement: Tier 0 VRAM -> Tier 1 System RAM -> Tier 2 NVMe -> Tier 3 Tailscale RPC
//! - Reserves headless OS budget (`<400 MB`) + `systemd-oomd` agent daemon floor (`512 MB`) before RAM placement
//! - RTD3 D3cold 0 W / 0 MB VRAM idle sleep via `systemd-socket-proxyd --exit-idle-time=300s`
//! - Local inference API binds strictly to `127.0.0.1`; optional RPC peers bind strictly to Tailscale IPs

use crate::delta::{AGENT_DAEMON_MEMORY_LOW_MB, IDLE_RAM_BUDGET_MB};
use crate::network::is_tailscale_ip;
use crate::provision::RenderedFile;

/// Default loopback port for local OpenAI/llama-compatible inference proxy.
pub const DEFAULT_LLM_PROXY_PORT: u16 = 11_434;

/// Default internal backend port awakened on demand by `systemd-socket-proxyd`.
pub const DEFAULT_LLM_BACKEND_PORT: u16 = 11_435;

/// Default Tailscale-only RPC worker port matching `ai/llm-tune/SKILL.md`.
pub const DEFAULT_LLM_RPC_PORT: u16 = 50_052;

/// Default RTD3 idle unload timeout (seconds) so GPU returns to D3cold 0 W / 0 MB VRAM.
pub const DEFAULT_RTD3_IDLE_TIMEOUT_SECS: u32 = 300;

/// Minimum system RAM reserved for Ubuntu 26.04 headless OS + protected `osmund-agent.slice`.
pub const HEADLESS_OS_RAM_RESERVE_MB: u64 = IDLE_RAM_BUDGET_MB + AGENT_DAEMON_MEMORY_LOW_MB;

/// Four hardware tiers managed by `osmund-llm-tune`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LlmTier {
    Tier0Vram,
    Tier1Ram,
    Tier2Nvme,
    Tier3TailscaleRpc,
}

impl LlmTier {
    pub const fn as_str(self) -> &'static str {
        match self {
            LlmTier::Tier0Vram => "tier0-vram",
            LlmTier::Tier1Ram => "tier1-ram",
            LlmTier::Tier2Nvme => "tier2-nvme",
            LlmTier::Tier3TailscaleRpc => "tier3-tailscale-rpc",
        }
    }
}

/// Hardware capacity profile of a headless node (probed passively without waking sleeping GPUs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HardwareProfile {
    pub gpu_name: Option<String>,
    pub vram_mb: u64,
    pub total_ram_mb: u64,
    pub nvme_free_mb: u64,
    pub tailscale_rpc_peers: Vec<RpcPeerCapacity>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RpcPeerCapacity {
    pub tailscale_ip: String,
    pub port: u16,
    pub available_vram_mb: u64,
}

/// Result of planning a GGUF model footprint across the 4 tiers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FourTierSplitPlan {
    pub model_name: String,
    pub model_size_mb: u64,
    pub tier0_vram_mb: u64,
    pub tier1_ram_mb: u64,
    pub tier2_nvme_mb: u64,
    pub tier3_rpc_mb: u64,
    pub unplaced_mb: u64,
    pub primary_tier: LlmTier,
    pub rtd3_idle_timeout_secs: u32,
    pub idle_vram_mb: u64,
    pub idle_ram_overhead_mb: u64,
}

impl FourTierSplitPlan {
    pub fn fits(&self) -> bool {
        self.unplaced_mb == 0
    }
}

/// Computes a deterministic 4-tier split plan for `model_size_mb` while protecting the
/// headless OS + `osmund-agent.slice` RAM floor (`HEADLESS_OS_RAM_RESERVE_MB`).
pub fn compute_four_tier_plan(
    hw: &HardwareProfile,
    model_name: impl Into<String>,
    model_size_mb: u64,
) -> Result<FourTierSplitPlan, String> {
    let name = model_name.into();
    if name.trim().is_empty() {
        return Err("model_name must not be empty".into());
    }
    for peer in &hw.tailscale_rpc_peers {
        if !is_tailscale_ip(&peer.tailscale_ip) {
            return Err(format!(
                "refusing non-Tailscale RPC peer '{}': RPC workers must bind to Tailscale IPs only",
                peer.tailscale_ip
            ));
        }
    }

    let mut remaining = model_size_mb;

    // Tier 0: GPU VRAM (leave 10% KV/context headroom when VRAM > 0)
    let usable_vram = hw.vram_mb.saturating_mul(9) / 10;
    let tier0_vram_mb = remaining.min(usable_vram);
    remaining = remaining.saturating_sub(tier0_vram_mb);

    // Tier 1: System RAM (strictly preserving OS + agent oomd reserve)
    let usable_ram = hw.total_ram_mb.saturating_sub(HEADLESS_OS_RAM_RESERVE_MB);
    let tier1_ram_mb = remaining.min(usable_ram);
    remaining = remaining.saturating_sub(tier1_ram_mb);

    // Tier 3 (preferred over slow disk if Tailscale RPC VRAM peers are available? Wait:
    // keep canonical Tier 0 -> Tier 1 -> Tier 2 NVMe -> Tier 3 Tailscale RPC order from SKILL.md)
    let tier2_nvme_mb = remaining.min(hw.nvme_free_mb);
    remaining = remaining.saturating_sub(tier2_nvme_mb);

    let total_rpc_vram: u64 = hw
        .tailscale_rpc_peers
        .iter()
        .map(|p| p.available_vram_mb)
        .sum();
    let tier3_rpc_mb = remaining.min(total_rpc_vram);
    remaining = remaining.saturating_sub(tier3_rpc_mb);

    let primary_tier = if tier0_vram_mb > 0 {
        LlmTier::Tier0Vram
    } else if tier1_ram_mb > 0 {
        LlmTier::Tier1Ram
    } else if tier2_nvme_mb > 0 {
        LlmTier::Tier2Nvme
    } else {
        LlmTier::Tier3TailscaleRpc
    };

    Ok(FourTierSplitPlan {
        model_name: name,
        model_size_mb,
        tier0_vram_mb,
        tier1_ram_mb,
        tier2_nvme_mb,
        tier3_rpc_mb,
        unplaced_mb: remaining,
        primary_tier,
        rtd3_idle_timeout_secs: DEFAULT_RTD3_IDLE_TIMEOUT_SECS,
        idle_vram_mb: 0,
        idle_ram_overhead_mb: 0,
    })
}

/// Configuration for generating zero-idle RTD3 socket-activated `osmund-llm` systemd units.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlmServiceConfig {
    pub agent_user: String,
    pub proxy_port: u16,
    pub backend_port: u16,
    pub idle_timeout_secs: u32,
    pub rpc_worker_tailscale_ip: Option<String>,
    pub rpc_port: u16,
}

impl Default for LlmServiceConfig {
    fn default() -> Self {
        Self {
            agent_user: "osmund-agent".into(),
            proxy_port: DEFAULT_LLM_PROXY_PORT,
            backend_port: DEFAULT_LLM_BACKEND_PORT,
            idle_timeout_secs: DEFAULT_RTD3_IDLE_TIMEOUT_SECS,
            rpc_worker_tailscale_ip: None,
            rpc_port: DEFAULT_LLM_RPC_PORT,
        }
    }
}

/// Renders systemd socket-activation units so `osmund-llm` consumes 0% CPU and 0 MB VRAM at idle
/// and wakes transparently on the first localhost request.
pub fn render_llm_rtd3_units(cfg: &LlmServiceConfig) -> Result<Vec<RenderedFile>, String> {
    if cfg.agent_user.is_empty() || cfg.agent_user == "root" {
        return Err("llm service agent_user must be non-empty and non-root".into());
    }
    if cfg.proxy_port == 0 || cfg.backend_port == 0 || cfg.proxy_port == cfg.backend_port {
        return Err("proxy_port and backend_port must be distinct non-zero ports".into());
    }
    if let Some(ip) = &cfg.rpc_worker_tailscale_ip {
        if !is_tailscale_ip(ip) {
            return Err(format!(
                "refusing non-Tailscale RPC worker bind address '{ip}' (never bind 0.0.0.0)"
            ));
        }
    }

    let socket_unit = format!(
        "# Managed by OSmund Headless — 0% idle socket activation for local osmund-llm router\n\
[Unit]\n\
Description=OSmund Headless Local LLM Loopback Socket (0% idle)\n\
\n\
[Socket]\n\
ListenStream=127.0.0.1:{}\n\
Accept=no\n\
\n\
[Install]\n\
WantedBy=sockets.target\n",
        cfg.proxy_port
    );

    let proxy_unit = format!(
        "# Managed by OSmund Headless — auto-unloads local LLM after {}s idle (RTD3 D3cold 0W)\n\
[Unit]\n\
Description=OSmund Headless Local LLM RTD3 Idle Proxy\n\
Requires=osmund-llm-worker.service\n\
After=osmund-llm-worker.service\n\
Requires=osmund-llm-proxy.socket\n\
After=osmund-llm-proxy.socket\n\
\n\
[Service]\n\
Type=notify\n\
User={}\n\
Group={}\n\
ExecStart=/lib/systemd/systemd-socket-proxyd --exit-idle-time={}s 127.0.0.1:{}\n\
PrivateTmp=yes\n\
NoNewPrivileges=yes\n\
ProtectSystem=strict\n\
ProtectHome=read-only\n",
        cfg.idle_timeout_secs,
        cfg.agent_user,
        cfg.agent_user,
        cfg.idle_timeout_secs,
        cfg.backend_port
    );

    let worker_unit = format!(
        "# Managed by OSmund Headless — on-demand 4-tier local LLM inference engine\n\
[Unit]\n\
Description=OSmund Headless Local LLM Worker (Stopped When Idle)\n\
StopWhenUnneeded=yes\n\
\n\
[Service]\n\
Type=simple\n\
User={}\n\
Group={}\n\
Slice=osmund-agent.slice\n\
Environment=OS_TELEMETRY=0\n\
ExecStart=/usr/local/bin/osmund-llm-tune serve --host 127.0.0.1 --port {}\n\
NoNewPrivileges=yes\n\
ProtectSystem=strict\n\
ProtectHome=read-only\n\
PrivateTmp=yes\n",
        cfg.agent_user, cfg.agent_user, cfg.backend_port
    );

    let mut files = vec![
        RenderedFile {
            relative_path: "etc/systemd/system/osmund-llm-proxy.socket".into(),
            mode: 0o644,
            content: socket_unit,
        },
        RenderedFile {
            relative_path: "etc/systemd/system/osmund-llm-proxy.service".into(),
            mode: 0o644,
            content: proxy_unit,
        },
        RenderedFile {
            relative_path: "etc/systemd/system/osmund-llm-worker.service".into(),
            mode: 0o644,
            content: worker_unit,
        },
    ];

    if let Some(ts_ip) = &cfg.rpc_worker_tailscale_ip {
        let rpc_unit = format!(
            "# Managed by OSmund Headless — Tailscale-only distributed tensor RPC worker\n\
[Unit]\n\
Description=OSmund Headless Tailscale LLM RPC Worker\n\
After=network-online.target tailscaled.service\n\
Wants=tailscaled.service\n\
\n\
[Service]\n\
Type=simple\n\
User={}\n\
Group={}\n\
Slice=osmund-agent.slice\n\
Environment=OS_TELEMETRY=0\n\
ExecStart=/usr/local/bin/osmund-llm-tune rpc-worker --host {} --port {}\n\
Restart=on-failure\n\
RestartSec=5s\n\
NoNewPrivileges=yes\n\
ProtectSystem=strict\n\
PrivateTmp=yes\n\
\n\
[Install]\n\
WantedBy=multi-user.target\n",
            cfg.agent_user, cfg.agent_user, ts_ip, cfg.rpc_port
        );
        files.push(RenderedFile {
            relative_path: "etc/systemd/system/osmund-llm-rpc-worker.service".into(),
            mode: 0o644,
            content: rpc_unit,
        });
    }

    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_tier_splitter_protects_os_ram_reserve_and_spills_cleanly() {
        let hw = HardwareProfile {
            gpu_name: Some("NVIDIA RTX 4000 Ada".into()),
            vram_mb: 12_000,
            total_ram_mb: 16_000,
            nvme_free_mb: 20_000,
            tailscale_rpc_peers: vec![RpcPeerCapacity {
                tailscale_ip: "100.64.0.25".into(),
                port: DEFAULT_LLM_RPC_PORT,
                available_vram_mb: 16_000,
            }],
        };

        let plan = compute_four_tier_plan(&hw, "qwen3-coder-30b-iq4", 50_000).unwrap();
        assert!(plan.fits());
        assert_eq!(plan.tier0_vram_mb, 10_800); // 90% of 12,000 MB
        assert_eq!(plan.tier1_ram_mb, 16_000 - HEADLESS_OS_RAM_RESERVE_MB);
        assert_eq!(plan.tier2_nvme_mb, 20_000);
        assert_eq!(
            plan.tier3_rpc_mb,
            50_000 - 10_800 - (16_000 - HEADLESS_OS_RAM_RESERVE_MB) - 20_000
        );
        assert_eq!(plan.idle_vram_mb, 0);
        assert_eq!(plan.idle_ram_overhead_mb, 0);
    }

    #[test]
    fn rejects_non_tailscale_rpc_peers_and_wildcard_binds() {
        let hw = HardwareProfile {
            gpu_name: None,
            vram_mb: 0,
            total_ram_mb: 8_192,
            nvme_free_mb: 10_000,
            tailscale_rpc_peers: vec![RpcPeerCapacity {
                tailscale_ip: "0.0.0.0".into(),
                port: DEFAULT_LLM_RPC_PORT,
                available_vram_mb: 8_000,
            }],
        };
        assert!(compute_four_tier_plan(&hw, "test-model", 4_000).is_err());

        let bad_cfg = LlmServiceConfig {
            rpc_worker_tailscale_ip: Some("0.0.0.0".into()),
            ..LlmServiceConfig::default()
        };
        assert!(render_llm_rtd3_units(&bad_cfg).is_err());

        let ok_cfg = LlmServiceConfig {
            rpc_worker_tailscale_ip: Some("100.64.5.9".into()),
            ..LlmServiceConfig::default()
        };
        let units = render_llm_rtd3_units(&ok_cfg).unwrap();
        assert_eq!(units.len(), 4);
        assert!(units[0].content.contains("ListenStream=127.0.0.1:11434"));
        assert!(units[1].content.contains("--exit-idle-time=300s"));
        assert!(units[2].content.contains("StopWhenUnneeded=yes"));
        assert!(units[3].content.contains("--host 100.64.5.9"));
    }
}
