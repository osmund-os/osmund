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
use std::net::{
    IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs,
};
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
    /// Allowed domains (`"docs.rs"` or `"*.github.com"`). Empty fails closed unless
    /// `allow_all_public` is explicitly set to `true`.
    pub allowed_domains: Vec<String>,
    /// When `true`, allows any public internet host when `allowed_domains` is empty
    /// (still strictly blocking all private/loopback/metadata/Tailscale IPs).
    /// Defaults to `false` (fail closed).
    pub allow_all_public: bool,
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
            allow_all_public: false,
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
/// Fails closed when `allowed_domains` is empty.
pub fn host_matches_allowlist(host: &str, allowed_domains: &[String]) -> bool {
    if allowed_domains.is_empty() {
        return false;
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

    let domain_allowed = if policy.allowed_domains.is_empty() {
        policy.allow_all_public
    } else {
        host_matches_allowlist(&host, &policy.allowed_domains)
    };
    if !domain_allowed {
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

/// What the proxy needs of a connection, so it can listen on a port or on a Unix socket.
pub(crate) trait ProxyStream: Read + Write + Send + Sized + 'static {
    fn twin(&self) -> std::io::Result<Self>;
    fn wait_at_most(&self, time: Option<Duration>);
    fn no_more_writes(&self);
}

impl ProxyStream for TcpStream {
    fn twin(&self) -> std::io::Result<Self> {
        self.try_clone()
    }
    fn wait_at_most(&self, time: Option<Duration>) {
        let _ = self.set_read_timeout(time);
        let _ = self.set_write_timeout(time);
    }
    fn no_more_writes(&self) {
        let _ = self.shutdown(Shutdown::Write);
    }
}

#[cfg(unix)]
impl ProxyStream for std::os::unix::net::UnixStream {
    fn twin(&self) -> std::io::Result<Self> {
        self.try_clone()
    }
    fn wait_at_most(&self, time: Option<Duration>) {
        let _ = self.set_read_timeout(time);
        let _ = self.set_write_timeout(time);
    }
    fn no_more_writes(&self) {
        let _ = self.shutdown(Shutdown::Write);
    }
}

/// Longest request line or header, and most headers, before a client is turned away.
const MAX_HEAD_LINE: u64 = 16 * 1024;
const MAX_HEADERS: usize = 100;

/// Carries bytes both ways until both sides are done. `from` is `a`'s reading half, which may
/// already hold bytes that came in with the request.
pub(crate) fn join_streams<A: ProxyStream, B: ProxyStream>(
    mut from: impl Read + Send + 'static,
    a: &A,
    b: &B,
) -> Result<(), String> {
    let mut to_b = b.twin().map_err(|e| e.to_string())?;
    let mut from_b = b.twin().map_err(|e| e.to_string())?;
    let mut to_a = a.twin().map_err(|e| e.to_string())?;
    let up = thread::spawn(move || {
        let _ = std::io::copy(&mut from, &mut to_b);
        to_b.no_more_writes();
    });
    let _ = std::io::copy(&mut from_b, &mut to_a);
    to_a.no_more_writes();
    let _ = up.join();
    Ok(())
}

/// Answers one request. `Ok(Some(host))` names a host that was refused.
pub(crate) fn handle_proxy_client<S: ProxyStream>(
    client: &mut S,
    policy: &EgressPolicy,
) -> Result<Option<String>, String> {
    client.wait_at_most(Some(Duration::from_secs(10)));
    let mut reader = BufReader::new(client.twin().map_err(|e| e.to_string())?);
    let head_line = |reader: &mut BufReader<S>| -> Result<String, String> {
        let mut line = String::new();
        reader
            .by_ref()
            .take(MAX_HEAD_LINE)
            .read_line(&mut line)
            .map_err(|e| e.to_string())?;
        if line.len() as u64 >= MAX_HEAD_LINE {
            return Err("request head too long".into());
        }
        Ok(line)
    };
    let request_line = head_line(&mut reader)?;
    if request_line.is_empty() {
        return Ok(None);
    }
    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() != 3 {
        let _ = write_http_error(client, 400, "Bad Request", "malformed HTTP request line");
        return Ok(None);
    }
    let (method, target, version) = (parts[0], parts[1], parts[2]);

    let mut headers = Vec::new();
    loop {
        let line = head_line(&mut reader)?;
        if line.is_empty() || line == "\r\n" || line == "\n" {
            break;
        }
        if headers.len() == MAX_HEADERS {
            return Err("too many headers".into());
        }
        headers.push(line);
    }

    let addrs = match resolve_and_validate_egress(target, policy) {
        Ok(a) => a,
        Err(decision) => {
            let _ = write_http_error(client, 403, "Forbidden", &decision.to_json());
            return Ok(Some(format!("{}:{}", decision.host, decision.port)));
        }
    };
    let Some(mut upstream) = addrs
        .iter()
        .find_map(|a| TcpStream::connect_timeout(a, Duration::from_secs(5)).ok())
    else {
        let _ = write_http_error(client, 502, "Bad Gateway", "the server did not answer");
        return Ok(None);
    };

    if method.eq_ignore_ascii_case("CONNECT") {
        client
            .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            .and_then(|()| client.flush())
            .map_err(|e| e.to_string())?;
        // A tunnel may be quiet for minutes, as when a model thinks
        client.wait_at_most(None);
        join_streams(reader, client, &upstream)?;
        return Ok(None);
    }

    // Plain HTTP proxy forwarding with origin-scoped credential injection
    let (scheme, host, port) = parse_target_authority(target)?;
    let path = target
        .strip_prefix("http://")
        .or_else(|| target.strip_prefix("https://"))
        .and_then(|rest| rest.find('/').map(|idx| &rest[idx..]))
        .unwrap_or("/");

    let mut out_req = format!("{method} {path} {version}\r\n");
    for h in &headers {
        let lower = h.to_ascii_lowercase();
        if lower.starts_with("proxy-connection:") || lower.starts_with("connection:") {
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
    // One request to a connection: a second one could be meant for another host
    out_req.push_str("Connection: close\r\n\r\n");
    upstream
        .write_all(out_req.as_bytes())
        .and_then(|()| upstream.flush())
        .map_err(|e| e.to_string())?;

    // The body goes up while the answer comes down
    let body = headers
        .iter()
        .filter_map(|h| h.split_once(':'))
        .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.trim().parse::<u64>().ok());
    let chunked = headers
        .iter()
        .any(|h| h.to_ascii_lowercase().starts_with("transfer-encoding:"));
    client.wait_at_most(Some(Duration::from_secs(120)));
    let mut to_server = upstream.twin().map_err(|e| e.to_string())?;
    let up = thread::spawn(move || {
        let _ = match body {
            Some(n) => std::io::copy(&mut reader.take(n), &mut to_server),
            None if chunked => std::io::copy(&mut reader, &mut to_server),
            None => Ok(0),
        };
    });
    let _ = std::io::copy(&mut upstream, client);
    let _ = client.flush();
    client.no_more_writes();
    if !chunked {
        let _ = up.join();
    }
    Ok(None)
}

fn write_http_error<S: ProxyStream>(
    stream: &mut S,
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

    /// Ubuntu gives a computer's own name the address 127.0.1.1: a name that is allowed and leads home.
    #[test]
    fn an_allowed_name_that_leads_home_is_refused() {
        let Ok(name) = fs::read_to_string("/etc/hostname") else {
            return;
        };
        let name = name.trim().to_string();
        let leads_home = (name.as_str(), 80)
            .to_socket_addrs()
            .is_ok_and(|a| a.into_iter().all(|a| is_forbidden_egress_ip(a.ip())));
        if !leads_home {
            return;
        }
        let policy = EgressPolicy {
            allowed_domains: vec![name.clone()],
            ..EgressPolicy::default()
        };
        let no = resolve_and_validate_egress(&format!("http://{name}/"), &policy).unwrap_err();
        assert!(no.reason.contains("resolved to forbidden"), "{}", no.reason);
    }

    /// A body goes up, an answer comes down, and a tunnel carries both ways.
    #[cfg(unix)]
    #[test]
    fn the_proxy_carries_bodies_and_tunnels() {
        use std::os::unix::net::UnixStream;
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        thread::spawn(move || {
            for mut c in server.incoming().flatten() {
                let mut got = Vec::new();
                let mut b = [0u8; 256];
                while !got.ends_with(b"END") {
                    let n = c.read(&mut b).unwrap();
                    got.extend_from_slice(&b[..n]);
                }
                let _ = c.write_all(format!("GOT {}", got.len()).as_bytes());
            }
        });
        // Only here: the real policy never reaches this computer
        let policy = EgressPolicy {
            allowed_domains: vec!["127.0.0.1".into()],
            allowed_ports: vec![port],
            block_private_and_metadata: false,
            ..EgressPolicy::default()
        };
        for (ask, want) in [
            (format!("POST http://127.0.0.1:{port}/x HTTP/1.1\r\nHost: h\r\nContent-Length: 8\r\n\r\nhelloEND"), "GOT "),
            // The first words of a tunnel sent along with the request are not lost
            (format!("CONNECT 127.0.0.1:{port} HTTP/1.1\r\n\r\nearlyEND"), "GOT 8"),
        ] {
            let (mut us, mut them) = UnixStream::pair().unwrap();
            let policy = policy.clone();
            let t = thread::spawn(move || handle_proxy_client(&mut them, &policy));
            us.write_all(ask.as_bytes()).unwrap();
            us.shutdown(Shutdown::Write).unwrap();
            let mut said = String::new();
            us.read_to_string(&mut said).unwrap();
            assert!(said.contains(want), "{said}");
            assert_eq!(t.join().unwrap(), Ok(None));
        }
    }

    #[test]
    fn empty_allowed_domains_fails_closed() {
        let policy = EgressPolicy::default();
        assert!(!host_matches_allowlist("docs.rs", &[]));
        for url in [
            "https://docs.rs/osmund",
            "https://api.anthropic.com/v1/messages",
            "https://github.com/osmund-os",
        ] {
            let dec = validate_egress_static(url, &policy);
            assert!(
                !dec.allowed,
                "empty allowed_domains must fail closed for {url}, got {dec:?}"
            );
        }

        let open_public = EgressPolicy {
            allow_all_public: true,
            ..EgressPolicy::default()
        };
        assert!(validate_egress_static("https://docs.rs/osmund", &open_public).allowed);
        assert!(!validate_egress_static("http://169.254.169.254/", &open_public).allowed);
        assert!(!validate_egress_static("http://127.0.0.1/", &open_public).allowed);
    }

    #[test]
    fn ssrf_validator_blocks_all_metadata_private_tailscale_and_ipv6_mapped_bypasses() {
        let policy = EgressPolicy {
            allow_all_public: true,
            ..EgressPolicy::default()
        };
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
            allow_all_public: false,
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
