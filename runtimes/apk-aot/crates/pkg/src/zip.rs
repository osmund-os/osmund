#![forbid(unsafe_code)]
//! Pure-Rust ZIP archive reader (Stored + Deflated) with path-traversal protection
//! and APK Signature Scheme v2/v3 signing-block detection.

use crate::inflate::inflate_raw;

const EOCD_SIG: u32 = 0x0605_4B50;
const CD_SIG: u32 = 0x0201_4B50;
const LOCAL_SIG: u32 = 0x0403_4B50;
const APK_SIG_BLOCK_MAGIC: &[u8; 16] = b"APK Sig Block 42";

/// Metadata for one entry in a ZIP / APK archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZipEntryInfo {
    pub name: String,
    pub compression_method: u16,
    pub crc32: u32,
    pub compressed_size: u32,
    pub uncompressed_size: u32,
    pub local_header_offset: u32,
}

/// Parsed in-memory ZIP archive (zero-copy over `&[u8]` until decompression).
#[derive(Debug, Clone)]
pub struct ZipArchive<'a> {
    data: &'a [u8],
    entries: Vec<ZipEntryInfo>,
    has_apk_v2_sig_block: bool,
}

impl<'a> ZipArchive<'a> {
    pub fn parse(data: &'a [u8]) -> Result<Self, String> {
        if data.len() < 22 {
            return Err("ZIP archive too short".into());
        }
        let search_start = data.len().saturating_sub(22 + 65535);
        let mut eocd_pos = None;
        for pos in (search_start..=data.len() - 22).rev() {
            if read_u32_le(data, pos)? == EOCD_SIG {
                let comment_len = read_u16_le(data, pos + 20)? as usize;
                if pos + 22 + comment_len == data.len() {
                    eocd_pos = Some(pos);
                    break;
                }
            }
        }
        let eocd = eocd_pos.ok_or_else(|| "missing ZIP End of Central Directory record".to_string())?;
        let total_entries = read_u16_le(data, eocd + 10)? as usize;
        let cd_size = read_u32_le(data, eocd + 12)? as usize;
        let cd_offset = read_u32_le(data, eocd + 16)? as usize;

        if cd_offset.saturating_add(cd_size) > data.len() {
            return Err("ZIP central directory extends past EOF".into());
        }

        let has_apk_v2_sig_block = cd_offset >= 24
            && &data[cd_offset - 16..cd_offset] == APK_SIG_BLOCK_MAGIC;

        let mut entries = Vec::with_capacity(total_entries);
        let mut cursor = cd_offset;
        let cd_end = cd_offset + cd_size;

        for _ in 0..total_entries {
            if cursor + 46 > cd_end {
                return Err("truncated ZIP central directory entry".into());
            }
            if read_u32_le(data, cursor)? != CD_SIG {
                return Err("invalid ZIP central directory signature".into());
            }
            let compression_method = read_u16_le(data, cursor + 10)?;
            let crc32 = read_u32_le(data, cursor + 16)?;
            let compressed_size = read_u32_le(data, cursor + 20)?;
            let uncompressed_size = read_u32_le(data, cursor + 24)?;
            let name_len = read_u16_le(data, cursor + 28)? as usize;
            let extra_len = read_u16_le(data, cursor + 30)? as usize;
            let comment_len = read_u16_le(data, cursor + 32)? as usize;
            let local_header_offset = read_u32_le(data, cursor + 42)?;

            let name_start = cursor + 46;
            let name_end = name_start + name_len;
            if name_end + extra_len + comment_len > cd_end {
                return Err("ZIP entry metadata overflows central directory".into());
            }
            let name = std::str::from_utf8(&data[name_start..name_end])
                .map_err(|_| "ZIP entry filename is not valid UTF-8".to_string())?
                .to_string();
            validate_archive_entry_name(&name)?;

            entries.push(ZipEntryInfo {
                name,
                compression_method,
                crc32,
                compressed_size,
                uncompressed_size,
                local_header_offset,
            });
            cursor = name_end + extra_len + comment_len;
        }

        Ok(Self {
            data,
            entries,
            has_apk_v2_sig_block,
        })
    }

    pub fn entries(&self) -> &[ZipEntryInfo] {
        &self.entries
    }

    pub fn has_apk_v2_sig_block(&self) -> bool {
        self.has_apk_v2_sig_block
    }

    pub fn find(&self, name: &str) -> Option<&ZipEntryInfo> {
        self.entries.iter().find(|e| e.name == name)
    }

    pub fn read_entry(&self, name: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
        let entry = self
            .find(name)
            .ok_or_else(|| format!("entry '{name}' not found in archive"))?;
        self.read_entry_info(entry, max_bytes)
    }

    pub fn read_entry_info(
        &self,
        entry: &ZipEntryInfo,
        max_bytes: usize,
    ) -> Result<Vec<u8>, String> {
        if (entry.uncompressed_size as usize) > max_bytes {
            return Err(format!(
                "entry '{}' uncompressed size {} exceeds limit {}",
                entry.name, entry.uncompressed_size, max_bytes
            ));
        }
        let off = entry.local_header_offset as usize;
        if off + 30 > self.data.len() || read_u32_le(self.data, off)? != LOCAL_SIG {
            return Err(format!("corrupt local file header for '{}'", entry.name));
        }
        let name_len = read_u16_le(self.data, off + 26)? as usize;
        let extra_len = read_u16_le(self.data, off + 28)? as usize;
        let data_start = off + 30 + name_len + extra_len;
        let data_end = data_start.saturating_add(entry.compressed_size as usize);
        if data_end > self.data.len() {
            return Err(format!("truncated payload for '{}'", entry.name));
        }
        let raw = &self.data[data_start..data_end];
        let out = match entry.compression_method {
            0 => raw.to_vec(),
            8 => inflate_raw(raw, max_bytes)?,
            other => {
                return Err(format!(
                    "unsupported ZIP compression method {other} for '{}'",
                    entry.name
                ))
            }
        };
        if out.len() != entry.uncompressed_size as usize {
            return Err(format!(
                "size mismatch for '{}': expected {}, got {}",
                entry.name,
                entry.uncompressed_size,
                out.len()
            ));
        }
        let actual_crc = crc32_ieee(&out);
        if actual_crc != entry.crc32 {
            return Err(format!(
                "CRC32 mismatch for '{}': expected {:#010x}, got {:#010x}",
                entry.name, entry.crc32, actual_crc
            ));
        }
        Ok(out)
    }
}

/// Builds a valid Stored ZIP archive in memory (used by tests and sample APK/IPA generators).
pub fn build_stored_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();

    for &(name, content) in files {
        let local_offset = out.len() as u32;
        let crc = crc32_ieee(content);
        let size = content.len() as u32;
        let name_bytes = name.as_bytes();

        // Local file header
        out.extend_from_slice(&LOCAL_SIG.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0u16.to_le_bytes()); // flags
        out.extend_from_slice(&0u16.to_le_bytes()); // method = Stored
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0u16.to_le_bytes()); // mod date
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(content);

        // Central directory header
        central.extend_from_slice(&CD_SIG.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&local_offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
    }

    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    out.extend_from_slice(&central);

    // End of central directory
    out.extend_from_slice(&EOCD_SIG.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

pub fn crc32_ieee(bytes: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn validate_archive_entry_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.starts_with('/') || name.starts_with('\\') || name.contains('\0') {
        return Err(format!("unsafe archive entry path: {name:?}"));
    }
    for seg in name.split(['/', '\\']) {
        if seg == ".." {
            return Err(format!("path traversal rejected in archive entry: {name:?}"));
        }
    }
    Ok(())
}

fn read_u16_le(buf: &[u8], off: usize) -> Result<u16, String> {
    let slice = buf
        .get(off..off + 2)
        .ok_or_else(|| "unexpected EOF reading u16".to_string())?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32_le(buf: &[u8], off: usize) -> Result<u32, String> {
    let slice = buf
        .get(off..off + 4)
        .ok_or_else(|| "unexpected EOF reading u32".to_string())?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zip_roundtrip_and_path_traversal_rejection() {
        let zip = build_stored_zip(&[
            ("AndroidManifest.xml", b"manifest"),
            ("classes.dex", b"dex\n039\0"),
        ]);
        let archive = ZipArchive::parse(&zip).unwrap();
        assert_eq!(archive.entries().len(), 2);
        assert_eq!(archive.read_entry("AndroidManifest.xml", 1024).unwrap(), b"manifest");
        assert_eq!(archive.read_entry("classes.dex", 1024).unwrap(), b"dex\n039\0");

        let evil = build_stored_zip(&[("../etc/passwd", b"nope")]);
        assert!(ZipArchive::parse(&evil).is_err());
    }
}
