#![forbid(unsafe_code)]
//! Android Binary XML (`AXML`) parser for `AndroidManifest.xml` and `ARSC` resource string pool.

const RES_STRING_POOL_TYPE: u16 = 0x0001;
const RES_TABLE_TYPE: u16 = 0x0002;
const RES_XML_TYPE: u16 = 0x0003;
const RES_XML_START_ELEMENT_TYPE: u16 = 0x0102;
const RES_XML_END_ELEMENT_TYPE: u16 = 0x0103;

const UTF8_FLAG: u32 = 1 << 8;
const TYPE_STRING: u8 = 0x03;
const TYPE_INT_DEC: u8 = 0x10;
const TYPE_INT_HEX: u8 = 0x11;
const TYPE_INT_BOOLEAN: u8 = 0x12;

/// Parsed summary of `AndroidManifest.xml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AndroidManifest {
    pub package_name: String,
    pub version_code: u32,
    pub version_name: String,
    pub min_sdk: u32,
    pub target_sdk: u32,
    pub main_activity: Option<String>,
    pub permissions: Vec<String>,
}

/// Parses an Android Binary XML (`AXML`) `AndroidManifest.xml` payload.
pub fn parse_axml_manifest(bytes: &[u8]) -> Result<AndroidManifest, String> {
    if bytes.len() < 8 {
        return Err("AXML payload too short".into());
    }
    let root_type = u16::from_le_bytes([bytes[0], bytes[1]]);
    if root_type != RES_XML_TYPE {
        return Err(format!("expected RES_XML_TYPE (0x0003), got {root_type:#06x}"));
    }
    let root_header = u16::from_le_bytes([bytes[2], bytes[3]]) as usize;
    let total_size = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
    if total_size > bytes.len() || root_header > total_size {
        return Err("AXML root chunk size out of bounds".into());
    }

    let mut strings: Vec<String> = Vec::new();
    let mut package_name = String::new();
    let mut version_code = 0u32;
    let mut version_name = String::new();
    let mut min_sdk = 21u32;
    let mut target_sdk = 34u32;
    let mut main_activity: Option<String> = None;
    let mut permissions: Vec<String> = Vec::new();

    let mut pos = root_header;
    while pos + 8 <= total_size {
        let chunk_type = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]);
        let header_size = u16::from_le_bytes([bytes[pos + 2], bytes[pos + 3]]) as usize;
        let chunk_size = u32::from_le_bytes([
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ]) as usize;
        if chunk_size < 8 || pos + chunk_size > total_size || header_size > chunk_size {
            return Err("malformed AXML chunk header".into());
        }
        let chunk = &bytes[pos..pos + chunk_size];

        match chunk_type {
            RES_STRING_POOL_TYPE => {
                strings = parse_string_pool(chunk)?;
            }
            RES_XML_START_ELEMENT_TYPE => {
                if chunk.len() < 36 {
                    return Err("truncated AXML START_ELEMENT chunk".into());
                }
                let name_idx = u32::from_le_bytes([chunk[20], chunk[21], chunk[22], chunk[23]]) as usize;
                let attr_start = u16::from_le_bytes([chunk[24], chunk[25]]) as usize;
                let attr_size = u16::from_le_bytes([chunk[26], chunk[27]]) as usize;
                let attr_count = u16::from_le_bytes([chunk[28], chunk[29]]) as usize;
                let elem_name = strings.get(name_idx).map(String::as_str).unwrap_or("");

                let attrs_base = header_size + attr_start;
                for i in 0..attr_count {
                    let aoff = attrs_base + i * attr_size;
                    if aoff + 20 > chunk.len() {
                        break;
                    }
                    let aname_idx = u32::from_le_bytes([
                        chunk[aoff + 4],
                        chunk[aoff + 5],
                        chunk[aoff + 6],
                        chunk[aoff + 7],
                    ]) as usize;
                    let raw_val_idx = u32::from_le_bytes([
                        chunk[aoff + 8],
                        chunk[aoff + 9],
                        chunk[aoff + 10],
                        chunk[aoff + 11],
                    ]);
                    let val_type = chunk[aoff + 15];
                    let val_data = u32::from_le_bytes([
                        chunk[aoff + 16],
                        chunk[aoff + 17],
                        chunk[aoff + 18],
                        chunk[aoff + 19],
                    ]);
                    let attr_name = strings.get(aname_idx).map(String::as_str).unwrap_or("");
                    let str_val = if val_type == TYPE_STRING {
                        strings.get(val_data as usize).cloned()
                    } else if raw_val_idx != u32::MAX {
                        strings.get(raw_val_idx as usize).cloned()
                    } else {
                        None
                    };
                    let int_val = match val_type {
                        TYPE_INT_DEC | TYPE_INT_HEX | TYPE_INT_BOOLEAN => Some(val_data),
                        _ => None,
                    };

                    match (elem_name, attr_name) {
                        ("manifest", "package") => {
                            if let Some(s) = str_val {
                                package_name = s;
                            }
                        }
                        ("manifest", "versionCode") => {
                            if let Some(v) = int_val {
                                version_code = v;
                            }
                        }
                        ("manifest", "versionName") => {
                            if let Some(s) = str_val {
                                version_name = s;
                            }
                        }
                        ("uses-sdk", "minSdkVersion") => {
                            if let Some(v) = int_val {
                                min_sdk = v;
                            }
                        }
                        ("uses-sdk", "targetSdkVersion") => {
                            if let Some(v) = int_val {
                                target_sdk = v;
                            }
                        }
                        ("uses-permission", "name") => {
                            if let Some(s) = str_val {
                                permissions.push(s);
                            }
                        }
                        ("activity", "name") => {
                            if main_activity.is_none() {
                                main_activity = str_val;
                            }
                        }
                        _ => {}
                    }
                }
            }
            RES_XML_END_ELEMENT_TYPE => {}
            _ => {}
        }

        pos += chunk_size;
    }

    if package_name.is_empty() {
        return Err("AndroidManifest.xml missing required manifest package attribute".into());
    }

    Ok(AndroidManifest {
        package_name,
        version_code,
        version_name,
        min_sdk,
        target_sdk,
        main_activity,
        permissions,
    })
}

/// Extracts the global string pool from an Android `resources.arsc` binary resource table.
pub fn parse_arsc_string_pool(bytes: &[u8]) -> Result<Vec<String>, String> {
    if bytes.len() < 12 {
        return Err("resources.arsc too short".into());
    }
    let table_type = u16::from_le_bytes([bytes[0], bytes[1]]);
    if table_type != RES_TABLE_TYPE {
        return Err(format!("expected RES_TABLE_TYPE (0x0002), got {table_type:#06x}"));
    }
    let header_size = u16::from_le_bytes([bytes[2], bytes[3]]) as usize;
    if header_size + 8 > bytes.len() {
        return Err("resources.arsc missing string pool chunk".into());
    }
    let pool_type = u16::from_le_bytes([bytes[header_size], bytes[header_size + 1]]);
    if pool_type != RES_STRING_POOL_TYPE {
        return Err("resources.arsc first child is not RES_STRING_POOL_TYPE".into());
    }
    let pool_size = u32::from_le_bytes([
        bytes[header_size + 4],
        bytes[header_size + 5],
        bytes[header_size + 6],
        bytes[header_size + 7],
    ]) as usize;
    if header_size + pool_size > bytes.len() {
        return Err("resources.arsc string pool overflows file".into());
    }
    parse_string_pool(&bytes[header_size..header_size + pool_size])
}

pub fn parse_string_pool(chunk: &[u8]) -> Result<Vec<String>, String> {
    if chunk.len() < 28 {
        return Err("RES_STRING_POOL chunk too short".into());
    }
    let string_count = u32::from_le_bytes([chunk[8], chunk[9], chunk[10], chunk[11]]) as usize;
    let flags = u32::from_le_bytes([chunk[16], chunk[17], chunk[18], chunk[19]]);
    let strings_start = u32::from_le_bytes([chunk[20], chunk[21], chunk[22], chunk[23]]) as usize;
    let is_utf8 = (flags & UTF8_FLAG) != 0;

    let mut out = Vec::with_capacity(string_count);
    for i in 0..string_count {
        let off_pos = 28 + i * 4;
        if off_pos + 4 > chunk.len() {
            return Err("string pool offset table truncated".into());
        }
        let rel = u32::from_le_bytes([
            chunk[off_pos],
            chunk[off_pos + 1],
            chunk[off_pos + 2],
            chunk[off_pos + 3],
        ]) as usize;
        let p = strings_start + rel;
        if p >= chunk.len() {
            return Err("string pool entry offset out of bounds".into());
        }
        if is_utf8 {
            let (mut cur, _) = decode_len8(chunk, p)?;
            let (str_start, byte_len) = decode_len8(chunk, cur)?;
            cur = str_start;
            let end = cur + byte_len;
            if end > chunk.len() {
                return Err("UTF-8 string overflows string pool".into());
            }
            let s = std::str::from_utf8(&chunk[cur..end])
                .map_err(|_| "invalid UTF-8 in AXML string pool".to_string())?;
            out.push(s.to_string());
        } else {
            if p + 2 > chunk.len() {
                return Err("UTF-16 string length truncated".into());
            }
            let char_len = u16::from_le_bytes([chunk[p], chunk[p + 1]]) as usize;
            let start = p + 2;
            let end = start + char_len * 2;
            if end > chunk.len() {
                return Err("UTF-16 string overflows string pool".into());
            }
            let mut units = Vec::with_capacity(char_len);
            for idx in (start..end).step_by(2) {
                units.push(u16::from_le_bytes([chunk[idx], chunk[idx + 1]]));
            }
            let s = String::from_utf16(&units)
                .map_err(|_| "invalid UTF-16 in AXML string pool".to_string())?;
            out.push(s);
        }
    }
    Ok(out)
}

fn decode_len8(buf: &[u8], pos: usize) -> Result<(usize, usize), String> {
    let b0 = *buf.get(pos).ok_or_else(|| "truncated UTF-8 length".to_string())?;
    if (b0 & 0x80) == 0 {
        Ok((pos + 1, b0 as usize))
    } else {
        let b1 = *buf
            .get(pos + 1)
            .ok_or_else(|| "truncated 2-byte UTF-8 length".to_string())?;
        Ok((pos + 2, (((b0 & 0x7F) as usize) << 8) | (b1 as usize)))
    }
}

/// Helper for tests and synthetic APK generation: encodes a valid binary AXML `AndroidManifest.xml`.
pub fn encode_synthetic_axml_manifest(
    package_name: &str,
    version_code: u32,
    version_name: &str,
    main_activity: &str,
    permissions: &[&str],
) -> Vec<u8> {
    let mut pool_strings: Vec<String> = vec![
        "manifest".into(),
        "package".into(),
        package_name.into(),
        "versionCode".into(),
        "versionName".into(),
        version_name.into(),
        "uses-sdk".into(),
        "minSdkVersion".into(),
        "targetSdkVersion".into(),
        "activity".into(),
        "name".into(),
        main_activity.into(),
        "uses-permission".into(),
    ];
    let perm_start_idx = pool_strings.len();
    for &p in permissions {
        pool_strings.push(p.into());
    }

    // Build RES_STRING_POOL (UTF-8)
    let mut offsets = Vec::new();
    let mut data_buf = Vec::new();
    for s in &pool_strings {
        offsets.push(data_buf.len() as u32);
        let b = s.as_bytes();
        data_buf.push(s.chars().count() as u8);
        data_buf.push(b.len() as u8);
        data_buf.extend_from_slice(b);
        data_buf.push(0);
    }
    while data_buf.len() % 4 != 0 {
        data_buf.push(0);
    }
    let strings_start = 28 + offsets.len() * 4;
    let pool_size = strings_start + data_buf.len();
    let mut pool_chunk = Vec::with_capacity(pool_size);
    pool_chunk.extend_from_slice(&RES_STRING_POOL_TYPE.to_le_bytes());
    pool_chunk.extend_from_slice(&28u16.to_le_bytes());
    pool_chunk.extend_from_slice(&(pool_size as u32).to_le_bytes());
    pool_chunk.extend_from_slice(&(pool_strings.len() as u32).to_le_bytes());
    pool_chunk.extend_from_slice(&0u32.to_le_bytes()); // styleCount
    pool_chunk.extend_from_slice(&UTF8_FLAG.to_le_bytes());
    pool_chunk.extend_from_slice(&(strings_start as u32).to_le_bytes());
    pool_chunk.extend_from_slice(&0u32.to_le_bytes()); // stylesStart
    for off in offsets {
        pool_chunk.extend_from_slice(&off.to_le_bytes());
    }
    pool_chunk.extend_from_slice(&data_buf);

    let mut body = Vec::new();
    body.extend_from_slice(&pool_chunk);

    // <manifest package=... versionCode=... versionName=...>
    push_start_elem(
        &mut body,
        0,
        &[
            (1, 2, TYPE_STRING, 2),
            (3, u32::MAX, TYPE_INT_DEC, version_code),
            (4, 5, TYPE_STRING, 5),
        ],
    );
    // <uses-sdk minSdkVersion=26 targetSdkVersion=35 />
    push_start_elem(
        &mut body,
        6,
        &[
            (7, u32::MAX, TYPE_INT_DEC, 26),
            (8, u32::MAX, TYPE_INT_DEC, 35),
        ],
    );
    // <uses-permission name=... />
    for i in 0..permissions.len() {
        let idx = (perm_start_idx + i) as u32;
        push_start_elem(&mut body, 12, &[(10, idx, TYPE_STRING, idx)]);
    }
    // <activity name=... />
    push_start_elem(&mut body, 9, &[(10, 11, TYPE_STRING, 11)]);

    let total_size = 8 + body.len();
    let mut out = Vec::with_capacity(total_size);
    out.extend_from_slice(&RES_XML_TYPE.to_le_bytes());
    out.extend_from_slice(&8u16.to_le_bytes());
    out.extend_from_slice(&(total_size as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

fn push_start_elem(out: &mut Vec<u8>, name_idx: u32, attrs: &[(u32, u32, u8, u32)]) {
    let chunk_size = 36 + attrs.len() * 20;
    out.extend_from_slice(&RES_XML_START_ELEMENT_TYPE.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes()); // header_size
    out.extend_from_slice(&(chunk_size as u32).to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes()); // lineNumber
    out.extend_from_slice(&u32::MAX.to_le_bytes()); // comment
    out.extend_from_slice(&u32::MAX.to_le_bytes()); // ns
    out.extend_from_slice(&name_idx.to_le_bytes());
    out.extend_from_slice(&20u16.to_le_bytes()); // attr_start (relative to header_size)
    out.extend_from_slice(&20u16.to_le_bytes()); // attr_size
    out.extend_from_slice(&(attrs.len() as u16).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // idIndex
    out.extend_from_slice(&0u16.to_le_bytes()); // classIndex
    out.extend_from_slice(&0u16.to_le_bytes()); // styleIndex
    for &(aname, raw_str, val_type, val_data) in attrs {
        out.extend_from_slice(&u32::MAX.to_le_bytes()); // ns
        out.extend_from_slice(&aname.to_le_bytes());
        out.extend_from_slice(&raw_str.to_le_bytes());
        out.extend_from_slice(&8u16.to_le_bytes()); // TypedValue size
        out.push(0); // res0
        out.push(val_type);
        out.extend_from_slice(&val_data.to_le_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_synthetic_axml_manifest() {
        let axml = encode_synthetic_axml_manifest(
            "uk.osmund.calculator",
            42,
            "1.4.2",
            ".MainActivity",
            &["android.permission.VIBRATE"],
        );
        let manifest = parse_axml_manifest(&axml).unwrap();
        assert_eq!(manifest.package_name, "uk.osmund.calculator");
        assert_eq!(manifest.version_code, 42);
        assert_eq!(manifest.version_name, "1.4.2");
        assert_eq!(manifest.min_sdk, 26);
        assert_eq!(manifest.target_sdk, 35);
        assert_eq!(manifest.main_activity.as_deref(), Some(".MainActivity"));
        assert_eq!(manifest.permissions, vec!["android.permission.VIBRATE"]);
    }
}
