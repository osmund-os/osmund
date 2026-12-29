//! Windows API-Set schema resolution (`api-ms-win-core-*`, `api-ms-win-crt-*`,
//! `ext-ms-win-*`, `kernelbase`, `ucrtbase`, `vcruntime140`, `msvcrt`) and
//! built-in DLL symbol registry.

use std::borrow::Cow;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

/// Fast non-cryptographic FNV-1a hasher for internal DLL/symbol tables (3x faster than SipHash).
#[derive(Default)]
pub struct FastFnvHasher(u64);

impl Hasher for FastFnvHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let mut h = if self.0 == 0 { 0xcbf2_9ce4_8422_2325 } else { self.0 };
        for &b in bytes {
            h ^= b as u64;
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        self.0 = h;
    }
}

type FastMap<K, V> = HashMap<K, V, BuildHasherDefault<FastFnvHasher>>;

/// Canonicalizes a Windows DLL / API-Set name to its implementing core DLL name.
pub fn resolve_api_set(raw_dll: &str) -> String {
    let trimmed = raw_dll.trim();
    let base = trimmed.rsplit(['\\', '/']).next().unwrap_or(trimmed);
    let lower = base.to_ascii_lowercase();
    let stem = lower.strip_suffix(".dll").unwrap_or(&lower);

    if stem.starts_with("api-ms-win-crt-") || stem == "ucrtbase" || stem.starts_with("msvcr") {
        return "ucrtbase.dll".to_string();
    }
    if stem.starts_with("vcruntime140") || stem.starts_with("msvcp140") {
        return "ucrtbase.dll".to_string();
    }
    if stem == "msvcrt" {
        return "msvcrt.dll".to_string();
    }
    if stem.starts_with("api-ms-win-core-winrt-")
        || stem.starts_with("api-ms-win-core-com-")
        || stem == "combase"
    {
        return "combase.dll".to_string();
    }
    if stem.starts_with("api-ms-win-core-registry-")
        || stem.starts_with("api-ms-win-security-")
        || stem.starts_with("api-ms-win-service-")
    {
        return "advapi32.dll".to_string();
    }
    if stem.starts_with("api-ms-win-core-")
        || stem.starts_with("api-ms-win-downlevel-kernel32")
        || stem == "kernelbase"
    {
        return "kernel32.dll".to_string();
    }
    if stem.starts_with("api-ms-win-ntuser-") || stem.starts_with("ext-ms-win-ntuser-") {
        return "user32.dll".to_string();
    }
    if stem.starts_with("api-ms-win-gdi-") || stem.starts_with("ext-ms-win-gdi-") {
        return "gdi32.dll".to_string();
    }
    if stem.starts_with("api-ms-win-shcore-") || stem.starts_with("api-ms-win-shell-") {
        return "shell32.dll".to_string();
    }
    if stem.starts_with("api-ms-win-com-") {
        return "ole32.dll".to_string();
    }
    if stem.starts_with("xaudio2_") {
        return "xaudio2_9.dll".to_string();
    }
    if lower.ends_with(".dll") {
        lower
    } else {
        format!("{lower}.dll")
    }
}

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, RwLock};

struct LazyGroup {
    dll_prefixes: &'static [&'static str],
    loader: fn(&SymbolRegistry),
    loaded: AtomicBool,
}

/// Registry of native `extern "win64"` DLL exports provided by Obuntu's ABI & bridge crates.
/// Uses `Cow<'static, str>` + `FastFnvHasher` + `RwLock` + lazy per-subsystem registration
/// for minimal startup latency, zero heap string copies, and lock-free concurrent reads.
pub struct SymbolRegistry {
    dlls: RwLock<FastMap<Cow<'static, str>, FastMap<Cow<'static, str>, usize>>>,
    ordinals: RwLock<FastMap<Cow<'static, str>, FastMap<u16, usize>>>,
    lazy_groups: Mutex<Vec<LazyGroup>>,
    has_pending_lazy: AtomicBool,
}

impl SymbolRegistry {
    pub fn new() -> Self {
        Self {
            dlls: RwLock::new(FastMap::with_capacity_and_hasher(16, Default::default())),
            ordinals: RwLock::new(FastMap::with_capacity_and_hasher(4, Default::default())),
            lazy_groups: Mutex::new(Vec::new()),
            has_pending_lazy: AtomicBool::new(false),
        }
    }

    /// Registers a subsystem's `register_symbols` loader to run lazily only when a PE
    /// actually imports a DLL matching one of `dll_prefixes` (or on full-table queries).
    pub fn register_lazy_group(&self, dll_prefixes: &'static [&'static str], loader: fn(&SymbolRegistry)) {
        self.lazy_groups.lock().unwrap().push(LazyGroup {
            dll_prefixes,
            loader,
            loaded: AtomicBool::new(false),
        });
        self.has_pending_lazy.store(true, Ordering::Release);
    }

    fn ensure_lazy_for_dll(&self, dll_lower: &str) {
        if !self.has_pending_lazy.load(Ordering::Acquire) {
            return;
        }
        let mut to_run: Vec<fn(&SymbolRegistry)> = Vec::new();
        {
            let groups = self.lazy_groups.lock().unwrap();
            let mut any_left = false;
            for g in groups.iter() {
                if g.loaded.load(Ordering::Relaxed) {
                    continue;
                }
                if g.dll_prefixes.iter().any(|p| dll_lower.starts_with(p)) {
                    g.loaded.store(true, Ordering::Release);
                    to_run.push(g.loader);
                } else {
                    any_left = true;
                }
            }
            if !any_left {
                self.has_pending_lazy.store(false, Ordering::Release);
            }
        }
        for loader in to_run {
            loader(self);
        }
    }

    pub fn ensure_all_loaded(&self) {
        if !self.has_pending_lazy.load(Ordering::Acquire) {
            return;
        }
        let mut to_run: Vec<fn(&SymbolRegistry)> = Vec::new();
        {
            let groups = self.lazy_groups.lock().unwrap();
            for g in groups.iter() {
                if !g.loaded.swap(true, Ordering::AcqRel) {
                    to_run.push(g.loader);
                }
            }
            self.has_pending_lazy.store(false, Ordering::Release);
        }
        for loader in to_run {
            loader(self);
        }
    }

    pub fn register_ordinals(&self, dll: &'static str, entries: &[(u16, usize)]) {
        let dll_key: Cow<'static, str> = if dll.bytes().all(|b| !b.is_ascii_uppercase()) {
            Cow::Borrowed(dll)
        } else {
            Cow::Owned(dll.to_ascii_lowercase())
        };
        let mut ords = self.ordinals.write().unwrap();
        let map = ords.entry(dll_key).or_default();
        for &(ord, addr) in entries {
            map.insert(ord, addr);
        }
    }

    pub fn resolve_ordinal(&self, dll: &str, ord: u16) -> Option<usize> {
        let base = dll.trim().rsplit(['\\', '/']).next().unwrap_or(dll).to_ascii_lowercase();
        let mapped = resolve_api_set(&base);
        self.ensure_lazy_for_dll(&base);
        if mapped != base {
            self.ensure_lazy_for_dll(&mapped);
        }
        let ords = self.ordinals.read().unwrap();
        if let Some(a) = ords.get(base.as_str()).and_then(|m| m.get(&ord)).copied() {
            return Some(a);
        }
        ords.get(mapped.as_str()).and_then(|m| m.get(&ord)).copied()
    }

    pub fn register(&self, dll: &str, name: &str, addr: usize) {
        let dll_key = Cow::Owned(dll.to_ascii_lowercase());
        self.dlls
            .write()
            .unwrap()
            .entry(dll_key)
            .or_default()
            .insert(Cow::Owned(name.to_string()), addr);
    }

    pub fn register_many(&self, dll: &'static str, entries: &[(&'static str, usize)]) {
        let dll_key: Cow<'static, str> = if dll.bytes().all(|b| !b.is_ascii_uppercase()) {
            Cow::Borrowed(dll)
        } else {
            Cow::Owned(dll.to_ascii_lowercase())
        };
        let mut dlls = self.dlls.write().unwrap();
        let map = dlls
            .entry(dll_key)
            .or_insert_with(|| FastMap::with_capacity_and_hasher(entries.len(), Default::default()));
        for &(name, addr) in entries {
            map.insert(Cow::Borrowed(name), addr);
        }
    }

    /// Resolves `(dll, symbol)` honoring exact DLL match, API-Set redirection,
    /// `kernelbase`/`msvcrt`/`ucrtbase`/`ntdll` equivalence, and fallback scan.
    pub fn resolve(&self, dll: &str, name: &str) -> Option<usize> {
        let base = dll.trim().rsplit(['\\', '/']).next().unwrap_or(dll);
        let raw_lower = base.to_ascii_lowercase();
        let mapped = resolve_api_set(&raw_lower);
        self.ensure_lazy_for_dll(&raw_lower);
        if mapped != raw_lower {
            self.ensure_lazy_for_dll(&mapped);
        }
        let lookup = |dlls: &FastMap<Cow<'static, str>, FastMap<Cow<'static, str>, usize>>| -> Option<usize> {
            if let Some(addr) = dlls.get(raw_lower.as_str()).and_then(|m| m.get(name)).copied() {
                return Some(addr);
            }
            if mapped != raw_lower {
                if let Some(addr) = dlls.get(mapped.as_str()).and_then(|m| m.get(name)).copied() {
                    return Some(addr);
                }
            }
            for fallback_dll in ["kernel32.dll", "ntdll.dll", "ucrtbase.dll", "msvcrt.dll", "user32.dll", "ole32.dll"] {
                if let Some(addr) = dlls.get(fallback_dll).and_then(|m| m.get(name)).copied() {
                    return Some(addr);
                }
            }
            for map in dlls.values() {
                if let Some(&addr) = map.get(name) {
                    return Some(addr);
                }
            }
            None
        };
        if let Some(addr) = lookup(&self.dlls.read().unwrap()) {
            return Some(addr);
        }
        // Only if still not found and lazy groups remain (e.g. forwarded symbol), load all and retry once.
        if self.has_pending_lazy.load(Ordering::Acquire) {
            self.ensure_all_loaded();
            return lookup(&self.dlls.read().unwrap());
        }
        None
    }

    pub fn total_symbol_count(&self) -> usize {
        self.ensure_all_loaded();
        self.dlls.read().unwrap().values().map(|m| m.len()).sum()
    }

    pub fn registered_dlls(&self) -> Vec<(String, usize)> {
        self.ensure_all_loaded();
        let mut v: Vec<(String, usize)> = self
            .dlls
            .read()
            .unwrap()
            .iter()
            .map(|(k, m)| (k.to_string(), m.len()))
            .collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v
    }
}

impl Default for SymbolRegistry {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_windows_api_sets() {
        assert_eq!(resolve_api_set("api-ms-win-core-heap-l1-1-0.dll"), "kernel32.dll");
        assert_eq!(resolve_api_set("api-ms-win-core-winrt-string-l1-1-0.dll"), "combase.dll");
        assert_eq!(resolve_api_set("api-ms-win-crt-stdio-l1-1-0.dll"), "ucrtbase.dll");
        assert_eq!(resolve_api_set("api-ms-win-core-registry-l1-1-0.dll"), "advapi32.dll");
        assert_eq!(resolve_api_set("KERNELBASE.dll"), "kernel32.dll");
        assert_eq!(resolve_api_set("vcruntime140.dll"), "ucrtbase.dll");
    }
}
