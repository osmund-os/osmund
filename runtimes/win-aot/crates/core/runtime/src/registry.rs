//! In-memory + file-persisted Windows Registry (`HKLM`, `HKCU`, `HKCR`, `HKU`)
//! with zero third-party crates.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

pub const HKEY_CLASSES_ROOT: usize = 0x8000_0000;
pub const HKEY_CURRENT_USER: usize = 0x8000_0001;
pub const HKEY_LOCAL_MACHINE: usize = 0x8000_0002;
pub const HKEY_USERS: usize = 0x8000_0003;

pub const REG_NONE: u32 = 0;
pub const REG_SZ: u32 = 1;
pub const REG_EXPAND_SZ: u32 = 2;
pub const REG_BINARY: u32 = 3;
pub const REG_DWORD: u32 = 4;
pub const REG_MULTI_SZ: u32 = 7;
pub const REG_QWORD: u32 = 11;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegValue {
    pub kind: u32,
    pub data: Vec<u8>,
}

impl RegValue {
    pub fn sz(s: &str) -> Self {
        let mut data = Vec::with_capacity((s.len() + 1) * 2);
        for u in s.encode_utf16() {
            data.extend_from_slice(&u.to_le_bytes());
        }
        data.extend_from_slice(&0u16.to_le_bytes());
        Self { kind: REG_SZ, data }
    }

    pub fn dword(v: u32) -> Self {
        Self {
            kind: REG_DWORD,
            data: v.to_le_bytes().to_vec(),
        }
    }

    pub fn qword(v: u64) -> Self {
        Self {
            kind: REG_QWORD,
            data: v.to_le_bytes().to_vec(),
        }
    }

    pub fn binary(b: Vec<u8>) -> Self {
        Self {
            kind: REG_BINARY,
            data: b,
        }
    }
}

struct RegistryInner {
    /// Key path (uppercased, e.g. `HKLM\SOFTWARE\MICROSOFT\WINDOWS NT\CURRENTVERSION`)
    /// -> value name (uppercased, "" for default) -> RegValue
    keys: BTreeMap<String, BTreeMap<String, RegValue>>,
    open_handles: BTreeMap<usize, String>,
    next_handle: usize,
    persist_path: Option<PathBuf>,
}

pub struct RegistryStore {
    inner: Mutex<RegistryInner>,
}

impl RegistryStore {
    pub fn new(persist_path: Option<PathBuf>) -> Self {
        let mut keys: BTreeMap<String, BTreeMap<String, RegValue>> = BTreeMap::new();
        // Seed standard Windows 11 system keys so apps see an authentic environment
        let mut cv = BTreeMap::new();
        cv.insert("PRODUCTNAME".into(), RegValue::sz("Windows 11 Pro"));
        cv.insert("CURRENTVERSION".into(), RegValue::sz("6.3"));
        cv.insert("CURRENTBUILD".into(), RegValue::sz("22631"));
        cv.insert("CURRENTBUILDNUMBER".into(), RegValue::sz("22631"));
        cv.insert("CURRENTMAJORVERSIONNUMBER".into(), RegValue::dword(10));
        cv.insert("CURRENTMINORVERSIONNUMBER".into(), RegValue::dword(0));
        cv.insert("SYSTEMROOT".into(), RegValue::sz("C:\\Windows"));
        keys.insert(
            "HKLM\\SOFTWARE\\MICROSOFT\\WINDOWS NT\\CURRENTVERSION".into(),
            cv,
        );
        keys.insert("HKCU\\SOFTWARE".into(), BTreeMap::new());
        keys.insert("HKLM\\SOFTWARE".into(), BTreeMap::new());

        let store = Self {
            inner: Mutex::new(RegistryInner {
                keys,
                open_handles: BTreeMap::new(),
                next_handle: 0x0001_0000,
                persist_path: persist_path.clone(),
            }),
        };
        if let Some(ref p) = persist_path {
            store.load_from_file(p);
        }
        store
    }

    pub fn resolve_root_path(&self, hkey: usize, subkey: &str) -> Option<String> {
        let g = self.inner.lock().unwrap();
        let base = match hkey {
            HKEY_CLASSES_ROOT => "HKCR".to_string(),
            HKEY_CURRENT_USER => "HKCU".to_string(),
            HKEY_LOCAL_MACHINE => "HKLM".to_string(),
            HKEY_USERS => "HKU".to_string(),
            other => g.open_handles.get(&other)?.clone(),
        };
        let sub = subkey.trim().trim_matches('\\').replace('/', "\\");
        if sub.is_empty() {
            Some(base)
        } else {
            Some(format!("{base}\\{}", sub.to_ascii_uppercase()))
        }
    }

    pub fn create_key(&self, hkey: usize, subkey: &str) -> Option<usize> {
        let full = self.resolve_root_path(hkey, subkey)?;
        let mut g = self.inner.lock().unwrap();
        g.keys.entry(full.clone()).or_default();
        let h = g.next_handle;
        g.next_handle += 4;
        g.open_handles.insert(h, full);
        drop(g);
        self.save_if_configured();
        Some(h)
    }

    pub fn open_key(&self, hkey: usize, subkey: &str) -> Option<usize> {
        let full = self.resolve_root_path(hkey, subkey)?;
        let mut g = self.inner.lock().unwrap();
        if !g.keys.contains_key(&full) {
            return None;
        }
        let h = g.next_handle;
        g.next_handle += 4;
        g.open_handles.insert(h, full);
        Some(h)
    }

    pub fn close_key(&self, hkey: usize) -> bool {
        let mut g = self.inner.lock().unwrap();
        g.open_handles.remove(&hkey).is_some()
    }

    pub fn set_value(&self, hkey: usize, name: &str, val: RegValue) -> bool {
        let Some(full) = self.resolve_root_path(hkey, "") else {
            return false;
        };
        {
            let mut g = self.inner.lock().unwrap();
            g.keys
                .entry(full)
                .or_default()
                .insert(name.to_ascii_uppercase(), val);
        }
        self.save_if_configured();
        true
    }

    pub fn query_value(&self, hkey: usize, name: &str) -> Option<RegValue> {
        let full = self.resolve_root_path(hkey, "")?;
        let g = self.inner.lock().unwrap();
        g.keys.get(&full)?.get(&name.to_ascii_uppercase()).cloned()
    }

    pub fn delete_value(&self, hkey: usize, name: &str) -> bool {
        let Some(full) = self.resolve_root_path(hkey, "") else {
            return false;
        };
        let removed = {
            let mut g = self.inner.lock().unwrap();
            g.keys
                .get_mut(&full)
                .and_then(|m| m.remove(&name.to_ascii_uppercase()))
                .is_some()
        };
        if removed {
            self.save_if_configured();
        }
        removed
    }

    pub fn enum_value(&self, hkey: usize, index: usize) -> Option<(String, RegValue)> {
        let full = self.resolve_root_path(hkey, "")?;
        let g = self.inner.lock().unwrap();
        let vals = g.keys.get(&full)?;
        vals.iter().nth(index).map(|(k, v)| (k.clone(), v.clone()))
    }

    pub fn set_key_value_path(&self, root_hkey: usize, subkey: &str, name: &str, val: RegValue) {
        if let Some(h) = self.create_key(root_hkey, subkey) {
            self.set_value(h, name, val);
            self.close_key(h);
        }
    }

    fn save_if_configured(&self) {
        let g = self.inner.lock().unwrap();
        let Some(ref path) = g.persist_path else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        // Simple deterministic line-oriented format: KEY\tNAME\tKIND\tHEXDATA
        let mut out = String::new();
        for (k, vals) in &g.keys {
            if vals.is_empty() {
                out.push_str(k);
                out.push_str("\t\t0\t\n");
            }
            for (n, v) in vals {
                out.push_str(k);
                out.push('\t');
                out.push_str(n);
                out.push('\t');
                out.push_str(&v.kind.to_string());
                out.push('\t');
                for b in &v.data {
                    use std::fmt::Write;
                    let _ = write!(out, "{b:02x}");
                }
                out.push('\n');
            }
        }
        let _ = std::fs::write(path, out);
    }

    fn load_from_file(&self, path: &PathBuf) {
        let Ok(text) = std::fs::read_to_string(path) else {
            return;
        };
        let mut g = self.inner.lock().unwrap();
        for line in text.lines() {
            let mut parts = line.split('\t');
            let Some(k) = parts.next() else { continue };
            let Some(n) = parts.next() else { continue };
            let Some(kind_s) = parts.next() else { continue };
            let Some(hex) = parts.next() else { continue };
            let Ok(kind) = kind_s.parse::<u32>() else { continue };
            let entry = g.keys.entry(k.to_string()).or_default();
            if kind != 0 || !hex.is_empty() {
                let mut data = Vec::with_capacity(hex.len() / 2);
                let hb = hex.as_bytes();
                for pair in hb.chunks_exact(2) {
                    if let Ok(s) = std::str::from_utf8(pair) {
                        if let Ok(byte) = u8::from_str_radix(s, 16) {
                            data.push(byte);
                        }
                    }
                }
                entry.insert(n.to_string(), RegValue { kind, data });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_persists_and_reloads_values() {
        let path = std::env::temp_dir().join("obuntu_win_reg_test.tsv");
        let _ = std::fs::remove_file(&path);
        {
            let reg = RegistryStore::new(Some(path.clone()));
            let h = reg.create_key(HKEY_CURRENT_USER, "Software\\ObuntuTest").unwrap();
            assert!(reg.set_value(h, "Answer", RegValue::dword(42)));
            assert!(reg.set_value(h, "Greeting", RegValue::sz("Hello Obuntu")));
            reg.close_key(h);
        }
        {
            let reg2 = RegistryStore::new(Some(path.clone()));
            let h = reg2.open_key(HKEY_CURRENT_USER, "software\\obuntutest").unwrap();
            assert_eq!(reg2.query_value(h, "answer"), Some(RegValue::dword(42)));
            assert_eq!(reg2.query_value(h, "GREETING"), Some(RegValue::sz("Hello Obuntu")));
        }
        let _ = std::fs::remove_file(&path);
    }
}
