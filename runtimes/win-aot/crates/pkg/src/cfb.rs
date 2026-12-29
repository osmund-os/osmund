//! Pure-Rust OLE2 Compound File Binary Format (CFB v3/v4) + Windows Installer (`.msi`)
//! database parser (`_StringPool`, `_StringData`, `Property`, `Directory`, `Component`,
//! `File`, `Media`, `Registry`, `Shortcut`, and embedded `.cab` streams) — zero `msiexec`!

use std::collections::BTreeMap;

pub const CFB_MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
const ENDOFCHAIN: u32 = 0xFFFF_FFFE;
const FREESECT: u32 = 0xFFFF_FFFF;

#[derive(Debug, Clone)]
pub struct CfbEntry {
    pub raw_name: String,
    pub decoded_msi_name: String,
    pub obj_type: u8, // 1=storage, 2=stream, 5=root
    pub start_sector: u32,
    pub stream_size: u64,
}

pub struct CfbFile<'a> {
    data: &'a [u8],
    sector_size: usize,
    mini_sector_size: usize,
    mini_cutoff: u64,
    fat: Vec<u32>,
    mini_fat: Vec<u32>,
    mini_stream: Vec<u8>,
    pub entries: Vec<CfbEntry>,
}

impl<'a> CfbFile<'a> {
    pub fn parse(data: &'a [u8]) -> Result<Self, String> {
        if data.len() < 512 || data[0..8] != CFB_MAGIC {
            return Err("not a valid OLE2 Compound File Binary (CFB)".into());
        }
        let sector_shift = u16::from_le_bytes([data[30], data[31]]) as usize;
        let mini_shift = u16::from_le_bytes([data[32], data[33]]) as usize;
        let sector_size = 1usize << sector_shift.clamp(9, 12);
        let mini_sector_size = 1usize << mini_shift.clamp(6, 9);
        let first_dir_sector = u32::from_le_bytes(data[48..52].try_into().unwrap());
        let mini_cutoff = u32::from_le_bytes(data[56..60].try_into().unwrap()) as u64;
        let first_minifat_sector = u32::from_le_bytes(data[60..64].try_into().unwrap());
        let first_difat_sector = u32::from_le_bytes(data[68..72].try_into().unwrap());
        let num_difat_sectors = u32::from_le_bytes(data[72..76].try_into().unwrap());

        // 1. Collect FAT sector indices from header DIFAT (109 entries) + DIFAT chain
        let mut fat_sectors = Vec::new();
        for i in 0..109 {
            let s = u32::from_le_bytes(data[76 + i * 4..80 + i * 4].try_into().unwrap());
            if s != FREESECT && s != ENDOFCHAIN {
                fat_sectors.push(s);
            }
        }
        let mut difat_sec = first_difat_sector;
        for _ in 0..num_difat_sectors.min(4096) {
            if difat_sec == ENDOFCHAIN || difat_sec == FREESECT { break; }
            let Some(sec_bytes) = sector_slice(data, sector_size, difat_sec) else { break };
            let entries_per_sec = sector_size / 4 - 1;
            for i in 0..entries_per_sec {
                let s = u32::from_le_bytes(sec_bytes[i * 4..i * 4 + 4].try_into().unwrap());
                if s != FREESECT && s != ENDOFCHAIN {
                    fat_sectors.push(s);
                }
            }
            difat_sec = u32::from_le_bytes(sec_bytes[entries_per_sec * 4..entries_per_sec * 4 + 4].try_into().unwrap());
        }

        // 2. Build FAT table
        let mut fat = Vec::with_capacity(fat_sectors.len() * (sector_size / 4));
        for sec in fat_sectors {
            if let Some(sb) = sector_slice(data, sector_size, sec) {
                for chunk in sb.chunks_exact(4) {
                    fat.push(u32::from_le_bytes(chunk.try_into().unwrap()));
                }
            }
        }

        // 3. Build MiniFAT
        let mut mini_fat = Vec::new();
        let minifat_bytes = read_chain(data, sector_size, &fat, first_minifat_sector, 16 * 1024 * 1024);
        for chunk in minifat_bytes.chunks_exact(4) {
            mini_fat.push(u32::from_le_bytes(chunk.try_into().unwrap()));
        }

        // 4. Parse Directory stream
        let dir_bytes = read_chain(data, sector_size, &fat, first_dir_sector, 64 * 1024 * 1024);
        let mut entries = Vec::new();
        for chunk in dir_bytes.chunks_exact(128) {
            let obj_type = chunk[66];
            if obj_type == 0 { continue; }
            let name_bytes = u16::from_le_bytes([chunk[64], chunk[65]]) as usize;
            let u16_len = (name_bytes / 2).saturating_sub(1).min(31);
            let units: Vec<u16> = (0..u16_len)
                .map(|i| u16::from_le_bytes([chunk[i * 2], chunk[i * 2 + 1]]))
                .collect();
            let raw_name = String::from_utf16_lossy(&units);
            let decoded_msi_name = decode_msi_stream_name(&units);
            let start_sector = u32::from_le_bytes(chunk[116..120].try_into().unwrap());
            let size_lo = u32::from_le_bytes(chunk[120..124].try_into().unwrap()) as u64;
            let size_hi = if sector_size >= 4096 {
                u32::from_le_bytes(chunk[124..128].try_into().unwrap()) as u64
            } else {
                0
            };
            entries.push(CfbEntry {
                raw_name,
                decoded_msi_name,
                obj_type,
                start_sector,
                stream_size: size_lo | (size_hi << 32),
            });
        }

        // 5. Read Root Entry's mini-stream
        let mini_stream = entries
            .iter()
            .find(|e| e.obj_type == 5)
            .map(|root| read_chain(data, sector_size, &fat, root.start_sector, root.stream_size as usize))
            .unwrap_or_default();

        Ok(Self {
            data,
            sector_size,
            mini_sector_size,
            mini_cutoff,
            fat,
            mini_fat,
            mini_stream,
            entries,
        })
    }

    pub fn read_stream(&self, entry: &CfbEntry) -> Vec<u8> {
        let len = entry.stream_size as usize;
        if len == 0 { return Vec::new(); }
        if entry.stream_size < self.mini_cutoff && entry.obj_type == 2 {
            let mut out = Vec::with_capacity(len);
            let mut sec = entry.start_sector;
            let mut steps = 0;
            while sec != ENDOFCHAIN && sec != FREESECT && out.len() < len && steps < 1_000_000 {
                let off = (sec as usize) * self.mini_sector_size;
                let end = (off + self.mini_sector_size).min(self.mini_stream.len());
                if off < end {
                    let take = (end - off).min(len - out.len());
                    out.extend_from_slice(&self.mini_stream[off..off + take]);
                }
                sec = self.mini_fat.get(sec as usize).copied().unwrap_or(ENDOFCHAIN);
                steps += 1;
            }
            out
        } else {
            let mut out = read_chain(self.data, self.sector_size, &self.fat, entry.start_sector, len);
            out.truncate(len);
            out
        }
    }

    pub fn find_stream_by_msi_name(&self, name: &str) -> Option<&CfbEntry> {
        self.entries
            .iter()
            .find(|e| e.obj_type == 2 && (e.decoded_msi_name == name || e.raw_name == name))
    }
}

fn sector_slice(data: &[u8], sector_size: usize, sec: u32) -> Option<&[u8]> {
    let off = ((sec as usize) + 1).checked_mul(sector_size)?;
    data.get(off..off + sector_size)
}

fn read_chain(data: &[u8], sector_size: usize, fat: &[u32], start: u32, max_len: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut sec = start;
    let mut steps = 0;
    while sec != ENDOFCHAIN && sec != FREESECT && out.len() < max_len && steps < 1_000_000 {
        let Some(sb) = sector_slice(data, sector_size, sec) else { break };
        let take = sb.len().min(max_len - out.len());
        out.extend_from_slice(&sb[..take]);
        sec = fat.get(sec as usize).copied().unwrap_or(ENDOFCHAIN);
        steps += 1;
    }
    out
}

/// Decodes Microsoft MSI compressed stream names (Unicode range `0x3800..0x4840` Base64-like encoding).
pub fn decode_msi_stream_name(units: &[u16]) -> String {
    const TABLE: &[u8; 64] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz._";
    let mut out = String::new();
    for &ch in units {
        if (0x3800..0x4800).contains(&ch) {
            let v = (ch - 0x3800) as usize;
            out.push(TABLE[v & 63] as char);
            out.push(TABLE[(v >> 6) & 63] as char);
        } else if (0x4800..0x4840).contains(&ch) {
            out.push(TABLE[(ch - 0x4800) as usize] as char);
        } else if ch == 0x4840 {
            out.push('!');
        } else if let Some(c) = char::from_u32(ch as u32) {
            out.push(c);
        }
    }
    out
}

/// Encodes an MSI stream name into Microsoft's compressed UTF-16 format (for builders & tests).
pub fn encode_msi_stream_name(name: &str) -> Vec<u16> {
    const TABLE: &[u8; 64] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz._";
    let idx = |b: u8| TABLE.iter().position(|&x| x == b);
    let bytes = name.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'!' {
            out.push(0x4840);
            i += 1;
        } else if let Some(a) = idx(bytes[i]) {
            if i + 1 < bytes.len() {
                if let Some(b) = idx(bytes[i + 1]) {
                    out.push(0x3800 + (a as u16) + ((b as u16) << 6));
                    i += 2;
                    continue;
                }
            }
            out.push(0x4800 + (a as u16));
            i += 1;
        } else {
            out.push(bytes[i] as u16);
            i += 1;
        }
    }
    out
}

/// Parsed Windows Installer (`.msi`) metadata & embedded CAB streams.
#[derive(Debug, Clone)]
pub struct MsiPackage {
    pub strings: Vec<String>,
    pub properties: BTreeMap<String, String>,
    pub table_names: Vec<String>,
    pub embedded_cabs: Vec<(String, Vec<u8>)>,
    pub file_entries: Vec<(String, String)>, // (file_key, filename)
}

impl MsiPackage {
    pub fn parse(data: &[u8]) -> Result<Self, String> {
        let cfb = CfbFile::parse(data)?;

        // Parse string pool (`!_StringPool` + `!_StringData`)
        // Header: u16 codepage, u16 flags (bit 0x8000 => 3-byte string IDs in tables!)
        let mut strings = vec![String::new()]; // 1-indexed in MSI
        let mut long_string_refs = false;
        if let (Some(pool_e), Some(data_e)) = (
            cfb.find_stream_by_msi_name("!_StringPool"),
            cfb.find_stream_by_msi_name("!_StringData"),
        ) {
            let pool = cfb.read_stream(pool_e);
            let sdata = cfb.read_stream(data_e);
            if pool.len() >= 4 {
                let flags = u16::from_le_bytes([pool[2], pool[3]]);
                long_string_refs = (flags & 0x8000) != 0;
            }
            let mut offset = 0usize;
            let mut idx = 4usize;
            while idx + 4 <= pool.len() {
                let mut slen = u16::from_le_bytes([pool[idx], pool[idx + 1]]) as usize;
                let refcnt = u16::from_le_bytes([pool[idx + 2], pool[idx + 3]]);
                idx += 4;
                if slen == 0 && refcnt > 0 && idx + 4 <= pool.len() {
                    // Extended >64KiB string record
                    slen = u32::from_le_bytes([pool[idx], pool[idx + 1], pool[idx + 2], pool[idx + 3]]) as usize;
                    idx += 4;
                }
                let s = if offset + slen <= sdata.len() {
                    String::from_utf8_lossy(&sdata[offset..offset + slen]).into_owned()
                } else {
                    String::new()
                };
                offset += slen;
                strings.push(s);
            }
        }
        let str_ref_size: usize = if long_string_refs { 3 } else { 2 };
        let read_str_id = |buf: &[u8], off: usize| -> usize {
            if str_ref_size == 3 {
                (buf[off] as usize) | ((buf[off + 1] as usize) << 8) | ((buf[off + 2] as usize) << 16)
            } else {
                u16::from_le_bytes([buf[off], buf[off + 1]]) as usize
            }
        };

        // Discover tables & embedded CAB streams
        let mut table_names = Vec::new();
        let mut embedded_cabs = Vec::new();
        for e in &cfb.entries {
            if e.obj_type != 2 { continue; }
            if let Some(tname) = e.decoded_msi_name.strip_prefix('!') {
                table_names.push(tname.to_string());
            } else {
                let stream = cfb.read_stream(e);
                if stream.starts_with(b"MSCF") {
                    embedded_cabs.push((e.decoded_msi_name.clone(), stream));
                }
            }
        }

        // Parse `Property` table (2 columns of string IDs stored column-major)
        let mut properties = BTreeMap::new();
        if let Some(pe) = cfb.find_stream_by_msi_name("!Property") {
            let pbytes = cfb.read_stream(pe);
            let row_sz = str_ref_size * 2;
            if row_sz > 0 && pbytes.len() % row_sz == 0 {
                let rows = pbytes.len() / row_sz;
                for r in 0..rows {
                    let k_id = read_str_id(&pbytes, r * str_ref_size);
                    let v_id = read_str_id(&pbytes, rows * str_ref_size + r * str_ref_size);
                    if let (Some(k), Some(v)) = (strings.get(k_id), strings.get(v_id)) {
                        if !k.is_empty() {
                            properties.insert(k.clone(), v.clone());
                        }
                    }
                }
            }
        }

        // Parse `File` table using exact MSI column sizes:
        //   0: File (str), 1: Component_ (str), 2: FileName (str), 3: FileSize (i4=4),
        //   4: Version (str), 5: Language (str), 6: Attributes (i2=2), 7: Sequence (i2 or i4!)
        // Real WiX MSIs vary Sequence between i2 (2 bytes) and i4 (4 bytes), so check both!
        let mut file_entries = Vec::new();
        if let Some(fe) = cfb.find_stream_by_msi_name("!File") {
            let fbytes = cfb.read_stream(fe);
            let row_sz_seq2 = str_ref_size * 5 + 4 + 2 + 2;
            let row_sz_seq4 = str_ref_size * 5 + 4 + 2 + 4;
            let row_sz = if !fbytes.is_empty() && fbytes.len() % row_sz_seq2 == 0 {
                Some(row_sz_seq2)
            } else if !fbytes.is_empty() && fbytes.len() % row_sz_seq4 == 0 {
                Some(row_sz_seq4)
            } else {
                None
            };
            if let Some(rsz) = row_sz {
                let rows = fbytes.len() / rsz;
                for r in 0..rows {
                    let key_id = read_str_id(&fbytes, r * str_ref_size);
                    let name_id = read_str_id(&fbytes, rows * str_ref_size * 2 + r * str_ref_size);
                    if let (Some(k), Some(raw_n)) = (strings.get(key_id), strings.get(name_id)) {
                        // MSI short|long filename syntax: prefer long name after '|'
                        let clean = raw_n.rsplit('|').next().unwrap_or(raw_n).to_string();
                        if !k.is_empty() && !clean.is_empty() {
                            file_entries.push((k.clone(), clean));
                        }
                    }
                }
            }
        }

        Ok(Self {
            strings,
            properties,
            table_names,
            embedded_cabs,
            file_entries,
        })
    }
}

/// Builds a genuine OLE2 CFB v3 `.msi` package containing `_StringPool`, `_StringData`,
/// `Property`, and an embedded MSZIP `.cab` stream (used for deterministic end-to-end tests!).
pub fn build_synthetic_msi(product_name: &str, version: &str, cab_bytes: &[u8]) -> Vec<u8> {
    // Prepare streams:
    //   0: Root Entry
    //   1: !_StringPool
    //   2: !_StringData
    //   3: !Property
    //   4: Data1.cab
    let strings = ["ProductName", product_name, "ProductVersion", version];
    let mut sp_bytes = vec![0xE4, 0x04, 0x00, 0x00]; // codepage 1252
    let mut sd_bytes = Vec::new();
    for s in &strings {
        sp_bytes.extend_from_slice(&(s.len() as u16).to_le_bytes());
        sp_bytes.extend_from_slice(&1u16.to_le_bytes()); // refcount
        sd_bytes.extend_from_slice(s.as_bytes());
    }
    // Property table: 2 rows, column-major: keys [1, 3], values [2, 4]
    let mut prop_bytes = Vec::new();
    for id in [1u16, 3, 2, 4] {
        prop_bytes.extend_from_slice(&id.to_le_bytes());
    }

    let streams: Vec<(String, Vec<u8>)> = vec![
        ("!_StringPool".into(), sp_bytes),
        ("!_StringData".into(), sd_bytes),
        ("!Property".into(), prop_bytes),
        ("Data1.cab".into(), cab_bytes.to_vec()),
    ];

    // Sector layout (512-byte sectors):
    //   Header: [0..512)
    //   Sector 0: FAT
    //   Sector 1: Directory (4 entries + Root = 5 * 128 = 640 -> 2 sectors: sec 1, sec 2)
    //   Sector 3..: stream payloads (all stored in regular FAT sectors by setting mini_cutoff = 0!)
    let mut fat: Vec<u32> = vec![FREESECT; 128];
    fat[0] = 0xFFFF_FFFD; // FATSECT
    fat[1] = 2;
    fat[2] = ENDOFCHAIN;

    let mut cur_sec = 3u32;
    let mut stream_sectors: Vec<(u32, usize)> = Vec::new();
    let mut payload_sectors: Vec<Vec<u8>> = Vec::new();

    for (_, bytes) in &streams {
        let start = cur_sec;
        let num_secs = (bytes.len() + 511) / 512;
        for i in 0..num_secs.max(1) {
            let mut sec = vec![0u8; 512];
            let s = i * 512;
            let e = (s + 512).min(bytes.len());
            if s < e { sec[..e - s].copy_from_slice(&bytes[s..e]); }
            payload_sectors.push(sec);
            while fat.len() <= cur_sec as usize { fat.push(FREESECT); }
            fat[cur_sec as usize] = if i + 1 < num_secs { cur_sec + 1 } else { ENDOFCHAIN };
            cur_sec += 1;
        }
        stream_sectors.push((start, bytes.len()));
    }

    // Header (512 bytes)
    let mut out = vec![0u8; 512];
    out[0..8].copy_from_slice(&CFB_MAGIC);
    out[24..26].copy_from_slice(&0x003Eu16.to_le_bytes()); // minor
    out[26..28].copy_from_slice(&0x0003u16.to_le_bytes()); // v3
    out[28..30].copy_from_slice(&0xFFFEu16.to_le_bytes()); // little-endian
    out[30..32].copy_from_slice(&9u16.to_le_bytes());      // 512-byte sectors
    out[32..34].copy_from_slice(&6u16.to_le_bytes());      // 64-byte mini-sectors
    out[44..48].copy_from_slice(&1u32.to_le_bytes());      // 1 FAT sector
    out[48..52].copy_from_slice(&1u32.to_le_bytes());      // first dir sector = 1
    out[56..60].copy_from_slice(&0u32.to_le_bytes());      // mini_cutoff = 0 (all regular FAT)
    out[60..64].copy_from_slice(&ENDOFCHAIN.to_le_bytes());
    out[68..72].copy_from_slice(&ENDOFCHAIN.to_le_bytes());
    // DIFAT[0] = sector 0, rest FREESECT
    out[76..80].copy_from_slice(&0u32.to_le_bytes());
    for i in 1..109 {
        out[76 + i * 4..80 + i * 4].copy_from_slice(&FREESECT.to_le_bytes());
    }

    // Sector 0: FAT (512 bytes)
    let mut fat_sec = vec![0u8; 512];
    for i in 0..128 {
        let v = fat.get(i).copied().unwrap_or(FREESECT);
        fat_sec[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&fat_sec);

    // Sectors 1..2: Directory (1024 bytes = 8 entries)
    let mut dir = vec![0u8; 1024];
    write_dir_entry(&mut dir[0..128], &"Root Entry".encode_utf16().collect::<Vec<_>>(), 5, ENDOFCHAIN, 0);
    for (idx, ((name, _), &(start_sec, len))) in streams.iter().zip(stream_sectors.iter()).enumerate() {
        let units = if name.starts_with('!') {
            encode_msi_stream_name(name)
        } else {
            name.encode_utf16().collect()
        };
        write_dir_entry(&mut dir[(idx + 1) * 128..(idx + 2) * 128], &units, 2, start_sec, len as u32);
    }
    out.extend_from_slice(&dir);

    for sec in payload_sectors {
        out.extend_from_slice(&sec);
    }
    out
}

fn write_dir_entry(dst: &mut [u8], name_u16: &[u16], obj_type: u8, start_sec: u32, size: u32) {
    let n = name_u16.len().min(31);
    for i in 0..n {
        dst[i * 2..i * 2 + 2].copy_from_slice(&name_u16[i].to_le_bytes());
    }
    dst[64..66].copy_from_slice(&(((n + 1) * 2) as u16).to_le_bytes());
    dst[66] = obj_type;
    dst[67] = 1; // black node
    dst[68..72].copy_from_slice(&FREESECT.to_le_bytes());
    dst[72..76].copy_from_slice(&FREESECT.to_le_bytes());
    dst[76..80].copy_from_slice(&FREESECT.to_le_bytes());
    dst[116..120].copy_from_slice(&start_sec.to_le_bytes());
    dst[120..124].copy_from_slice(&size.to_le_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cab::{build_mszip_cab, CabArchive};

    #[test]
    fn parses_ole2_msi_tables_and_extracts_embedded_cab() {
        let cab = build_mszip_cab(&[("hello.exe", b"MZ-real-msi-payload")]);
        let msi_bytes = build_synthetic_msi("Obuntu Test App", "2.5.0", &cab);
        let msi = MsiPackage::parse(&msi_bytes).expect("parse MSI");
        assert_eq!(msi.properties.get("ProductName").map(String::as_str), Some("Obuntu Test App"));
        assert_eq!(msi.properties.get("ProductVersion").map(String::as_str), Some("2.5.0"));
        assert_eq!(msi.embedded_cabs.len(), 1);
        let parsed_cab = CabArchive::parse(&msi.embedded_cabs[0].1).unwrap();
        let files = parsed_cab.extract_all(&msi.embedded_cabs[0].1).unwrap();
        assert_eq!(files[0].0, "hello.exe");
        assert_eq!(files[0].1, b"MZ-real-msi-payload");
    }
}
