use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::sync::OnceLock;

const EMBEDDED_BLOAT_APPX: &str = include_str!("../../../../windows/manifests/bloat-appx.json");
const EMBEDDED_SERVICES: &str = include_str!("../../../../windows/manifests/services.json");
const EMBEDDED_PRIVACY: &str = include_str!("../../../../windows/manifests/privacy-policies.json");
const EMBEDDED_CEPLUS: &str = include_str!("../../../../windows/manifests/ceplus-hardening.json");
const EMBEDDED_PACKAGES: &str = include_str!("../../../../windows/manifests/packages.json");

static CACHED_BLOAT_APPX: OnceLock<Result<BloatAppxManifest, String>> = OnceLock::new();
static CACHED_SERVICES: OnceLock<Result<ServicesManifest, String>> = OnceLock::new();
static CACHED_PRIVACY: OnceLock<Result<PrivacyManifest, String>> = OnceLock::new();
static CACHED_CEPLUS: OnceLock<Result<CePlusManifest, String>> = OnceLock::new();
static CACHED_PACKAGES: OnceLock<Result<PackagesManifest, String>> = OnceLock::new();

#[inline]
fn contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    let hb = haystack.as_bytes();
    let nb = needle.as_bytes();
    let nlen = nb.len();
    if nlen == 0 {
        return true;
    }
    if nlen > hb.len() {
        return false;
    }
    let first = nb[0].to_ascii_lowercase();
    let last = nb[nlen - 1].to_ascii_lowercase();
    let last_idx = nlen - 1;
    let limit = hb.len() - nlen;
    let mut i = 0;
    while i <= limit {
        if hb[i].to_ascii_lowercase() == first && hb[i + last_idx].to_ascii_lowercase() == last {
            let mut matched = true;
            let mut j = 1;
            while j < last_idx {
                if !hb[i + j].eq_ignore_ascii_case(&nb[j]) {
                    matched = false;
                    break;
                }
                j += 1;
            }
            if matched {
                return true;
            }
        }
        i += 1;
    }
    false
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Profile {
    Minimal,
    Workstation,
    Enterprise,
}

impl Profile {
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "minimal" => Some(Self::Minimal),
            "workstation" => Some(Self::Workstation),
            "enterprise" => Some(Self::Enterprise),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Minimal => "minimal",
            Self::Workstation => "workstation",
            Self::Enterprise => "enterprise",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppxCategory {
    pub description: String,
    pub default_remove: bool,
    #[serde(default)]
    pub enterprise_force_remove: bool,
    pub packages: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BloatAppxManifest {
    pub schema_version: u32,
    pub protected_never_remove: Vec<String>,
    pub categories: BTreeMap<String, AppxCategory>,
}

impl BloatAppxManifest {
    pub fn shared() -> Result<&'static Self, String> {
        CACHED_BLOAT_APPX
            .get_or_init(|| {
                serde_json::from_str(EMBEDDED_BLOAT_APPX)
                    .map_err(|e| format!("invalid bloat-appx.json: {e}"))
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    pub fn embedded() -> Result<Self, String> {
        Self::shared().cloned()
    }

    /// Strict runtime guard: returns true if `package_name` matches ANY protected system/security package.
    #[inline]
    pub fn is_protected(&self, package_name: &str) -> bool {
        self.protected_never_remove
            .iter()
            .any(|guard| contains_ignore_ascii_case(package_name, guard))
    }

    /// Returns safe removable AppX package names for `profile`, always filtering out protected entries.
    pub fn removable_for_profile(&self, profile: Profile, keep_xbox: bool) -> Vec<String> {
        let mut out = Vec::new();
        for (cat_name, cat) in &self.categories {
            if cat_name == "xbox_gaming" && keep_xbox && profile != Profile::Enterprise {
                continue;
            }
            for pkg in &cat.packages {
                if !self.is_protected(pkg) {
                    out.push(pkg.clone());
                }
            }
        }
        out
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceRule {
    pub name: String,
    pub display: String,
    pub target_startup: String,
    pub stop_now: bool,
    pub category: String,
    #[serde(default)]
    pub optional: bool,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServicesManifest {
    pub schema_version: u32,
    pub protected_never_touch: Vec<String>,
    #[serde(skip)]
    protected_lower_set: OnceLock<HashSet<String>>,
    #[serde(default)]
    pub ram_waste_processes_kill_in_shell_replace: Vec<String>,
    #[serde(default)]
    pub per_user_services_disable: Vec<String>,
    #[serde(default)]
    pub protected_autologgers: Vec<String>,
    #[serde(default)]
    pub safe_autologgers_disable: Vec<String>,
    #[serde(default)]
    pub oem_bloat_services_disable: Vec<String>,
    #[serde(default)]
    pub boot_delayed_services: Vec<String>,
    #[serde(default)]
    pub safe_capabilities_remove: Vec<String>,
    #[serde(default)]
    pub safe_optional_features_remove: Vec<String>,
    #[serde(default)]
    pub oem_bloat_appx_patterns: Vec<String>,
    pub services: Vec<ServiceRule>,
    pub scheduled_tasks_disable: Vec<String>,
}

impl ServicesManifest {
    pub fn shared() -> Result<&'static Self, String> {
        CACHED_SERVICES
            .get_or_init(|| {
                serde_json::from_str(EMBEDDED_SERVICES)
                    .map_err(|e| format!("invalid services.json: {e}"))
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    pub fn embedded() -> Result<Self, String> {
        Self::shared().cloned()
    }

    #[inline]
    fn protected_set(&self) -> &HashSet<String> {
        self.protected_lower_set.get_or_init(|| {
            self.protected_never_touch
                .iter()
                .map(|s| s.to_ascii_lowercase())
                .collect()
        })
    }

    #[inline]
    pub fn is_protected(&self, service_name: &str) -> bool {
        let set = self.protected_set();
        let mut buf = [0u8; 96];
        let bytes = service_name.as_bytes();
        if bytes.len() <= buf.len() {
            let mut underscore_pos = None;
            for (i, &b) in bytes.iter().enumerate() {
                if b == b'_' && underscore_pos.is_none() {
                    underscore_pos = Some(i);
                }
                buf[i] = b.to_ascii_lowercase();
            }
            if let Ok(low) = std::str::from_utf8(&buf[..bytes.len()]) {
                if set.contains(low) {
                    return true;
                }
                if let Some(u) = underscore_pos {
                    return set.contains(&low[..u]);
                }
                return false;
            }
        }
        let low = service_name.to_ascii_lowercase();
        if set.contains(low.as_str()) {
            return true;
        }
        let base = low.split('_').next().unwrap_or(&low);
        set.contains(base)
    }

    pub fn safe_per_user_services(&self) -> Vec<&str> {
        self.per_user_services_disable
            .iter()
            .filter(|s| !self.is_protected(s))
            .map(String::as_str)
            .collect()
    }

    pub fn safe_oem_services(&self) -> Vec<&str> {
        self.oem_bloat_services_disable
            .iter()
            .filter(|s| !self.is_protected(s))
            .map(String::as_str)
            .collect()
    }

    pub fn safe_boot_delayed_services(&self) -> Vec<&str> {
        self.boot_delayed_services
            .iter()
            .filter(|s| !self.is_protected(s))
            .map(String::as_str)
            .collect()
    }

    #[inline]
    pub fn is_protected_autologger(&self, logger_name: &str) -> bool {
        self.protected_autologgers
            .iter()
            .any(|g| g.eq_ignore_ascii_case(logger_name))
    }

    pub fn safe_autologgers(&self) -> Vec<&str> {
        self.safe_autologgers_disable
            .iter()
            .filter(|l| !self.is_protected_autologger(l))
            .map(String::as_str)
            .collect()
    }

    pub fn tunable_services(
        &self,
        profile: Profile,
        keep_xbox: bool,
        include_optional: bool,
    ) -> Vec<&ServiceRule> {
        self.services
            .iter()
            .filter(|s| !self.is_protected(&s.name))
            .filter(|s| !(s.category == "xbox_gaming" && keep_xbox && profile != Profile::Enterprise))
            .filter(|s| !s.optional || include_optional)
            .collect()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegistryPolicy {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub category: String,
    pub path: String,
    pub name: String,
    #[serde(rename = "type")]
    pub value_type: String,
    pub value: serde_json::Value,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrivacyManifest {
    pub schema_version: u32,
    pub registry_policies: Vec<RegistryPolicy>,
    pub cli_env_optouts: BTreeMap<String, String>,
}

impl PrivacyManifest {
    pub fn shared() -> Result<&'static Self, String> {
        CACHED_PRIVACY
            .get_or_init(|| {
                serde_json::from_str(EMBEDDED_PRIVACY)
                    .map_err(|e| format!("invalid privacy-policies.json: {e}"))
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    pub fn embedded() -> Result<Self, String> {
        Self::shared().cloned()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CePlusManifest {
    pub schema_version: u32,
    pub registry_hardening: Vec<RegistryPolicy>,
    pub audit_checks: Vec<String>,
}

impl CePlusManifest {
    pub fn shared() -> Result<&'static Self, String> {
        CACHED_CEPLUS
            .get_or_init(|| {
                serde_json::from_str(EMBEDDED_CEPLUS)
                    .map_err(|e| format!("invalid ceplus-hardening.json: {e}"))
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    pub fn embedded() -> Result<Self, String> {
        Self::shared().cloned()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WingetPackage {
    pub winget_id: String,
    pub role: String,
    pub description: String,
    pub profiles: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackagesManifest {
    pub schema_version: u32,
    pub packages: BTreeMap<String, WingetPackage>,
}

impl PackagesManifest {
    pub fn shared() -> Result<&'static Self, String> {
        CACHED_PACKAGES
            .get_or_init(|| {
                serde_json::from_str(EMBEDDED_PACKAGES)
                    .map_err(|e| format!("invalid packages.json: {e}"))
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    pub fn embedded() -> Result<Self, String> {
        Self::shared().cloned()
    }
}
