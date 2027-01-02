#![forbid(unsafe_code)]
//! Pure-Rust Android `resources.arsc` binary resource table parser (`RES_TABLE_TYPE`,
//! `RES_TABLE_PACKAGE_TYPE`, `RES_TABLE_TYPE_TYPE`) resolving `@string/`, `@color/`,
//! and `@dimen/` 32-bit resource IDs (`0xPPTTEEEE`).
//!
//! Zero `dyn`, zero unsafe, zero third-party crates.

use std::collections::BTreeMap;

use crate::axml::parse_string_pool;

const RES_STRING_POOL_TYPE: u16 = 0x0001;
const RES_TABLE_TYPE: u16 = 0x0002;
const RES_TABLE_PACKAGE_TYPE: u16 = 0x0200;
const RES_TABLE_TYPE_TYPE: u16 = 0x0201;

const TYPE_STRING: u8 = 0x03;
const TYPE_DIMENSION: u8 = 0x05;
const TYPE_INT_DEC: u8 = 0x10;
const TYPE_INT_HEX: u8 = 0x11;
const TYPE_INT_BOOLEAN: u8 = 0x12;
const TYPE_INT_COLOR_ARGB8: u8 = 0x1C;
const TYPE_INT_COLOR_RGB8: u8 = 0x1D;

/// Resolved value from an Android `resources.arsc` resource table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResourceValue {
    String(String),
    Int(i32),
    Bool(bool),
    /// Packed `0xAARRGGBB` color.
    ColorArgb(u32),
    DimensionPx(u32),
}

/// Parsed Android `resources.arsc` resource table indexed by 32-bit resource ID (`0x7fXXYYYY`).
#[derive(Debug, Clone, Default)]
pub struct ResourceTable {
    pub global_strings: Vec<String>,
    pub entries: BTreeMap<u32, ResourceValue>,
}

impl ResourceTable {
    pub fn empty() -> Self {
        Self::default()
    }

    pub fn get(&self, res_id: u32) -> Option<&ResourceValue> {
        self.entries.get(&res_id)
    }

    pub fn get_string(&self, res_id: u32) -> Option<&str> {
        match self.entries.get(&res_id) {
            Some(ResourceValue::String(s)) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn get_color_argb(&self, res_id: u32) -> Option<u32> {
        match self.entries.get(&res_id) {
            Some(ResourceValue::ColorArgb(c)) => Some(*c),
            _ => None,
        }
    }

    /// Parses a binary Android `resources.arsc` table.
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < 12 {
            return Err("resources.arsc shorter than 12-byte table header".into());
        }
        let table_type = read_u16_le(bytes, 0)?;
        if table_type != RES_TABLE_TYPE {
            return Err(format!(
                "expected RES_TABLE_TYPE (0x0002), got {table_type:#06x}"
            ));
        }
        let table_header = read_u16_le(bytes, 2)? as usize;
        let table_size = read_u32_le(bytes, 4)? as usize;
        if table_size > bytes.len() || table_header > table_size {
            return Err("resources.arsc table size out of bounds".into());
        }

        let mut global_strings = Vec::new();
        let mut entries = BTreeMap::new();

        let mut pos = table_header;
        while pos + 8 <= table_size {
            let chunk_type = read_u16_le(bytes, pos)?;
            let header_size = read_u16_le(bytes, pos + 2)? as usize;
            let chunk_size = read_u32_le(bytes, pos + 4)? as usize;
            if chunk_size < 8 || pos + chunk_size > table_size || header_size > chunk_size {
                return Err("malformed chunk in resources.arsc".into());
            }
            let chunk = &bytes[pos..pos + chunk_size];

            match chunk_type {
                RES_STRING_POOL_TYPE => {
                    if global_strings.is_empty() {
                        global_strings = parse_string_pool(chunk)?;
                    }
                }
                RES_TABLE_PACKAGE_TYPE => {
                    if chunk.len() < 12 {
                        return Err("truncated RES_TABLE_PACKAGE_TYPE".into());
                    }
                    let pkg_id = read_u32_le(chunk, 8)? & 0xFF;
                    parse_package_chunks(chunk, header_size, pkg_id, &global_strings, &mut entries)?;
                }
                _ => {}
            }

            pos += chunk_size;
        }

        Ok(Self {
            global_strings,
            entries,
        })
    }
}

fn parse_package_chunks(
    pkg_chunk: &[u8],
    header_size: usize,
    pkg_id: u32,
    global_strings: &[String],
    entries: &mut BTreeMap<u32, ResourceValue>,
) -> Result<(), String> {
    let mut pos = header_size;
    while pos + 8 <= pkg_chunk.len() {
        let ctype = read_u16_le(pkg_chunk, pos)?;
        let cheader = read_u16_le(pkg_chunk, pos + 2)? as usize;
        let csize = read_u32_le(pkg_chunk, pos + 4)? as usize;
        if csize < 8 || pos + csize > pkg_chunk.len() || cheader > csize {
            return Err("malformed child chunk in RES_TABLE_PACKAGE".into());
        }
        let child = &pkg_chunk[pos..pos + csize];

        if ctype == RES_TABLE_TYPE_TYPE && child.len() >= 20 {
            let type_id = child[8] as u32;
            let type_flags = child[9];
            let is_sparse = (type_flags & 0x01) != 0;
            let is_offset16 = (type_flags & 0x02) != 0;
            let entry_count = read_u32_le(child, 12)? as usize;
            let entries_start = read_u32_le(child, 16)? as usize;
            for idx in 0..entry_count {
                let (entry_id, rel_off) = if is_sparse {
                    let off_pos = cheader + idx * 4;
                    if off_pos + 4 > child.len() {
                        break;
                    }
                    let eid = read_u16_le(child, off_pos)? as u32;
                    let off16 = read_u16_le(child, off_pos + 2)?;
                    if off16 == u16::MAX {
                        continue;
                    }
                    (eid, (off16 as usize) * 4)
                } else if is_offset16 {
                    let off_pos = cheader + idx * 2;
                    if off_pos + 2 > child.len() {
                        break;
                    }
                    let off16 = read_u16_le(child, off_pos)?;
                    if off16 == u16::MAX {
                        continue;
                    }
                    (idx as u32, (off16 as usize) * 4)
                } else {
                    let off_pos = cheader + idx * 4;
                    if off_pos + 4 > child.len() {
                        break;
                    }
                    let off32 = read_u32_le(child, off_pos)?;
                    if off32 == u32::MAX {
                        continue;
                    }
                    (idx as u32, off32 as usize)
                };
                let epos = entries_start + rel_off;
                // Compact entry (FLAG_COMPACT = 0x08) or standard ResTable_entry (8 bytes) + Res_value (8 bytes)
                if epos + 8 > child.len() {
                    continue;
                }
                let entry_size = read_u16_le(child, epos)? as usize;
                let flags = read_u16_le(child, epos + 2)?;
                let (data_type, data) = if (flags & 0x0008) != 0 {
                    // Compact entry: flags upper byte = dataType, bytes [4..8] = data
                    ((flags >> 8) as u8, read_u32_le(child, epos + 4)?)
                } else {
                    if (flags & 0x0001) != 0 {
                        // Complex bag entry; skip scalar decode
                        continue;
                    }
                    let vpos = epos + entry_size;
                    if vpos + 8 > child.len() {
                        continue;
                    }
                    (child[vpos + 3], read_u32_le(child, vpos + 4)?)
                };
                let res_id = (pkg_id << 24) | (type_id << 16) | (entry_id & 0xFFFF);

                let val = match data_type {
                    TYPE_STRING => global_strings
                        .get(data as usize)
                        .map(|s| ResourceValue::String(s.clone())),
                    TYPE_INT_DEC | TYPE_INT_HEX => Some(ResourceValue::Int(data as i32)),
                    TYPE_INT_BOOLEAN => Some(ResourceValue::Bool(data != 0)),
                    TYPE_INT_COLOR_ARGB8 => Some(ResourceValue::ColorArgb(data)),
                    TYPE_INT_COLOR_RGB8 => Some(ResourceValue::ColorArgb(0xFF00_0000 | data)),
                    TYPE_DIMENSION => Some(ResourceValue::DimensionPx(data >> 8)),
                    _ => None,
                };
                if let Some(v) = val {
                    entries.entry(res_id).or_insert(v);
                }
            }
        }
        pos += csize;
    }
    Ok(())
}

/// Builds a valid binary Android `resources.arsc` containing string (`type_id=1`) and color
/// (`type_id=2`) entries under package `0x7f` (used by tests and sample APK builders).
pub fn build_synthetic_arsc(strings: &[&str], colors_argb: &[u32]) -> Vec<u8> {
    // 1. Global UTF-8 string pool
    let mut offsets = Vec::new();
    let mut str_data = Vec::new();
    for s in strings {
        offsets.push(str_data.len() as u32);
        let b = s.as_bytes();
        str_data.push(s.chars().count() as u8);
        str_data.push(b.len() as u8);
        str_data.extend_from_slice(b);
        str_data.push(0);
    }
    while str_data.len() % 4 != 0 {
        str_data.push(0);
    }
    let strings_start = 28 + offsets.len() * 4;
    let pool_size = strings_start + str_data.len();
    let mut pool = Vec::with_capacity(pool_size);
    pool.extend_from_slice(&RES_STRING_POOL_TYPE.to_le_bytes());
    pool.extend_from_slice(&28u16.to_le_bytes());
    pool.extend_from_slice(&(pool_size as u32).to_le_bytes());
    pool.extend_from_slice(&(strings.len() as u32).to_le_bytes());
    pool.extend_from_slice(&0u32.to_le_bytes());
    pool.extend_from_slice(&(1u32 << 8).to_le_bytes()); // UTF8_FLAG
    pool.extend_from_slice(&(strings_start as u32).to_le_bytes());
    pool.extend_from_slice(&0u32.to_le_bytes());
    for off in offsets {
        pool.extend_from_slice(&off.to_le_bytes());
    }
    pool.extend_from_slice(&str_data);

    // 2. RES_TABLE_TYPE_TYPE for strings (type_id = 1) and colors (type_id = 2)
    let str_type_chunk = build_type_chunk(
        1,
        &(0..strings.len())
            .map(|i| (TYPE_STRING, i as u32))
            .collect::<Vec<_>>(),
    );
    let color_type_chunk = build_type_chunk(
        2,
        &colors_argb
            .iter()
            .map(|&c| (TYPE_INT_COLOR_ARGB8, c))
            .collect::<Vec<_>>(),
    );

    // 3. RES_TABLE_PACKAGE_TYPE (minimal 288-byte header)
    let pkg_header_size = 288usize;
    let pkg_size = pkg_header_size + str_type_chunk.len() + color_type_chunk.len();
    let mut pkg = vec![0u8; pkg_header_size];
    pkg[0..2].copy_from_slice(&RES_TABLE_PACKAGE_TYPE.to_le_bytes());
    pkg[2..4].copy_from_slice(&(pkg_header_size as u16).to_le_bytes());
    pkg[4..8].copy_from_slice(&(pkg_size as u32).to_le_bytes());
    pkg[8..12].copy_from_slice(&0x7Fu32.to_le_bytes());
    pkg.extend_from_slice(&str_type_chunk);
    pkg.extend_from_slice(&color_type_chunk);

    // 4. Root RES_TABLE_TYPE (12-byte header)
    let total_size = 12 + pool.len() + pkg.len();
    let mut out = Vec::with_capacity(total_size);
    out.extend_from_slice(&RES_TABLE_TYPE.to_le_bytes());
    out.extend_from_slice(&12u16.to_le_bytes());
    out.extend_from_slice(&(total_size as u32).to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes()); // packageCount
    out.extend_from_slice(&pool);
    out.extend_from_slice(&pkg);
    out
}

fn build_type_chunk(type_id: u8, items: &[(u8, u32)]) -> Vec<u8> {
    let header_size = 20usize;
    let entries_start = header_size + items.len() * 4;
    let total_size = entries_start + items.len() * 16;
    let mut out = Vec::with_capacity(total_size);
    out.extend_from_slice(&RES_TABLE_TYPE_TYPE.to_le_bytes());
    out.extend_from_slice(&(header_size as u16).to_le_bytes());
    out.extend_from_slice(&(total_size as u32).to_le_bytes());
    out.push(type_id);
    out.push(0); // res0
    out.extend_from_slice(&0u16.to_le_bytes()); // res1
    out.extend_from_slice(&(items.len() as u32).to_le_bytes());
    out.extend_from_slice(&(entries_start as u32).to_le_bytes());
    for i in 0..items.len() {
        out.extend_from_slice(&((i * 16) as u32).to_le_bytes());
    }
    for &(data_type, data) in items {
        // ResTable_entry (8 bytes)
        out.extend_from_slice(&8u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        // Res_value (8 bytes)
        out.extend_from_slice(&8u16.to_le_bytes());
        out.push(0);
        out.push(data_type);
        out.extend_from_slice(&data.to_le_bytes());
    }
    out
}

fn read_u16_le(buf: &[u8], off: usize) -> Result<u16, String> {
    let s = buf.get(off..off + 2).ok_or("unexpected EOF reading ARSC u16")?;
    Ok(u16::from_le_bytes([s[0], s[1]]))
}

fn read_u32_le(buf: &[u8], off: usize) -> Result<u32, String> {
    let s = buf.get(off..off + 4).ok_or("unexpected EOF reading ARSC u32")?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_arsc_string_and_color_resource_ids() {
        let arsc = build_synthetic_arsc(&["OSmund Notes", "Save File"], &[0xFF01_2169, 0xFFC8_102E]);
        let table = ResourceTable::parse(&arsc).unwrap();
        assert_eq!(table.get_string(0x7F01_0000), Some("OSmund Notes"));
        assert_eq!(table.get_string(0x7F01_0001), Some("Save File"));
        assert_eq!(table.get_color_argb(0x7F02_0000), Some(0xFF01_2169));
        assert_eq!(table.get_color_argb(0x7F02_0001), Some(0xFFC8_102E));
    }
}
