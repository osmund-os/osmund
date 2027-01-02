//! Tailscale-only zero-public-port network policy, SSH hardening, and socket exposure audit.
//!
//! Enforces Pillar 1 of `os/headless/DESIGN.md`:
//! - Default-deny inbound firewall (`nftables` / `ufw`)
//! - Zero public TCP ports (`0.0.0.0` / `::` listeners flagged as CE+ failures)
//! - SSH and remote agent HTTPS bind exclusively to `tailscale0` (`100.64.0.0/10` / `fd7a:115c:a1e0::/48`)

use std::net::{Ipv4Addr, Ipv6Addr};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SocketProtocol {
    Tcp,
    Tcp6,
    Udp,
    Udp6,
}

impl SocketProtocol {
    pub fn is_tcp(self) -> bool {
        matches!(self, SocketProtocol::Tcp | SocketProtocol::Tcp6)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            SocketProtocol::Tcp => "tcp",
            SocketProtocol::Tcp6 => "tcp6",
            SocketProtocol::Udp => "udp",
            SocketProtocol::Udp6 => "udp6",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListeningSocket {
    pub protocol: SocketProtocol,
    pub address: String,
    pub port: u16,
    pub process: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkPolicy {
    pub tailscale_interface: String,
    pub tailscale_ipv4: Option<String>,
    pub tailscale_ipv6: Option<String>,
    pub ssh_port: u16,
    pub t3_https_port: u16,
    pub allow_wireguard_udp: bool,
}

impl Default for NetworkPolicy {
    fn default() -> Self {
        Self {
            tailscale_interface: "tailscale0".into(),
            tailscale_ipv4: None,
            tailscale_ipv6: None,
            ssh_port: 22,
            t3_https_port: 8443,
            allow_wireguard_udp: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExposureReport {
    pub public_tcp_listeners: Vec<ListeningSocket>,
    pub tailscale_listeners: Vec<ListeningSocket>,
    pub loopback_listeners: Vec<ListeningSocket>,
}

impl ExposureReport {
    pub fn has_public_tcp_exposure(&self) -> bool {
        !self.public_tcp_listeners.is_empty()
    }
}

/// Fast, zero-allocation socket exposure summary used on audit and doctor hot paths.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExposureSummary {
    pub public_tcp_count: usize,
    pub tailscale_count: usize,
    pub loopback_count: usize,
}

/// Counts loopback, Tailscale, and public TCP listeners in a single pass with zero heap allocations.
#[inline]
pub fn summarize_socket_exposure(sockets: &[ListeningSocket]) -> ExposureSummary {
    let mut summary = ExposureSummary::default();
    for sock in sockets {
        if is_loopback_ip(&sock.address) {
            summary.loopback_count += 1;
        } else if is_tailscale_ip(&sock.address) {
            summary.tailscale_count += 1;
        } else if sock.protocol.is_tcp() {
            summary.public_tcp_count += 1;
        }
    }
    summary
}

/// Returns `true` if `addr` is IPv4 or IPv6 loopback (`127.0.0.0/8` or `::1`).
#[inline]
pub fn is_loopback_ip(addr: &str) -> bool {
    if addr == "127.0.0.1" || addr == "::1" {
        return true;
    }
    if addr.starts_with("127.") {
        return addr.parse::<Ipv4Addr>().is_ok_and(|v4| v4.is_loopback());
    }
    if addr.contains(':') {
        return addr.parse::<Ipv6Addr>().is_ok_and(|v6| v6.is_loopback());
    }
    false
}

/// Returns `true` if `addr` falls inside Tailscale's CGNAT IPv4 range (`100.64.0.0/10`)
/// or Tailscale's ULA IPv6 range (`fd7a:115c:a1e0::/48`).
#[inline]
pub fn is_tailscale_ip(addr: &str) -> bool {
    if addr.starts_with("100.") {
        if let Ok(v4) = addr.parse::<Ipv4Addr>() {
            let [a, b, _, _] = v4.octets();
            return a == 100 && (b & 0b1100_0000) == 64;
        }
        return false;
    }
    if addr.len() >= 14 && addr.as_bytes()[..4].eq_ignore_ascii_case(b"fd7a") {
        if let Ok(v6) = addr.parse::<Ipv6Addr>() {
            let segs = v6.segments();
            return segs[0] == 0xfd7a && segs[1] == 0x115c && segs[2] == 0xa1e0;
        }
    }
    false
}

/// Classifies all listening sockets into loopback, Tailscale-only, and public/wildcard TCP exposure.
pub fn audit_socket_exposure(sockets: &[ListeningSocket]) -> ExposureReport {
    let mut public_tcp_listeners = Vec::new();
    let mut tailscale_listeners = Vec::new();
    let mut loopback_listeners = Vec::new();

    for sock in sockets {
        if is_loopback_ip(&sock.address) {
            loopback_listeners.push(sock.clone());
        } else if is_tailscale_ip(&sock.address) {
            tailscale_listeners.push(sock.clone());
        } else if sock.protocol.is_tcp() {
            public_tcp_listeners.push(sock.clone());
        }
    }

    ExposureReport {
        public_tcp_listeners,
        tailscale_listeners,
        loopback_listeners,
    }
}

/// Parses Linux `/proc/net/tcp` content and returns all sockets in `LISTEN` (`0A`) state.
pub fn parse_proc_net_tcp(content: &str) -> Vec<ListeningSocket> {
    let mut out = Vec::new();
    for line in content.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 4 || cols[3] != "0A" {
            continue;
        }
        if let Some((ip_hex, port_hex)) = cols[1].split_once(':') {
            if let (Some(addr), Ok(port)) =
                (decode_proc_ipv4(ip_hex), u16::from_str_radix(port_hex, 16))
            {
                out.push(ListeningSocket {
                    protocol: SocketProtocol::Tcp,
                    address: addr.to_string(),
                    port,
                    process: None,
                });
            }
        }
    }
    out
}

/// Parses Linux `/proc/net/tcp6` content and returns all sockets in `LISTEN` (`0A`) state.
pub fn parse_proc_net_tcp6(content: &str) -> Vec<ListeningSocket> {
    let mut out = Vec::new();
    for line in content.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 4 || cols[3] != "0A" {
            continue;
        }
        if let Some((ip_hex, port_hex)) = cols[1].split_once(':') {
            if let (Some(addr), Ok(port)) =
                (decode_proc_ipv6(ip_hex), u16::from_str_radix(port_hex, 16))
            {
                out.push(ListeningSocket {
                    protocol: SocketProtocol::Tcp6,
                    address: addr.to_string(),
                    port,
                    process: None,
                });
            }
        }
    }
    out
}

fn decode_proc_ipv4(hex: &str) -> Option<Ipv4Addr> {
    if hex.len() != 8 {
        return None;
    }
    let val = u32::from_str_radix(hex, 16).ok()?;
    let bytes = val.to_le_bytes();
    Some(Ipv4Addr::new(bytes[0], bytes[1], bytes[2], bytes[3]))
}

fn decode_proc_ipv6(hex: &str) -> Option<Ipv6Addr> {
    if hex.len() != 32 {
        return None;
    }
    let mut bytes = [0u8; 16];
    for word_idx in 0..4 {
        let start = word_idx * 8;
        let word = u32::from_str_radix(&hex[start..start + 8], 16).ok()?;
        let le = word.to_le_bytes();
        bytes[word_idx * 4..word_idx * 4 + 4].copy_from_slice(&le);
    }
    Some(Ipv6Addr::from(bytes))
}

/// Validates a Linux network interface name (`1..=15` ASCII `[a-zA-Z0-9_.-]`, per `IFNAMSIZ`).
pub fn is_safe_iface_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 15
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

/// Renders a deterministic `nftables` ruleset enforcing zero public inbound TCP ports
/// and restricting SSH / agent HTTPS exclusively to `tailscale0`.
pub fn render_nftables_rules(policy: &NetworkPolicy) -> String {
    let iface = if is_safe_iface_name(&policy.tailscale_interface) {
        policy.tailscale_interface.as_str()
    } else {
        "tailscale0"
    };
    let wg_rule = if policy.allow_wireguard_udp {
        "        udp dport 41641 accept comment \"Tailscale direct WireGuard peer UDP\"\n"
    } else {
        ""
    };

    format!(
        "#!/usr/sbin/nft -f\n\
# Managed by OSmund Headless — Cyber Essentials Plus v3.3.1 default-deny inbound firewall.\n\
table inet osmund_headless {{\n\
    chain input {{\n\
        type filter hook input priority filter; policy drop;\n\
\n\
        iifname \"lo\" accept\n\
        ct state established,related accept\n\
        ct state invalid drop\n\
\n\
        # Allow ICMPv6 neighbor discovery for IPv6 link health only\n\
        ip6 nexthdr icmpv6 icmpv6 type {{ nd-neighbor-solicit, nd-neighbor-advert, nd-router-advert }} accept\n\
\n\
        # Restrict all remote administration & agent services to Tailscale only\n\
        iifname \"{iface}\" tcp dport {{ {ssh}, {https} }} accept comment \"Tailscale-only SSH & T3/MCP HTTPS\"\n\
        iifname \"{iface}\" icmp type echo-request accept\n\
        iifname \"{iface}\" ip6 nexthdr icmpv6 icmpv6 type echo-request accept\n\
{wg_rule}\
        counter drop comment \"Default-deny all public inbound traffic\"\n\
    }}\n\
\n\
    chain forward {{\n\
        type filter hook forward priority filter; policy drop;\n\
    }}\n\
\n\
    chain output {{\n\
        type filter hook output priority filter; policy accept;\n\
    }}\n\
}}\n",
        iface = iface,
        ssh = policy.ssh_port,
        https = policy.t3_https_port,
        wg_rule = wg_rule,
    )
}

/// Renders `/etc/ssh/sshd_config.d/99-osmund-headless.conf`.
///
/// Refuses to render if neither a Tailscale IPv4 nor IPv6 address is supplied (preventing
/// accidental `0.0.0.0` public SSH exposure) or if `admin_user` is `root`.
pub fn render_sshd_config(policy: &NetworkPolicy, admin_user: &str) -> Result<String, String> {
    if admin_user.is_empty() || admin_user == "root" {
        return Err("admin_user must be a non-empty, non-root POSIX account".into());
    }
    if !is_safe_posix_username(admin_user) {
        return Err(format!("invalid POSIX admin_user: {admin_user}"));
    }

    let mut listen_lines = String::new();
    if let Some(v4) = &policy.tailscale_ipv4 {
        if !is_tailscale_ip(v4) {
            return Err(format!(
                "tailscale_ipv4 '{v4}' is outside Tailscale CGNAT 100.64.0.0/10"
            ));
        }
        listen_lines.push_str(&format!("ListenAddress {v4}\n"));
    }
    if let Some(v6) = &policy.tailscale_ipv6 {
        if !is_tailscale_ip(v6) {
            return Err(format!(
                "tailscale_ipv6 '{v6}' is outside Tailscale ULA fd7a:115c:a1e0::/48"
            ));
        }
        listen_lines.push_str(&format!("ListenAddress {v6}\n"));
    }
    if listen_lines.is_empty() {
        return Err(
            "refusing to render sshd_config without at least one Tailscale ListenAddress".into(),
        );
    }

    Ok(format!(
        "# Managed by OSmund Headless — Tailscale-only, key-only, PQC ML-KEM hardened SSH.\n\
Port {port}\n\
{listen_lines}\
PermitRootLogin no\n\
PasswordAuthentication no\n\
KbdInteractiveAuthentication no\n\
ChallengeResponseAuthentication no\n\
PubkeyAuthentication yes\n\
AuthenticationMethods publickey\n\
AllowUsers {admin_user}\n\
AllowAgentForwarding no\n\
AllowTcpForwarding local\n\
X11Forwarding no\n\
PermitTunnel no\n\
MaxAuthTries 3\n\
LoginGraceTime 20\n\
ClientAliveInterval 300\n\
ClientAliveCountMax 2\n\
KexAlgorithms {mlkem_kex},sntrup761x25519-sha512@openssh.com\n\
Ciphers aes256-gcm@openssh.com,chacha20-poly1305@openssh.com\n\
MACs hmac-sha2-512-etm@openssh.com,hmac-sha2-256-etm@openssh.com\n",
        port = policy.ssh_port,
        listen_lines = listen_lines,
        admin_user = admin_user,
        mlkem_kex = osmund_core::PqcKemAlgorithm::MlKem768X25519.ssh_kex_name(),
    ))
}

pub fn is_safe_posix_username(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_lowercase() || first == '_') {
        return false;
    }
    name.len() <= 32
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_loopback_tailscale_and_public_ips() {
        assert!(is_loopback_ip("127.0.0.1"));
        assert!(is_loopback_ip("::1"));
        assert!(is_tailscale_ip("100.64.0.1"));
        assert!(is_tailscale_ip("100.127.255.254"));
        assert!(is_tailscale_ip("fd7a:115c:a1e0::42"));
        assert!(!is_tailscale_ip("100.63.255.255"));
        assert!(!is_tailscale_ip("100.128.0.1"));
        assert!(!is_tailscale_ip("0.0.0.0"));
        assert!(!is_tailscale_ip("192.168.1.10"));
    }

    #[test]
    fn parses_proc_net_tcp_and_flags_public_wildcard() {
        // 0100007F:1F90 -> 127.0.0.1:8080 (LISTEN = 0A)
        // 05004064:0016 -> 100.64.0.5:22 (LISTEN = 0A)
        // 00000000:0050 -> 0.0.0.0:80 (LISTEN = 0A)
        // 00000000:01BB -> 0.0.0.0:443 (ESTABLISHED = 01 -> ignored)
        let sample = "\
  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0100007F:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 100
   1: 05004064:0016 00000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 101
   2: 00000000:0050 00000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 102
   3: 00000000:01BB 01010101:C350 01 00000000:00000000 00:00000000 00000000     0        0 103
";
        let sockets = parse_proc_net_tcp(sample);
        assert_eq!(sockets.len(), 3);
        let report = audit_socket_exposure(&sockets);
        assert_eq!(report.loopback_listeners.len(), 1);
        assert_eq!(report.loopback_listeners[0].port, 8080);
        assert_eq!(report.tailscale_listeners.len(), 1);
        assert_eq!(report.tailscale_listeners[0].address, "100.64.0.5");
        assert_eq!(report.public_tcp_listeners.len(), 1);
        assert_eq!(report.public_tcp_listeners[0].port, 80);
        assert!(report.has_public_tcp_exposure());
    }

    #[test]
    fn parses_proc_net_tcp6_loopback_and_wildcard() {
        // ::1 in Linux /proc/net/tcp6: 00000000 00000000 00000000 01000000
        let sample = "\
  sl  local_address                         remote_address                        st
   0: 00000000000000000000000001000000:4B16 00000000000000000000000000000000:0000 0A
   1: 00000000000000000000000000000000:0016 00000000000000000000000000000000:0000 0A
";
        let sockets = parse_proc_net_tcp6(sample);
        assert_eq!(sockets.len(), 2);
        assert_eq!(sockets[0].address, "::1");
        assert_eq!(sockets[0].port, 19222);
        assert_eq!(sockets[1].address, "::");
        assert_eq!(sockets[1].port, 22);
        assert!(audit_socket_exposure(&sockets).has_public_tcp_exposure());
    }

    #[test]
    fn sshd_config_rejects_public_or_root_bindings() {
        let mut policy = NetworkPolicy::default();
        assert!(render_sshd_config(&policy, "osmund").is_err());

        policy.tailscale_ipv4 = Some("203.0.113.10".into());
        assert!(render_sshd_config(&policy, "osmund").is_err());

        policy.tailscale_ipv4 = Some("100.88.10.4".into());
        assert!(render_sshd_config(&policy, "root").is_err());

        let cfg = render_sshd_config(&policy, "osmund").unwrap();
        assert!(cfg.contains("ListenAddress 100.88.10.4"));
        assert!(cfg.contains("PermitRootLogin no"));
        assert!(cfg.contains("PasswordAuthentication no"));
        assert!(cfg.contains("AllowUsers osmund"));
    }

    #[test]
    fn nftables_rules_enforce_default_deny_and_tailscale_interface() {
        let rules = render_nftables_rules(&NetworkPolicy::default());
        assert!(rules.contains("policy drop;"));
        assert!(rules.contains("iifname \"tailscale0\" tcp dport { 22, 8443 } accept"));
        assert!(rules.contains("udp dport 41641 accept"));
    }
}
