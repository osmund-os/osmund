#![forbid(unsafe_code)]
//! Canonical OSmund Companion wire-protocol constants, deep-link URI parser, private-network
//! host validation, and prompt card taxonomy shared across Linux, Windows, Mobile, and native
//! Android/iOS Companion apps.
//!
//! Cryptographic domain separators remain byte-for-byte compatible with
//! `mobile/osmund-companion/PROTOCOL.md` and `test-vectors.json`.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

pub const COMPANION_DEFAULT_PORT: u16 = 47800;
pub const PAIR_SCHEME_CANONICAL: &str = "osm1";
pub const PAIR_SCHEME_ALT: &str = "osmund";
pub const PAIR_SCHEME_LEGACY: &str = "obp1";
pub const PW_HKDF_INFO_V1: &str = "obuntu-phone/pw/v1|";
pub const PW_HKDF_INFO_V2_PQ: &str = "obuntu-phone/pw/v2-mlkem768-p256|";
pub const VIEW_HKDF_INFO_V1: &str = "obuntu-phone/view/v1|";
pub const VIEW_HANDSHAKE_BODY: &str = "obuntu-view";
pub const VIEW_HANDSHAKE_BODY_CANONICAL: &str = "osmund-view";
pub const MAX_ALTERNATE_HOSTS: usize = 6;

/// Canonical companion approval / authentication card kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CompanionCardKind {
    Approval,
    Access,
    Password,
    SystemAuth,
    UsbAuth,
    OsPermission,
}

impl CompanionCardKind {
    pub const ALL: [CompanionCardKind; 6] = [
        CompanionCardKind::Approval,
        CompanionCardKind::Access,
        CompanionCardKind::Password,
        CompanionCardKind::SystemAuth,
        CompanionCardKind::UsbAuth,
        CompanionCardKind::OsPermission,
    ];

    /// Parses canonical (`approval`, `computer-approval`, `password`) and legacy PWA (`plain`, `secret`) wire tags.
    pub fn from_wire(s: &str) -> Option<Self> {
        match s.trim() {
            "approval" | "plain" | "computer" | "computer-approval" => Some(Self::Approval),
            "access" => Some(Self::Access),
            "password" | "secret" => Some(Self::Password),
            "system-auth" => Some(Self::SystemAuth),
            "usb-auth" => Some(Self::UsbAuth),
            "os-permission" => Some(Self::OsPermission),
            _ => None,
        }
    }

    #[inline]
    pub const fn as_wire(self) -> &'static str {
        match self {
            Self::Approval => "approval",
            Self::Access => "access",
            Self::Password => "password",
            Self::SystemAuth => "system-auth",
            Self::UsbAuth => "usb-auth",
            Self::OsPermission => "os-permission",
        }
    }

    #[inline]
    pub const fn is_password_card(self) -> bool {
        matches!(self, Self::Password | Self::SystemAuth)
    }

    #[inline]
    pub const fn is_os_prompt(self) -> bool {
        matches!(self, Self::SystemAuth | Self::UsbAuth | Self::OsPermission)
    }

    #[inline]
    pub const fn requires_biometric(self) -> bool {
        matches!(self, Self::SystemAuth | Self::UsbAuth | Self::Password)
    }
}

/// Parsed OSmund Companion QR pairing payload (`osm1://pair?...`, `obp1://pair?...`, or `https://.../pair#...`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingPayload {
    pub base_url: String,
    pub token: String,
    pub identity_fingerprint: String,
    pub spki_pin_b64u: Option<String>,
    pub alt_base_urls: Vec<String>,
}

/// Returns `true` strictly for private LAN (RFC 1918 / IPv6 ULA / link-local), Tailscale CGNAT
/// (`100.64.0.0/10`), Tailscale MagicDNS (`*.ts.net`), or `.local` mDNS hostnames.
/// Rejects public internet hosts and loopback to uphold the zero-cloud-relay guarantee.
pub fn is_private_or_tailscale_host(host: &str) -> bool {
    let trimmed = host.trim().trim_start_matches('[').trim_end_matches(']');
    if trimmed.is_empty() {
        return false;
    }
    if let Ok(ip) = trimmed.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => is_private_or_tailscale_v4(v4),
            IpAddr::V6(v6) => is_private_or_tailscale_v6(v6),
        };
    }
    let lower = trimmed.to_ascii_lowercase();
    let valid_dns = lower
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.');
    valid_dns
        && !lower.starts_with('.')
        && !lower.ends_with('.')
        && (lower.ends_with(".ts.net") || lower.ends_with(".local"))
}

#[inline]
const fn is_private_or_tailscale_v4(v4: Ipv4Addr) -> bool {
    let [a, b, _, _] = v4.octets();
    // 10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16, 100.64.0.0/10 (Tailscale CGNAT)
    a == 10
        || (a == 172 && matches!(b, 16..=31))
        || (a == 192 && b == 168)
        || (a == 100 && matches!(b, 64..=127))
}

#[inline]
const fn is_private_or_tailscale_v6(v6: Ipv6Addr) -> bool {
    let segs = v6.segments();
    // fc00::/7 (ULA including Tailscale fd7a:115c:a1e0::/48) or fe80::/10 (link-local)
    (segs[0] & 0xfe00) == 0xfc00 || (segs[0] & 0xffc0) == 0xfe80
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = |b: u8| -> Option<u8> {
                    match b {
                        b'0'..=b'9' => Some(b - b'0'),
                        b'a'..=b'f' => Some(b - b'a' + 10),
                        b'A'..=b'F' => Some(b - b'A' + 10),
                        _ => None,
                    }
                };
                let hi = hex(bytes[i + 1])?;
                let lo = hex(bytes[i + 2])?;
                out.push((hi << 4) | lo);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

fn extract_https_host(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("https://")?;
    let authority = rest.split('/').next()?;
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    if let Some(bracket_end) = authority.strip_prefix('[').and_then(|s| s.find(']')) {
        return Some(&authority[1..1 + bracket_end]);
    }
    Some(authority.split(':').next().unwrap_or(authority))
}

fn parse_query_params(qs: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for pair in qs.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if !k.is_empty() {
                if let (Some(dk), Some(dv)) = (percent_decode(k), percent_decode(v)) {
                    out.push((dk, dv));
                }
            }
        }
    }
    out
}

fn param<'a>(params: &'a [(String, String)], key: &str) -> Option<&'a str> {
    params
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

fn parse_alternates(raw: Option<&str>) -> Vec<String> {
    let mut out = Vec::new();
    let Some(h) = raw else {
        return out;
    };
    for hp in h.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let candidate = format!("https://{}", hp.trim_end_matches('/'));
        if let Some(host) = extract_https_host(&candidate) {
            if is_private_or_tailscale_host(host) && !out.contains(&candidate) {
                out.push(candidate);
                if out.len() >= MAX_ALTERNATE_HOSTS {
                    break;
                }
            }
        }
    }
    out
}

/// Parses and validates an OSmund Companion QR pairing URI (`osm1://pair?...`,
/// `obp1://pair?...`, or `https://<private-host>:<port>/pair#t=...&k=...`).
///
/// Rejects cleartext `http://`, public internet hosts, embedded credentials, and
/// short tokens/fingerprints.
pub fn parse_pairing_uri(raw: &str) -> Option<PairingPayload> {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed
        .strip_prefix("osm1://pair?")
        .or_else(|| trimmed.strip_prefix("osmund://pair?"))
        .or_else(|| trimmed.strip_prefix("obp1://pair?"))
    {
        let params = parse_query_params(rest);
        let base_url = param(&params, "u")?.trim_end_matches('/').to_string();
        let host = extract_https_host(&base_url)?;
        if !is_private_or_tailscale_host(host) {
            return None;
        }
        let token = param(&params, "t")?.to_string();
        let k = param(&params, "k")?.to_string();
        if token.len() < 8 || k.len() < 16 {
            return None;
        }
        let pin = param(&params, "pin")
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let alts = parse_alternates(param(&params, "h"));
        return Some(PairingPayload {
            base_url,
            token,
            identity_fingerprint: k,
            spki_pin_b64u: pin,
            alt_base_urls: alts,
        });
    }

    if let Some(rest) = trimmed.strip_prefix("https://") {
        let (before_frag, frag) = rest.split_once('#')?;
        let authority = before_frag.split('/').next()?;
        let base_url = format!("https://{authority}");
        let host = extract_https_host(&base_url)?;
        if !is_private_or_tailscale_host(host) {
            return None;
        }
        let params = parse_query_params(frag);
        let token = param(&params, "t")?.to_string();
        let k = param(&params, "k")?.to_string();
        if token.len() < 8 || k.len() < 16 {
            return None;
        }
        let pin = param(&params, "pin")
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let alts = parse_alternates(param(&params, "h"));
        return Some(PairingPayload {
            base_url,
            token,
            identity_fingerprint: k,
            spki_pin_b64u: pin,
            alt_base_urls: alts,
        });
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_osm1_obp1_and_https_qr_uris_and_rejects_public_hosts() {
        let osm = parse_pairing_uri(
            "osm1://pair?u=https%3A%2F%2F100.64.0.10%3A47800&t=pairTok_0123456789&k=abcdefghijklmnopqrstuv&pin=spkiPin123&h=192.168.1.9:47800,8.8.8.8:47800",
        )
        .expect("valid osm1 URI");
        assert_eq!(osm.base_url, "https://100.64.0.10:47800");
        assert_eq!(osm.token, "pairTok_0123456789");
        assert_eq!(osm.spki_pin_b64u.as_deref(), Some("spkiPin123"));
        // Public alternate 8.8.8.8 must be stripped out
        assert_eq!(osm.alt_base_urls, vec!["https://192.168.1.9:47800"]);

        let obp = parse_pairing_uri(
            "obp1://pair?u=https%3A%2F%2F100.64.0.10%3A47800&t=pairTok_0123456789&k=abcdefghijklmnopqrstuv&pin=spkiPin123&h=192.168.1.9:47800",
        )
        .expect("valid legacy obp1 URI");
        assert_eq!(osm, obp);

        let osmund = parse_pairing_uri(
            "osmund://pair?u=https%3A%2F%2F100.64.0.10%3A47800&t=pairTok_0123456789&k=abcdefghijklmnopqrstuv&pin=spkiPin123&h=192.168.1.9:47800",
        )
        .expect("valid osmund:// URI");
        assert_eq!(osm, osmund);

        let pwa = parse_pairing_uri(
            "https://my-pc.tail123.ts.net:47800/pair#t=pairTok_0123456789&k=abcdefghijklmnopqrstuv",
        )
        .expect("valid Tailscale MagicDNS PWA URI");
        assert_eq!(pwa.base_url, "https://my-pc.tail123.ts.net:47800");

        // Reject public hosts and cleartext http
        assert!(parse_pairing_uri(
            "osm1://pair?u=https%3A%2F%2Fevil.example.com%3A47800&t=pairTok_0123456789&k=abcdefghijklmnopqrstuv"
        )
        .is_none());
        assert!(parse_pairing_uri(
            "http://192.168.1.5:47800/pair#t=pairTok_0123456789&k=abcdefghijklmnopqrstuv"
        )
        .is_none());
    }

    #[test]
    fn card_kind_security_classifications_match_protocol_spec() {
        assert_eq!(CompanionCardKind::from_wire("plain"), Some(CompanionCardKind::Approval));
        assert_eq!(CompanionCardKind::from_wire("secret"), Some(CompanionCardKind::Password));
        assert!(CompanionCardKind::SystemAuth.requires_biometric());
        assert!(CompanionCardKind::SystemAuth.is_password_card());
        assert!(CompanionCardKind::UsbAuth.requires_biometric());
        assert!(CompanionCardKind::UsbAuth.is_os_prompt());
        assert!(!CompanionCardKind::Approval.requires_biometric());
    }
}
