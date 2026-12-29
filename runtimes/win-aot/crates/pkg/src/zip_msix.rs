//! Pure-Rust `.zip` and `.msix` / `.appx` (`AppxManifest.xml`) parser & extractor.

use crate::deflate::inflate_raw;

#[derive(Debug, Clone)]
pub struct ZipEntry {
    pub name: String,
    pub compression: u16,
    pub uncompressed_size: u32,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, Default)]
pub struct AppxManifest {
    pub identity_name: Option<String>,
    pub publisher: Option<String>,
    pub version: Option<String>,
    pub display_name: Option<String>,
    pub executable: Option<String>,
    pub logo: Option<String>,
}

pub fn extract_zip_bytes(data: &[u8]) -> Result<Vec<ZipEntry>, String> {
    // Find End of Central Directory (PK\x05\x06) searching backwards within the trailing 66 KiB
    let search_start = data.len().saturating_sub(65558);
    let eocd_rel = data[search_start..]
        .windows(4)
        .rposition(|w| w == b"PK\x05\x06")
        .ok_or("missing ZIP EOCD signature")?;
    let eocd_pos = search_start + eocd_rel;
    if eocd_pos + 22 > data.len() {
        return Err("truncated ZIP EOCD".into());
    }
    let mut cd_count = u16::from_le_bytes([data[eocd_pos + 10], data[eocd_pos + 11]]) as usize;
    let mut cd_offset = u32::from_le_bytes(data[eocd_pos + 16..eocd_pos + 20].try_into().unwrap()) as usize;

    // Support ZIP64 EOCD Locator (PK\x06\x07) & ZIP64 EOCD (PK\x06\x06) used by Microsoft .msix / .msixbundle!
    if eocd_pos >= 20 && &data[eocd_pos - 20..eocd_pos - 16] == b"PK\x06\x07" {
        let z64_off = u64::from_le_bytes(data[eocd_pos - 12..eocd_pos - 4].try_into().unwrap()) as usize;
        if z64_off + 56 <= data.len() && &data[z64_off..z64_off + 4] == b"PK\x06\x06" {
            cd_count = u64::from_le_bytes(data[z64_off + 32..z64_off + 40].try_into().unwrap()) as usize;
            cd_offset = u64::from_le_bytes(data[z64_off + 48..z64_off + 56].try_into().unwrap()) as usize;
        }
    }

    let mut pos = cd_offset;
    let mut entries = Vec::with_capacity(cd_count.min(4096));
    for _ in 0..cd_count {
        if pos + 46 > data.len() || &data[pos..pos + 4] != b"PK\x01\x02" {
            break;
        }
        let comp = u16::from_le_bytes([data[pos + 10], data[pos + 11]]);
        let mut comp_sz = u32::from_le_bytes(data[pos + 20..pos + 24].try_into().unwrap()) as usize;
        let mut uncomp_sz = u32::from_le_bytes(data[pos + 24..pos + 28].try_into().unwrap()) as u64;
        let name_len = u16::from_le_bytes([data[pos + 28], data[pos + 29]]) as usize;
        let extra_len = u16::from_le_bytes([data[pos + 30], data[pos + 31]]) as usize;
        let comment_len = u16::from_le_bytes([data[pos + 32], data[pos + 33]]) as usize;
        let mut local_off = u32::from_le_bytes(data[pos + 42..pos + 46].try_into().unwrap()) as usize;
        let name = String::from_utf8_lossy(&data[pos + 46..pos + 46 + name_len]).into_owned();
        let extra = &data[pos + 46 + name_len..(pos + 46 + name_len + extra_len).min(data.len())];
        // Parse ZIP64 extended information extra field (header ID 0x0001)
        let mut ep = 0usize;
        while ep + 4 <= extra.len() {
            let id = u16::from_le_bytes([extra[ep], extra[ep + 1]]);
            let sz = u16::from_le_bytes([extra[ep + 2], extra[ep + 3]]) as usize;
            let body = &extra[ep + 4..(ep + 4 + sz).min(extra.len())];
            if id == 0x0001 {
                let mut cur = 0usize;
                if uncomp_sz == 0xFFFF_FFFF && cur + 8 <= body.len() {
                    uncomp_sz = u64::from_le_bytes(body[cur..cur + 8].try_into().unwrap());
                    cur += 8;
                }
                if comp_sz == 0xFFFF_FFFF && cur + 8 <= body.len() {
                    comp_sz = u64::from_le_bytes(body[cur..cur + 8].try_into().unwrap()) as usize;
                    cur += 8;
                }
                if local_off == 0xFFFF_FFFF && cur + 8 <= body.len() {
                    local_off = u64::from_le_bytes(body[cur..cur + 8].try_into().unwrap()) as usize;
                }
            }
            ep += 4 + sz;
        }
        pos += 46 + name_len + extra_len + comment_len;

        if name.ends_with('/') { continue; }
        if local_off + 30 > data.len() || &data[local_off..local_off + 4] != b"PK\x03\x04" {
            continue;
        }
        let l_name_len = u16::from_le_bytes([data[local_off + 26], data[local_off + 27]]) as usize;
        let l_extra_len = u16::from_le_bytes([data[local_off + 28], data[local_off + 29]]) as usize;
        let data_start = local_off + 30 + l_name_len + l_extra_len;
        if data_start + comp_sz > data.len() { continue; }
        let raw = &data[data_start..data_start + comp_sz];
        let payload = match comp {
            0 => raw.to_vec(),
            8 => inflate_raw(raw, &[])?,
            other => return Err(format!("unsupported ZIP compression method {other}")),
        };
        entries.push(ZipEntry {
            name,
            compression: comp,
            uncompressed_size: uncomp_sz.min(u32::MAX as u64) as u32,
            data: payload,
        });
    }
    Ok(entries)
}

pub fn parse_appx_manifest(xml: &str) -> AppxManifest {
    AppxManifest {
        identity_name: extract_xml_attr(xml, "Identity", "Name"),
        publisher: extract_xml_attr(xml, "Identity", "Publisher"),
        version: extract_xml_attr(xml, "Identity", "Version"),
        display_name: extract_xml_tag(xml, "DisplayName"),
        executable: extract_xml_attr(xml, "Application", "Executable"),
        logo: extract_xml_tag(xml, "Logo"),
    }
}

fn extract_xml_attr(xml: &str, tag: &str, attr: &str) -> Option<String> {
    let needle = format!("<{tag} ");
    let start = xml.find(&needle)?;
    let end = xml[start..].find('>')? + start;
    let slice = &xml[start..end];
    let pat = format!("{attr}=\"");
    let astart = slice.find(&pat)? + pat.len();
    let aend = slice[astart..].find('"')? + astart;
    Some(slice[astart..aend].to_string())
}

fn extract_xml_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let s = xml.find(&open)? + open.len();
    let e = xml[s..].find(&close)? + s;
    Some(xml[s..e].trim().to_string())
}

/// Builds a stored ZIP archive (useful for tests and `.msix` fixtures).
pub fn build_stored_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for &(name, data) in files {
        let local_off = out.len() as u32;
        let nb = name.as_bytes();
        out.extend_from_slice(b"PK\x03\x04");
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // store
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // crc
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(nb.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(nb);
        out.extend_from_slice(data);

        central.extend_from_slice(b"PK\x01\x02");
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(nb.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&local_off.to_le_bytes());
        central.extend_from_slice(nb);
    }
    let cd_off = out.len() as u32;
    let cd_sz = central.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(b"PK\x05\x06");
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_sz.to_le_bytes());
    out.extend_from_slice(&cd_off.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn msix_zip_and_manifest_extract_cleanly() {
        let manifest = r#"<Package><Identity Name="Obuntu.Demo" Version="1.0.0.0"/><Properties><DisplayName>Obuntu Demo</DisplayName></Properties><Applications><Application Executable="demo.exe"/></Applications></Package>"#;
        let zip = build_stored_zip(&[
            ("AppxManifest.xml", manifest.as_bytes()),
            ("demo.exe", b"MZ-demo"),
        ]);
        let entries = extract_zip_bytes(&zip).expect("extract zip");
        assert_eq!(entries.len(), 2);
        let m = parse_appx_manifest(std::str::from_utf8(&entries[0].data).unwrap());
        assert_eq!(m.display_name.as_deref(), Some("Obuntu Demo"));
        assert_eq!(m.executable.as_deref(), Some("demo.exe"));
    }
}
