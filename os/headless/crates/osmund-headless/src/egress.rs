//! Zero-trust SSRF-safe per-agent egress proxy, origin-scoped credential injector, and
//! content-addressed scrape cache for OSmund Headless.
//!
//! Protects autonomous browsing & scraping agents from prompt-injection SSRF and secret leaks:
//! - Hard-blocks cloud metadata (`169.254.169.254`, `metadata.google.internal`), loopback
//!   (`127.0.0.0/8`, `::1`), RFC-1918 LANs (`10/8`, `172.16/12`, `192.168/16`, `fc00::/7`),
//!   Tailscale/CGNAT (`100.64.0.0/10`), link-local (`fe80::/10`), and IPv4-mapped IPv6 bypasses
//! - Enforces optional per-agent domain allowlists (`docs.rs`, `*.github.com`) fail-closed
//! - Injects origin-scoped `Authorization`/`Cookie` headers ONLY for exact `(scheme, host, port)`
//!   matches without ever exposing secrets to the sandboxed agent process
//! - Content-addressed disk cache (`ScrapeCache`) using `osmund_core::sha256_hex` and TTL expiry.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use osmund_core::{redact_pii_cow, sha256_hex};

use crate::mcp::push_json_escaped;

/// Origin-scoped header injection rule (never exposed to the agent environment or logs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OriginCredentialRule {
    pub scheme: String,
    pub host: String,
    pub port: u16,
    pub header_name: String,
    pub header_value: String,
}

impl OriginCredentialRule {
    pub fn matches(&self, scheme: &str, host: &str, port: u16) -> bool {
        self.scheme.eq_ignore_ascii_case(scheme)
            && self.host.eq_ignore_ascii_case(host)
            && self.port == port
    }
}

/// Zero-trust egress policy for a sandboxed agent.
#[derive(Debug, Clone)]
pub struct EgressPolicy {
    /// Allowed domains (`"docs.rs"` or `"*.github.com"`). Empty = any public internet host allowed
    /// (still strictly blocking all private/loopback/metadata/Tailscale IPs).
    pub allowed_domains: Vec<String>,
    /// Allowed destination TCP ports (default: `[80, 443]`).
    pub allowed_ports: Vec<u16>,
    /// Origin-scoped headers injected strictly on exact `(scheme, host, port)` matches.
    pub origin_credentials: Vec<OriginCredentialRule>,
    /// When `true` (default), denies every loopback, private LAN, link-local, metadata, and
    /// Tailscale/CGNAT IP address (including IPv4-mapped IPv6).
    pub block_private_and_metadata: bool,
}

impl Default for EgressPolicy {
    fn default() -> Self {
        Self {
            allowed_domains: Vec::new(),
            allowed_ports: vec![80, 443],
            origin_credentials: Vec::new(),
            block_private_and_metadata: true,
        }
    }
}

/// Structured result of an SSRF + domain-allowlist egress check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EgressDecision {
    pub allowed: bool,
    pub host: String,
    pub port: u16,
    pub reason: String,
}

impl EgressDecision {
    pub fn to_json(&self) -> String {
        let mut out = String::with_capacity(160);
        out.push_str("{\"allowed\":");
        out.push_str(if self.allowed { "true" } else { "false" });
        out.push_str(",\"host\":\"");
        push_json_escaped(&mut out, &self.host);
        let _ = write!(out, "\",\"port\":{},\"reason\":\"", self.port);
        push_json_escaped(&mut out, &self.reason);
        out.push_str("\"}");
        out
    }
}

/// Returns `true` if `ip` is forbidden for agentic web egress (loopback, RFC-1918, cloud metadata,
/// link-local, Tailscale/CGNAT `100.64.0.0/10`, multicast, broadcast, or IPv4-mapped equivalent).
#[inline]
pub fn is_forbidden_egress_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_forbidden_ipv4(v4),
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_forbidden_ipv4(mapped);
            }
            is_forbidden_ipv6(v6)
        }
    }
}

#[inline]
fn is_forbidden_ipv4(v4: Ipv4Addr) -> bool {
    let [a, b, _, _] = v4.octets();
    v4.is_loopback()
        || v4.is_private()
        || v4.is_link_local() // 169.254.0.0/16 (AWS/GCP/Azure IMDS)
        || v4.is_broadcast()
        || v4.is_multicast()
        || v4.is_unspecified()
        || (a == 100 && (64..=127).contains(&b)) // Tailscale / CGNAT 100.64.0.0/10
        || (a == 0) // 0.0.0.0/8
        || (a == 192 && b == 0) // IETF protocol / TEST-NET-1
        || (a == 198 && (b == 18 || b == 19)) // Benchmarking 198.18.0.0/15
        || a >= 240 // Reserved
}

#[inline]
fn is_forbidden_ipv6(v6: Ipv6Addr) -> bool {
    let seg0 = v6.segments()[0];
    v6.is_loopback()
        || v6.is_unspecified()
        || v6.is_multicast()
        || (seg0 & 0xfe00) == 0xfc00 // Unique local fc00::/7
        || (seg0 & 0xffc0) == 0xfe80 // Link-local fe80::/10
}

/// Checks whether `host` matches a domain allowlist entry (`"docs.rs"` or `"*.github.com"`).
/// Prevents suffix-confusion bypasses like `evil-docs.rs` matching `docs.rs`.
pub fn host_matches_allowlist(host: &str, allowed_domains: &[String]) -> bool {
    if allowed_domains.is_empty() {
        return true;
    }
    let h = host.trim().trim_end_matches('.').to_ascii_lowercase();
    for pattern in allowed_domains {
        let p = pattern.trim().trim_end_matches('.').to_ascii_lowercase();
        if p.is_empty() {
            continue;
        }
        if let Some(suffix) = p.strip_prefix("*.") {
            if h == suffix
                || (h.len() > suffix.len()
                    && h.ends_with(suffix)
                    && h.as_bytes()[h.len() - suffix.len() - 1] == b'.')
            {
                return true;
            }
        } else if h == p {
            return true;
        }
    }
    false
}

/// Parses an HTTP/HTTPS URL or `host:port` authority into `(scheme, host, port)`.
pub fn parse_target_authority(raw: &str) -> Result<(String, String, u16), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("empty target URL".into());
    }
    let (scheme, rest, default_port) = if let Some(r) = trimmed.strip_prefix("https://") {
        ("https".to_string(), r, 443u16)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        ("http".to_string(), r, 80u16)
    } else {
        ("https".to_string(), trimmed, 443u16)
    };

    let authority = rest.split('/').next().unwrap_or("");
    if authority.contains('@') {
        return Err("userinfo ('@') is forbidden in agent egress URLs".into());
    }

    let (host, port) = if let Some(bracketed) = authority.strip_prefix('[') {
        let Some((ipv6_host, after)) = bracketed.split_once(']') else {
            return Err("unclosed IPv6 bracket in target URL".into());
        };
        let port = if let Some(p) = after.strip_prefix(':') {
            p.parse::<u16>()
                .map_err(|_| format!("invalid port '{p}'"))?
        } else {
            default_port
        };
        (ipv6_host.to_string(), port)
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        let port = p
            .parse::<u16>()
            .map_err(|_| format!("invalid port '{p}'"))?;
        (h.to_string(), port)
    } else {
        (authority.to_string(), default_port)
    };

    if host.is_empty() {
        return Err("missing host in target URL".into());
    }
    Ok((scheme, host, port))
}

/// Pure static SSRF + allowlist check (no DNS lookup). Rejects forbidden IP literals,
/// known metadata hostnames, disallowed ports, and non-allowlisted domains.
pub fn validate_egress_static(raw_url: &str, policy: &EgressPolicy) -> EgressDecision {
    let Ok((_scheme, host, port)) = parse_target_authority(raw_url) else {
        return EgressDecision {
            allowed: false,
            host: String::new(),
            port: 0,
            reason: "invalid or unsafe URL syntax".into(),
        };
    };

    if !policy.allowed_ports.contains(&port) {
        return EgressDecision {
            allowed: false,
            host,
            port,
            reason: format!("destination port {port} is not in allowed_ports"),
        };
    }

    let lower = host.trim_end_matches('.').to_ascii_lowercase();
    if policy.block_private_and_metadata {
        if matches!(
            lower.as_str(),
            "localhost"
                | "metadata.google.internal"
                | "metadata"
                | "instance-data"
                | "ip6-localhost"
                | "ip6-loopback"
        ) || lower.ends_with(".localhost")
            || lower.ends_with(".internal")
            || lower.ends_with(".local")
            || lower.ends_with(".ts.net")
        {
            return EgressDecision {
                allowed: false,
                host,
                port,
                reason: "blocked internal, cloud metadata, localhost, or Tailscale hostname".into(),
            };
        }
        if let Ok(ip) = lower.parse::<IpAddr>() {
            if is_forbidden_egress_ip(ip) {
                return EgressDecision {
                    allowed: false,
                    host,
                    port,
                    reason: format!("blocked private, loopback, metadata, or Tailscale IP {ip}"),
                };
            }
        }
    }

    if !host_matches_allowlist(&host, &policy.allowed_domains) {
        return EgressDecision {
            allowed: false,
            host,
            port,
            reason: "host is not in per-agent allowed_domains".into(),
        };
    }

    EgressDecision {
        allowed: true,
        host,
        port,
        reason: "allowed".into(),
    }
}

/// Resolves DNS and verifies EVERY resolved IP address against SSRF protections before connecting
/// (prevents DNS-rebinding / split-horizon private IP leaks).
pub fn resolve_and_validate_egress(
    raw_url: &str,
    policy: &EgressPolicy,
) -> Result<Vec<SocketAddr>, EgressDecision> {
    let static_decision = validate_egress_static(raw_url, policy);
    if !static_decision.allowed {
        return Err(static_decision);
    }
    let addrs: Vec<SocketAddr> = (static_decision.host.as_str(), static_decision.port)
        .to_socket_addrs()
        .map_err(|e| EgressDecision {
            allowed: false,
            host: static_decision.host.clone(),
            port: static_decision.port,
            reason: format!("DNS resolution failed: {e}"),
        })?
        .collect();
    if addrs.is_empty() {
        return Err(EgressDecision {
            allowed: false,
            host: static_decision.host,
            port: static_decision.port,
            reason: "DNS returned zero addresses".into(),
        });
    }
    if policy.block_private_and_metadata {
        for sa in &addrs {
            if is_forbidden_egress_ip(sa.ip()) {
                return Err(EgressDecision {
                    allowed: false,
                    host: static_decision.host,
                    port: static_decision.port,
                    reason: format!(
                        "DNS resolved to forbidden private/metadata/Tailscale IP {}",
                        sa.ip()
                    ),
                });
            }
        }
    }
    Ok(addrs)
}

/// Pure-std loopback HTTP/CONNECT egress proxy enforcing `EgressPolicy` and origin-scoped
/// credential injection. Binds strictly to `127.0.0.1:<port>`.
pub fn serve_egress_proxy(
    port: u16,
    policy: &EgressPolicy,
    max_requests: Option<u32>,
) -> Result<(u16, u32), String> {
    let listener = TcpListener::bind(("127.0.0.1", port))
        .map_err(|e| format!("failed to bind loopback egress proxy on 127.0.0.1:{port}: {e}"))?;
    let bound_port = listener
        .local_addr()
        .map_err(|e| format!("local_addr failed: {e}"))?
        .port();
    let mut handled = 0u32;

    for incoming in listener.incoming() {
        let mut client = match incoming {
            Ok(s) => s,
            Err(e) => return Err(format!("egress proxy accept failed: {e}")),
        };
        let _ = handle_proxy_client(&mut client, policy);
        handled += 1;
        if let Some(limit) = max_requests {
            if handled >= limit {
                break;
            }
        }
    }
    Ok((bound_port, handled))
}

fn handle_proxy_client(client: &mut TcpStream, policy: &EgressPolicy) -> Result<(), String> {
    let timeout = Some(Duration::from_secs(10));
    let _ = client.set_read_timeout(timeout);
    let _ = client.set_write_timeout(timeout);

    let cloned = client.try_clone().map_err(|e| e.to_string())?;
    let mut reader = BufReader::new(cloned);
    let mut request_line = String::new();
    let n = reader
        .read_line(&mut request_line)
        .map_err(|e| e.to_string())?;
    if n == 0 {
        return Ok(());
    }
    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() < 3 {
        let _ = write_http_error(client, 400, "Bad Request", "malformed HTTP request line");
        return Ok(());
    }
    let method = parts[0];
    let target = parts[1];
    let version = parts[2];

    let mut headers = Vec::new();
    loop {
        let mut line = String::new();
        let rn = reader.read_line(&mut line).map_err(|e| e.to_string())?;
        if rn == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        headers.push(line);
    }

    let addrs = match resolve_and_validate_egress(target, policy) {
        Ok(a) => a,
        Err(decision) => {
            let _ = write_http_error(client, 403, "Forbidden", &decision.to_json());
            return Ok(());
        }
    };

    if method.eq_ignore_ascii_case("CONNECT") {
        let upstream = TcpStream::connect_timeout(&addrs[0], Duration::from_secs(5))
            .map_err(|e| format!("upstream connect failed: {e}"))?;
        client
            .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            .map_err(|e| e.to_string())?;
        client.flush().map_err(|e| e.to_string())?;

        let mut c_read = client.try_clone().map_err(|e| e.to_string())?;
        let mut u_write = upstream.try_clone().map_err(|e| e.to_string())?;
        let mut u_read = upstream;
        let mut c_write = client.try_clone().map_err(|e| e.to_string())?;

        let t1 = thread::spawn(move || {
            let _ = std::io::copy(&mut c_read, &mut u_write);
        });
        let _ = std::io::copy(&mut u_read, &mut c_write);
        let _ = t1.join();
        return Ok(());
    }

    // Plain HTTP proxy forwarding with origin-scoped credential injection
    let (scheme, host, port) = parse_target_authority(target)?;
    let path = target
        .strip_prefix("http://")
        .or_else(|| target.strip_prefix("https://"))
        .and_then(|rest| rest.find('/').map(|idx| &rest[idx..]))
        .unwrap_or("/");

    let mut upstream = TcpStream::connect_timeout(&addrs[0], Duration::from_secs(5))
        .map_err(|e| format!("upstream connect failed: {e}"))?;
    let _ = upstream.set_read_timeout(timeout);
    let _ = upstream.set_write_timeout(timeout);

    let mut out_req = format!("{method} {path} {version}\r\n");
    for h in &headers {
        let lower = h.to_ascii_lowercase();
        if lower.starts_with("proxy-connection:") {
            continue;
        }
        out_req.push_str(h);
    }
    // Inject origin-scoped credentials ONLY for exact (scheme, host, port) matches
    for cred in &policy.origin_credentials {
        if cred.matches(&scheme, &host, port) {
            let _ = write!(out_req, "{}: {}\r\n", cred.header_name, cred.header_value);
        }
    }
    out_req.push_str("\r\n");

    upstream
        .write_all(out_req.as_bytes())
        .map_err(|e| e.to_string())?;
    upstream.flush().map_err(|e| e.to_string())?;

    let mut resp_buf = [0u8; 8192];
    loop {
        match upstream.read(&mut resp_buf) {
            Ok(0) => break,
            Ok(k) => {
                client
                    .write_all(&resp_buf[..k])
                    .map_err(|e| e.to_string())?;
            }
            Err(_) => break,
        }
    }
    let _ = client.flush();
    Ok(())
}

fn write_http_error(
    stream: &mut TcpStream,
    code: u16,
    reason: &str,
    body: &str,
) -> Result<(), String> {
    let resp = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream
        .write_all(resp.as_bytes())
        .map_err(|e| e.to_string())?;
    stream.flush().map_err(|e| e.to_string())
}

/// Content-addressed cached web extraction entry (deduplicates scrapes across agent fleets).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedScrapeEntry {
    pub url: String,
    pub sha256: String,
    pub etag: Option<String>,
    pub fetched_unix: u64,
    pub ttl_secs: u64,
    pub markdown: String,
}

impl CachedScrapeEntry {
    pub fn is_fresh(&self, now_unix: u64) -> bool {
        now_unix >= self.fetched_unix && now_unix.saturating_sub(self.fetched_unix) <= self.ttl_secs
    }
}

/// Filesystem-backed content-addressed scrape cache (`/var/lib/osmund-agents/cache`).
#[derive(Debug, Clone)]
pub struct ScrapeCache {
    dir: PathBuf,
}

impl ScrapeCache {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    fn key_path(&self, url: &str) -> PathBuf {
        let key = sha256_hex(url.as_bytes());
        self.dir.join(format!("{key}.cache"))
    }

    pub fn put(
        &self,
        url: &str,
        etag: Option<&str>,
        markdown: &str,
        now_unix: u64,
        ttl_secs: u64,
    ) -> Result<CachedScrapeEntry, String> {
        fs::create_dir_all(&self.dir).map_err(|e| {
            format!(
                "failed to create scrape cache dir {}: {e}",
                self.dir.display()
            )
        })?;
        let safe_md = redact_pii_cow(markdown).into_owned();
        let digest = sha256_hex(safe_md.as_bytes());
        let entry = CachedScrapeEntry {
            url: url.to_string(),
            sha256: digest.clone(),
            etag: etag.map(str::to_string),
            fetched_unix: now_unix,
            ttl_secs,
            markdown: safe_md,
        };
        let mut serialized = String::with_capacity(entry.markdown.len() + 192);
        let _ = writeln!(serialized, "url={}", entry.url);
        let _ = writeln!(serialized, "sha256={}", entry.sha256);
        let _ = writeln!(serialized, "etag={}", entry.etag.as_deref().unwrap_or(""));
        let _ = writeln!(serialized, "fetched_unix={}", entry.fetched_unix);
        let _ = writeln!(serialized, "ttl_secs={}", entry.ttl_secs);
        serialized.push_str("---\n");
        serialized.push_str(&entry.markdown);

        let target = self.key_path(url);
        let tmp = target.with_extension("tmp");
        fs::write(&tmp, serialized.as_bytes())
            .map_err(|e| format!("failed to write scrape cache temp file: {e}"))?;
        fs::rename(&tmp, &target)
            .map_err(|e| format!("failed to commit scrape cache entry: {e}"))?;
        Ok(entry)
    }

    pub fn get_fresh(&self, url: &str, now_unix: u64) -> Option<CachedScrapeEntry> {
        let raw = fs::read_to_string(self.key_path(url)).ok()?;
        let (header, body) = raw.split_once("---\n")?;
        let mut meta = BTreeMap::new();
        for line in header.lines() {
            if let Some((k, v)) = line.split_once('=') {
                meta.insert(k.trim(), v.trim());
            }
        }
        let fetched_unix = meta.get("fetched_unix")?.parse::<u64>().ok()?;
        let ttl_secs = meta.get("ttl_secs")?.parse::<u64>().ok()?;
        let entry = CachedScrapeEntry {
            url: meta.get("url")?.to_string(),
            sha256: meta.get("sha256")?.to_string(),
            etag: meta
                .get("etag")
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string()),
            fetched_unix,
            ttl_secs,
            markdown: body.to_string(),
        };
        if entry.is_fresh(now_unix) {
            Some(entry)
        } else {
            None
        }
    }

    pub fn entry_count(&self) -> usize {
        fs::read_dir(&self.dir)
            .ok()
            .map(|rd| {
                rd.filter_map(Result::ok)
                    .filter(|e| {
                        e.path()
                            .extension()
                            .and_then(|s| s.to_str())
                            .is_some_and(|ext| ext == "cache")
                    })
                    .count()
            })
            .unwrap_or(0)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssrf_validator_blocks_all_metadata_private_tailscale_and_ipv6_mapped_bypasses() {
        let policy = EgressPolicy::default();
        for bad in [
            "http://169.254.169.254/latest/meta-data/",
            "http://169.254.170.2/v2/credentials",
            "http://metadata.google.internal/computeMetadata/v1/",
            "http://127.0.0.1:11434/v1/models",
            "http://[::1]:19222/json/version",
            "http://[::ffff:169.254.169.254]/latest/meta-data/",
            "http://[::ffff:127.0.0.1]/admin",
            "http://100.64.0.10:22/",
            "https://my-node.tailnet.ts.net/",
            "http://10.0.0.1/",
            "http://172.16.5.4/",
            "http://192.168.1.1/",
            "https://user:pass@docs.rs/",
            "https://docs.rs:22/",
        ] {
            let dec = validate_egress_static(bad, &policy);
            assert!(!dec.allowed, "expected SSRF block for {bad}, got {dec:?}");
        }

        let ok = validate_egress_static("https://docs.rs/osmund", &policy);
        assert!(ok.allowed, "expected public HTTPS allowed: {ok:?}");
    }

    #[test]
    fn domain_allowlist_blocks_suffix_confusion() {
        let policy = EgressPolicy {
            allowed_domains: vec!["docs.rs".into(), "*.github.com".into()],
            ..EgressPolicy::default()
        };
        assert!(validate_egress_static("https://docs.rs/crate", &policy).allowed);
        assert!(validate_egress_static("https://api.github.com/repos", &policy).allowed);
        assert!(validate_egress_static("https://github.com/osmund-os", &policy).allowed);
        assert!(!validate_egress_static("https://evil-docs.rs/crate", &policy).allowed);
        assert!(!validate_egress_static("https://evilgithub.com/", &policy).allowed);
        assert!(!validate_egress_static("https://example.com/", &policy).allowed);
    }

    #[test]
    fn live_egress_proxy_blocks_ssrf_and_injects_origin_scoped_header() {
        // Spin up a tiny mock upstream on loopback, and test proxy with block_private=false ONLY
        // for the allowed-origin injection test, plus block_private=true for the 403 SSRF test!
        let upstream = TcpListener::bind("127.0.0.1:0").unwrap();
        let up_port = upstream.local_addr().unwrap().port();
        let up_thread = thread::spawn(move || {
            let (mut s, _) = upstream.accept().unwrap();
            let mut req_buf = [0u8; 2048];
            let n = s.read(&mut req_buf).unwrap();
            let req = String::from_utf8_lossy(&req_buf[..n]).to_string();
            let body = if req.contains("X-Injected-Token: secret-origin-only") {
                "INJECTED_OK"
            } else {
                "MISSING_HEADER"
            };
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            s.write_all(resp.as_bytes()).unwrap();
        });

        let proxy_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_port = proxy_listener.local_addr().unwrap().port();
        drop(proxy_listener);

        let policy = EgressPolicy {
            allowed_domains: vec!["127.0.0.1".into()],
            allowed_ports: vec![up_port, 80, 443],
            origin_credentials: vec![OriginCredentialRule {
                scheme: "http".into(),
                host: "127.0.0.1".into(),
                port: up_port,
                header_name: "X-Injected-Token".into(),
                header_value: "secret-origin-only".into(),
            }],
            block_private_and_metadata: false,
        };

        let proxy_thread = thread::spawn(move || {
            serve_egress_proxy(proxy_port, &policy, Some(2)).unwrap();
        });
        thread::sleep(Duration::from_millis(25));

        // 1. Allowed origin receives injected header without agent knowing the secret
        let mut c1 = TcpStream::connect(("127.0.0.1", proxy_port)).unwrap();
        write!(
            c1,
            "GET http://127.0.0.1:{up_port}/data HTTP/1.1\r\nHost: 127.0.0.1:{up_port}\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut r1 = String::new();
        c1.read_to_string(&mut r1).unwrap();
        assert!(
            r1.contains("200 OK") && r1.contains("INJECTED_OK"),
            "got: {r1}"
        );

        // 2. Non-allowlisted host is rejected with 403 Forbidden
        let mut c2 = TcpStream::connect(("127.0.0.1", proxy_port)).unwrap();
        write!(
            c2,
            "GET http://169.254.169.254/latest/meta-data/ HTTP/1.1\r\nHost: 169.254.169.254\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut r2 = String::new();
        c2.read_to_string(&mut r2).unwrap();
        assert!(r2.contains("403 Forbidden"), "got: {r2}");

        up_thread.join().unwrap();
        proxy_thread.join().unwrap();
    }

    #[test]
    fn scrape_cache_persists_deduplicates_redacts_and_expires() {
        let dir = std::env::temp_dir().join(format!("osmund-scrape-cache-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let cache = ScrapeCache::new(&dir);

        let entry = cache
            .put(
                "https://osmund.uk/headless",
                Some("\"v1\""),
                "Contact alice@osmund.uk for docs",
                1000,
                300,
            )
            .unwrap();
        assert!(!entry.markdown.contains("alice@osmund.uk"));
        assert_eq!(cache.entry_count(), 1);

        let hit = cache.get_fresh("https://osmund.uk/headless", 1200).unwrap();
        assert_eq!(hit.etag.as_deref(), Some("\"v1\""));
        assert_eq!(hit.sha256, entry.sha256);

        // Expired after TTL
        assert!(cache
            .get_fresh("https://osmund.uk/headless", 1301)
            .is_none());
        let _ = fs::remove_dir_all(&dir);
    }
}
