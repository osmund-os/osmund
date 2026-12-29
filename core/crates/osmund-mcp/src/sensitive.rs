#![forbid(unsafe_code)]
//! Shared cross-OS sensitive-action classifier for `SafetyPolicy::require_confirm_sensitive`.
//!
//! Zero-allocation single-pass ASCII case-insensitive scanner with two-byte prefix rejection,
//! designed strictly to gate high-impact OS/credential actions for explicit human approval
//! (never to censor benign user text or lawful software — see `TRUST.md`).

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SensitiveCategory {
    /// Dedicated secret-handling MCP tool (`computer_type_secret`, `computer_run_with_secret`, etc.).
    SecretTool,
    /// Typing into a password, PIN, OTP/2FA, or token field.
    CredentialEntry,
    /// Irreversible disk, filesystem, registry, or boot configuration modification.
    DestructiveCommand,
    /// Privilege escalation (`sudo`, `pkexec`, `runas`, UAC elevation, setuid).
    PrivilegeEscalation,
    /// Disabling host firewall, disk encryption, audit logging, or endpoint security.
    SecurityPolicyTamper,
}

#[inline(always)]
fn matches_ascii_icase(haystack: &[u8], offset: usize, needle_lower: &[u8]) -> bool {
    let end = offset + needle_lower.len();
    if end > haystack.len() {
        return false;
    }
    haystack[offset..end]
        .iter()
        .zip(needle_lower.iter())
        .all(|(a, b)| a.to_ascii_lowercase() == *b)
}

const FLAG_ALWAYS: u8 = 1;
const FLAG_CRED: u8 = 2;

const fn build_first_byte_table() -> [u8; 256] {
    let mut t = [0u8; 256];
    let always = b"unisdmcarwbpv-";
    let mut i = 0;
    while i < always.len() {
        let b = always[i];
        t[b as usize] |= FLAG_ALWAYS;
        if b.is_ascii_lowercase() {
            t[(b - 32) as usize] |= FLAG_ALWAYS;
        }
        i += 1;
    }
    let cred = b"scapto";
    let mut j = 0;
    while j < cred.len() {
        let b = cred[j];
        t[b as usize] |= FLAG_CRED;
        if b.is_ascii_lowercase() {
            t[(b - 32) as usize] |= FLAG_CRED;
        }
        j += 1;
    }
    t
}

const FIRST_BYTE_TABLE: [u8; 256] = build_first_byte_table();

/// Classifies whether an MCP tool invocation requires explicit human confirmation when
/// `SafetyPolicy::require_confirm_sensitive` is enabled.
///
/// Priority order: `SecretTool` > `SecurityPolicyTamper` > `DestructiveCommand` >
/// `PrivilegeEscalation` > `CredentialEntry`.
pub fn classify_sensitive_action(tool_name: &str, args_json: &str) -> Option<SensitiveCategory> {
    if matches!(
        tool_name,
        "computer_type_secret" | "computer_request_secret" | "computer_run_with_secret"
    ) {
        return Some(SensitiveCategory::SecretTool);
    }

    let bytes = args_json.as_bytes();
    if bytes.len() < 3 {
        return None;
    }
    let check_cred = matches!(tool_name, "computer_type" | "ui_type");
    let active_mask = if check_cred {
        FLAG_ALWAYS | FLAG_CRED
    } else {
        FLAG_ALWAYS
    };
    let mut best: Option<SensitiveCategory> = None;
    let limit = bytes.len() - 2;

    for i in 0..limit {
        let raw0 = bytes[i];
        if (FIRST_BYTE_TABLE[raw0 as usize] & active_mask) == 0 {
            continue;
        }
        let b0 = raw0.to_ascii_lowercase();
        let b1 = bytes[i + 1].to_ascii_lowercase();
        let matched = match (b0, b1) {
            (b'u', b'f') if matches_ascii_icase(bytes, i, b"ufw disable") => {
                Some(SensitiveCategory::SecurityPolicyTamper)
            }
            (b'n', b'f') if matches_ascii_icase(bytes, i, b"nft flush ruleset") => {
                Some(SensitiveCategory::SecurityPolicyTamper)
            }
            (b'n', b'e')
                if matches_ascii_icase(bytes, i, b"netsh advfirewall set allprofiles state off") =>
            {
                Some(SensitiveCategory::SecurityPolicyTamper)
            }
            (b'i', b'p') if matches_ascii_icase(bytes, i, b"iptables -f") => {
                Some(SensitiveCategory::SecurityPolicyTamper)
            }
            (b's', b'e') => {
                if matches_ascii_icase(bytes, i, b"set-mppreference") {
                    Some(SensitiveCategory::SecurityPolicyTamper)
                } else if check_cred && matches_ascii_icase(bytes, i, b"secret") {
                    Some(SensitiveCategory::CredentialEntry)
                } else {
                    None
                }
            }
            (b's', b'y')
                if matches_ascii_icase(bytes, i, b"systemctl stop auditd")
                    || matches_ascii_icase(bytes, i, b"systemctl disable ufw") =>
            {
                Some(SensitiveCategory::SecurityPolicyTamper)
            }
            (b's', b'h') if matches_ascii_icase(bytes, i, b"shred -") => {
                Some(SensitiveCategory::DestructiveCommand)
            }
            (b's', b'u')
                if matches_ascii_icase(bytes, i, b"sudo ")
                    || matches_ascii_icase(bytes, i, b"su -") =>
            {
                Some(SensitiveCategory::PrivilegeEscalation)
            }
            (b'd', b'i') => {
                if matches_ascii_icase(bytes, i, b"disablerealtimemonitoring") {
                    Some(SensitiveCategory::SecurityPolicyTamper)
                } else if matches_ascii_icase(bytes, i, b"diskpart") {
                    Some(SensitiveCategory::DestructiveCommand)
                } else {
                    None
                }
            }
            (b'd', b'd') if matches_ascii_icase(bytes, i, b"dd if=") => {
                Some(SensitiveCategory::DestructiveCommand)
            }
            (b'm', b'a') if matches_ascii_icase(bytes, i, b"manage-bde -off") => {
                Some(SensitiveCategory::SecurityPolicyTamper)
            }
            (b'm', b'k') if matches_ascii_icase(bytes, i, b"mkfs.") => {
                Some(SensitiveCategory::DestructiveCommand)
            }
            (b'c', b'r')
                if matches_ascii_icase(bytes, i, b"cryptsetup lukserase")
                    || matches_ascii_icase(bytes, i, b"cryptsetup luksremovekey") =>
            {
                Some(SensitiveCategory::SecurityPolicyTamper)
            }
            (b'c', b'i') if matches_ascii_icase(bytes, i, b"cipher /w") => {
                Some(SensitiveCategory::DestructiveCommand)
            }
            (b'c', b'h')
                if matches_ascii_icase(bytes, i, b"chmod 777")
                    || matches_ascii_icase(bytes, i, b"chmod u+s") =>
            {
                Some(SensitiveCategory::PrivilegeEscalation)
            }
            (b'c', b'v') if check_cred && matches_ascii_icase(bytes, i, b"cvv") => {
                Some(SensitiveCategory::CredentialEntry)
            }
            (b'a', b'a') if matches_ascii_icase(bytes, i, b"aa-disable") => {
                Some(SensitiveCategory::SecurityPolicyTamper)
            }
            (b'a', b'p')
                if check_cred
                    && (matches_ascii_icase(bytes, i, b"api_key")
                        || matches_ascii_icase(bytes, i, b"apikey")) =>
            {
                Some(SensitiveCategory::CredentialEntry)
            }
            (b'r', b'm')
                if matches_ascii_icase(bytes, i, b"rm -rf /")
                    || matches_ascii_icase(bytes, i, b"rm -rf ~") =>
            {
                Some(SensitiveCategory::DestructiveCommand)
            }
            (b'r', b'e')
                if matches_ascii_icase(bytes, i, b"reg delete")
                    || matches_ascii_icase(bytes, i, b"remove-item -recurse -force") =>
            {
                Some(SensitiveCategory::DestructiveCommand)
            }
            (b'r', b'u') if matches_ascii_icase(bytes, i, b"runas ") => {
                Some(SensitiveCategory::PrivilegeEscalation)
            }
            (b'w', b'i') if matches_ascii_icase(bytes, i, b"wipefs ") => {
                Some(SensitiveCategory::DestructiveCommand)
            }
            (b'b', b'c') if matches_ascii_icase(bytes, i, b"bcdedit") => {
                Some(SensitiveCategory::DestructiveCommand)
            }
            (b'p', b'k') if matches_ascii_icase(bytes, i, b"pkexec ") => {
                Some(SensitiveCategory::PrivilegeEscalation)
            }
            (b'p', b'a')
                if check_cred
                    && (matches_ascii_icase(bytes, i, b"password")
                        || matches_ascii_icase(bytes, i, b"passphrase")
                        || matches_ascii_icase(bytes, i, b"passwd")) =>
            {
                Some(SensitiveCategory::CredentialEntry)
            }
            (b'-', b'v') if matches_ascii_icase(bytes, i, b"-verb runas") => {
                Some(SensitiveCategory::PrivilegeEscalation)
            }
            (b'v', b'i') if matches_ascii_icase(bytes, i, b"visudo") => {
                Some(SensitiveCategory::PrivilegeEscalation)
            }
            (b't', b'o') if check_cred && matches_ascii_icase(bytes, i, b"totp") => {
                Some(SensitiveCategory::CredentialEntry)
            }
            (b'o', b't') if check_cred && matches_ascii_icase(bytes, i, b"otp") => {
                Some(SensitiveCategory::CredentialEntry)
            }
            _ => None,
        };

        if let Some(cat) = matched {
            if cat == SensitiveCategory::SecurityPolicyTamper {
                return Some(cat);
            }
            best = Some(match best {
                None => cat,
                Some(prev) => higher_priority(prev, cat),
            });
        }
    }

    best
}

#[inline(always)]
const fn priority(cat: SensitiveCategory) -> u8 {
    match cat {
        SensitiveCategory::SecretTool => 5,
        SensitiveCategory::SecurityPolicyTamper => 4,
        SensitiveCategory::DestructiveCommand => 3,
        SensitiveCategory::PrivilegeEscalation => 2,
        SensitiveCategory::CredentialEntry => 1,
    }
}

#[inline(always)]
const fn higher_priority(a: SensitiveCategory, b: SensitiveCategory) -> SensitiveCategory {
    if priority(a) >= priority(b) {
        a
    } else {
        b
    }
}
