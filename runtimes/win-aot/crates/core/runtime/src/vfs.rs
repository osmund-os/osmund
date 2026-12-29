//! Virtual Windows filesystem (`C:\` -> isolated prefix `drive_c`, `Z:\` -> `/`,
//! case-insensitive component resolution, `\??\` & `\\?\` normalization, UTF-16 helpers).

use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub struct VirtualFs {
    prefix_root: PathBuf,
    drive_c: PathBuf,
    cwd: Mutex<String>,
}

impl VirtualFs {
    pub fn new(prefix_root: PathBuf) -> Self {
        let drive_c = prefix_root.join("drive_c");
        let _ = std::fs::create_dir_all(drive_c.join("Windows/System32"));
        let _ = std::fs::create_dir_all(drive_c.join("Program Files"));
        let _ = std::fs::create_dir_all(drive_c.join("Users/obuntu/AppData/Local/Temp"));
        let _ = std::fs::create_dir_all(drive_c.join("Users/obuntu/AppData/Roaming"));
        Self {
            prefix_root,
            drive_c,
            cwd: Mutex::new("C:\\".to_string()),
        }
    }

    pub fn prefix_root(&self) -> &Path {
        &self.prefix_root
    }

    pub fn drive_c(&self) -> &Path {
        &self.drive_c
    }

    pub fn get_cwd(&self) -> String {
        self.cwd.lock().unwrap().clone()
    }

    pub fn set_cwd(&self, win_path: &str) {
        let normalized = win_path.replace('/', "\\");
        *self.cwd.lock().unwrap() = normalized;
    }

    /// Resolves any Windows/NT path (`C:\...`, `Z:\...`, `\??\C:\...`, `\\?\C:\...`,
    /// or relative path) into a host Linux `PathBuf` with case-insensitive matching.
    pub fn resolve_to_host(&self, win_path: &str) -> PathBuf {
        let mut s = win_path.trim();
        for prefix in ["\\??\\", "\\\\?\\", "\\\\.\\"] {
            if let Some(rest) = s.strip_prefix(prefix) {
                s = rest;
            }
        }
        // Already an absolute Linux path? Allow directly for CLI ergonomics.
        if s.starts_with('/') {
            return PathBuf::from(s);
        }
        let s_slash = s.replace('\\', "/");
        let (base, rel) = if s_slash.len() >= 2 && s_slash.as_bytes()[1] == b':' {
            let drive = (s_slash.as_bytes()[0] as char).to_ascii_uppercase();
            let rest = s_slash[2..].trim_start_matches('/');
            match drive {
                'Z' => (PathBuf::from("/"), rest.to_string()),
                _ => (self.drive_c.clone(), rest.to_string()),
            }
        } else {
            // Relative to current working directory
            let cur = self.get_cwd().replace('\\', "/");
            let combined = if cur.ends_with('/') {
                format!("{cur}{s_slash}")
            } else {
                format!("{cur}/{s_slash}")
            };
            return self.resolve_to_host(&combined);
        };

        resolve_case_insensitive(&base, &rel)
    }

    /// Converts a host Linux path back to a Windows path (`C:\...` if inside prefix, else `Z:\...`).
    pub fn host_to_win(&self, host: &Path) -> String {
        if let Ok(rel) = host.strip_prefix(&self.drive_c) {
            let s = rel.to_string_lossy().replace('/', "\\");
            return format!("C:\\{s}");
        }
        let s = host.to_string_lossy().trim_start_matches('/').replace('/', "\\");
        format!("Z:\\{s}")
    }
}

fn resolve_case_insensitive(base: &Path, rel: &str) -> PathBuf {
    let mut cur = base.to_path_buf();
    for part in rel.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            cur.pop();
            continue;
        }
        let exact = cur.join(part);
        if exact.exists() {
            cur = exact;
            continue;
        }
        let lower = part.to_ascii_lowercase();
        let mut matched = None;
        if let Ok(rd) = std::fs::read_dir(&cur) {
            for ent in rd.flatten() {
                if ent.file_name().to_string_lossy().to_ascii_lowercase() == lower {
                    matched = Some(ent.path());
                    break;
                }
            }
        }
        cur = matched.unwrap_or(exact);
    }
    cur
}

/// Reads a NUL-terminated UTF-16LE string from guest memory.
///
/// # Safety
/// `ptr` must point to a valid NUL-terminated UTF-16 buffer or be null.
pub unsafe fn read_utf16z(ptr: *const u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    while len < 65536 && unsafe { *ptr.add(len) } != 0 {
        len += 1;
    }
    let slice = unsafe { std::slice::from_raw_parts(ptr, len) };
    String::from_utf16_lossy(slice)
}

/// Reads a NUL-terminated ASCII/UTF-8 string from guest memory.
///
/// # Safety
/// `ptr` must point to a valid NUL-terminated C string or be null.
pub unsafe fn read_cstr(ptr: *const u8) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    while len < 65536 && unsafe { *ptr.add(len) } != 0 {
        len += 1;
    }
    let slice = unsafe { std::slice::from_raw_parts(ptr, len) };
    String::from_utf8_lossy(slice).into_owned()
}

/// Writes a UTF-16LE string + NUL terminator into `dst` up to `cap_u16` code units.
/// Returns the number of code units written (excluding NUL).
///
/// # Safety
/// `dst` must be valid for `cap_u16` `u16` writes if non-null.
pub unsafe fn write_utf16z(dst: *mut u16, cap_u16: usize, s: &str) -> usize {
    if dst.is_null() || cap_u16 == 0 {
        return 0;
    }
    let units: Vec<u16> = s.encode_utf16().collect();
    let n = units.len().min(cap_u16 - 1);
    unsafe {
        std::ptr::copy_nonoverlapping(units.as_ptr(), dst, n);
        *dst.add(n) = 0;
    }
    n
}

/// Writes an ASCII/UTF-8 string + NUL terminator into `dst` up to `cap` bytes.
///
/// # Safety
/// `dst` must be valid for `cap` byte writes if non-null.
pub unsafe fn write_cstr(dst: *mut u8, cap: usize, s: &str) -> usize {
    if dst.is_null() || cap == 0 {
        return 0;
    }
    let bytes = s.as_bytes();
    let n = bytes.len().min(cap - 1);
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst, n);
        *dst.add(n) = 0;
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vfs_resolves_drives_case_insensitively() {
        let tmp = std::env::temp_dir().join("obuntu_win_vfs_test");
        let _ = std::fs::remove_dir_all(&tmp);
        let vfs = VirtualFs::new(tmp.clone());
        let p = vfs.resolve_to_host("c:\\windows\\system32");
        assert!(p.exists());
        assert_eq!(vfs.resolve_to_host("Z:\\etc\\hosts"), PathBuf::from("/etc/hosts"));
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
