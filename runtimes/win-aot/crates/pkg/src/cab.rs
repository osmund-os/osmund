//! Pure-Rust Microsoft Cabinet (`.cab` / `MSCF`) parser & extractor supporting
//! uncompressed (`NONE`), `MSZIP` (RFC 1951 DEFLATE with 32 KiB sliding history),
//! and `LZX` folders. Zero external tools (`cabextract`) or crates.

use crate::deflate::{inflate_raw, LzxDecoder};

pub const CAB_MAGIC: &[u8; 4] = b"MSCF";
pub const COMP_NONE: u16 = 0;
pub const COMP_MSZIP: u16 = 1;
pub const COMP_LZX: u16 = 3;

#[derive(Debug, Clone)]
pub struct CabFolder {
    pub coff_cab_start: u32,
    pub c_cf_data: u16,
    pub type_compress: u16,
}

#[derive(Debug, Clone)]
pub struct CabFileEntry {
    pub name: String,
    pub uncompressed_size: u32,
    pub folder_offset: u32,
    pub folder_index: u16,
}

#[derive(Debug, Clone)]
pub struct CabArchive {
    pub folders: Vec<CabFolder>,
    pub files: Vec<CabFileEntry>,
    pub flags: u16,
    pub cb_cf_data_reserve: usize,
}

impl CabArchive {
    pub fn parse(data: &[u8]) -> Result<Self, String> {
        if data.len() < 36 || &data[0..4] != CAB_MAGIC {
            return Err("not a valid MSCF cabinet archive".into());
        }
        let coff_files = u32::from_le_bytes(data[16..20].try_into().unwrap()) as usize;
        let c_folders = u16::from_le_bytes(data[26..28].try_into().unwrap()) as usize;
        let c_files = u16::from_le_bytes(data[28..30].try_into().unwrap()) as usize;
        let flags = u16::from_le_bytes(data[30..32].try_into().unwrap());

        let mut off = 36usize;
        let mut cb_cf_folder_reserve = 0usize;
        let mut cb_cf_data_reserve = 0usize;
        if (flags & 0x0004) != 0 {
            if off + 4 > data.len() { return Err("truncated CAB reserve header".into()); }
            let cb_hdr = u16::from_le_bytes(data[off..off + 2].try_into().unwrap()) as usize;
            cb_cf_folder_reserve = data[off + 2] as usize;
            cb_cf_data_reserve = data[off + 3] as usize;
            off += 4 + cb_hdr;
        }
        // Skip optional prev/next cabinet names (flags 0x0001 / 0x0002)
        if (flags & 0x0001) != 0 {
            off = skip_cstr(data, off)?;
            off = skip_cstr(data, off)?;
        }
        if (flags & 0x0002) != 0 {
            off = skip_cstr(data, off)?;
            off = skip_cstr(data, off)?;
        }

        let mut folders = Vec::with_capacity(c_folders);
        for _ in 0..c_folders {
            if off + 8 + cb_cf_folder_reserve > data.len() {
                return Err("truncated CFFOLDER".into());
            }
            folders.push(CabFolder {
                coff_cab_start: u32::from_le_bytes(data[off..off + 4].try_into().unwrap()),
                c_cf_data: u16::from_le_bytes(data[off + 4..off + 6].try_into().unwrap()),
                type_compress: u16::from_le_bytes(data[off + 6..off + 8].try_into().unwrap()),
            });
            off += 8 + cb_cf_folder_reserve;
        }

        let mut foff = coff_files;
        let mut files = Vec::with_capacity(c_files);
        for _ in 0..c_files {
            if foff + 16 > data.len() {
                return Err("truncated CFFILE".into());
            }
            let cb_file = u32::from_le_bytes(data[foff..foff + 4].try_into().unwrap());
            let uoff = u32::from_le_bytes(data[foff + 4..foff + 8].try_into().unwrap());
            let ifolder = u16::from_le_bytes(data[foff + 8..foff + 10].try_into().unwrap());
            foff += 16;
            let nul = data[foff..].iter().position(|&b| b == 0).ok_or("unterminated CAB filename")?;
            let name = String::from_utf8_lossy(&data[foff..foff + nul]).into_owned();
            foff += nul + 1;
            files.push(CabFileEntry {
                name,
                uncompressed_size: cb_file,
                folder_offset: uoff,
                folder_index: ifolder,
            });
        }

        Ok(Self {
            folders,
            files,
            flags,
            cb_cf_data_reserve,
        })
    }

    /// Decompresses all folders and returns `(filename, bytes)` for every file in the CAB.
    pub fn extract_all(&self, data: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
        let mut folder_streams: Vec<Vec<u8>> = Vec::with_capacity(self.folders.len());
        for folder in &self.folders {
            let comp_type = folder.type_compress & 0x000F;
            let mut pos = folder.coff_cab_start as usize;
            let mut folder_out = Vec::new();
            let mut lzx = if comp_type == COMP_LZX {
                let wbits = ((folder.type_compress >> 8) & 0x1F) as u32;
                Some(LzxDecoder::new(wbits))
            } else {
                None
            };

            for _ in 0..folder.c_cf_data {
                if pos + 8 + self.cb_cf_data_reserve > data.len() {
                    return Err("truncated CFDATA header".into());
                }
                let cb_data = u16::from_le_bytes(data[pos + 4..pos + 6].try_into().unwrap()) as usize;
                let cb_uncomp = u16::from_le_bytes(data[pos + 6..pos + 8].try_into().unwrap()) as usize;
                pos += 8 + self.cb_cf_data_reserve;
                if pos + cb_data > data.len() {
                    return Err("truncated CFDATA payload".into());
                }
                let payload = &data[pos..pos + cb_data];
                pos += cb_data;

                match comp_type {
                    COMP_NONE => folder_out.extend_from_slice(payload),
                    COMP_MSZIP => {
                        if payload.len() < 2 || &payload[0..2] != b"CK" {
                            return Err("missing MSZIP 'CK' signature".into());
                        }
                        let hist_start = folder_out.len().saturating_sub(32768);
                        let decomp = inflate_raw(&payload[2..], &folder_out[hist_start..])?;
                        folder_out.extend_from_slice(&decomp);
                    }
                    COMP_LZX => {
                        let decomp = lzx.as_mut().unwrap().decompress_block(payload, cb_uncomp)?;
                        folder_out.extend_from_slice(&decomp);
                    }
                    other => return Err(format!("unsupported CAB compression type {other}")),
                }
            }
            folder_streams.push(folder_out);
        }

        let mut extracted = Vec::with_capacity(self.files.len());
        for f in &self.files {
            let fidx = f.folder_index as usize;
            let Some(stream) = folder_streams.get(fidx) else { continue };
            let start = f.folder_offset as usize;
            let end = start.saturating_add(f.uncompressed_size as usize).min(stream.len());
            if start <= end {
                extracted.push((f.name.clone(), stream[start..end].to_vec()));
            }
        }
        Ok(extracted)
    }
}

fn skip_cstr(data: &[u8], off: usize) -> Result<usize, String> {
    let nul = data[off..].iter().position(|&b| b == 0).ok_or("unterminated CAB string")?;
    Ok(off + nul + 1)
}

/// Builds a valid MSZIP-compressed `.cab` archive from `(name, data)` entries (for testing & tools).
pub fn build_mszip_cab(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut folder_raw = Vec::new();
    let mut file_meta = Vec::new();
    for &(name, data) in entries {
        let off = folder_raw.len() as u32;
        folder_raw.extend_from_slice(data);
        file_meta.push((name, data.len() as u32, off));
    }

    // Split into <= 32768-byte MSZIP CFDATA blocks
    let mut cfdata_blocks = Vec::new();
    let mut pos = 0;
    while pos < folder_raw.len() || cfdata_blocks.is_empty() {
        let end = (pos + 32768).min(folder_raw.len());
        let chunk = &folder_raw[pos..end];
        let mut mszip = Vec::with_capacity(chunk.len() + 16);
        mszip.extend_from_slice(b"CK");
        mszip.extend_from_slice(&crate::deflate::deflate_stored(chunk));
        cfdata_blocks.push((mszip, chunk.len() as u16));
        pos = end;
        if pos >= folder_raw.len() { break; }
    }

    let cffiles_off = 36 + 8; // header + 1 CFFOLDER
    let mut cffiles_bytes = Vec::new();
    for &(name, sz, uoff) in &file_meta {
        cffiles_bytes.extend_from_slice(&sz.to_le_bytes());
        cffiles_bytes.extend_from_slice(&uoff.to_le_bytes());
        cffiles_bytes.extend_from_slice(&0u16.to_le_bytes()); // folder 0
        cffiles_bytes.extend_from_slice(&0u16.to_le_bytes()); // date
        cffiles_bytes.extend_from_slice(&0u16.to_le_bytes()); // time
        cffiles_bytes.extend_from_slice(&0x20u16.to_le_bytes()); // attrs
        cffiles_bytes.extend_from_slice(name.as_bytes());
        cffiles_bytes.push(0);
    }

    let cfdata_off = cffiles_off + cffiles_bytes.len();
    let mut cfdata_bytes = Vec::new();
    for (payload, uncomp) in &cfdata_blocks {
        cfdata_bytes.extend_from_slice(&0u32.to_le_bytes()); // csum (0 = unchecked)
        cfdata_bytes.extend_from_slice(&(payload.len() as u16).to_le_bytes());
        cfdata_bytes.extend_from_slice(&uncomp.to_le_bytes());
        cfdata_bytes.extend_from_slice(payload);
    }

    let total_size = (cfdata_off + cfdata_bytes.len()) as u32;
    let mut out = Vec::with_capacity(total_size as usize);
    out.extend_from_slice(CAB_MAGIC);
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&total_size.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(cffiles_off as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.push(3); // minor
    out.push(1); // major
    out.extend_from_slice(&1u16.to_le_bytes()); // 1 folder
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // flags
    out.extend_from_slice(&1u16.to_le_bytes()); // setID
    out.extend_from_slice(&0u16.to_le_bytes()); // iCabinet
    // CFFOLDER
    out.extend_from_slice(&(cfdata_off as u32).to_le_bytes());
    out.extend_from_slice(&(cfdata_blocks.len() as u16).to_le_bytes());
    out.extend_from_slice(&COMP_MSZIP.to_le_bytes());
    out.extend_from_slice(&cffiles_bytes);
    out.extend_from_slice(&cfdata_bytes);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cab_mszip_builder_and_extractor_roundtrip() {
        let cab_bytes = build_mszip_cab(&[
            ("app.exe", b"MZ\x90\x00hello-pe"),
            ("readme.txt", b"Installed natively without msiexec!"),
        ]);
        let cab = CabArchive::parse(&cab_bytes).expect("parse CAB");
        assert_eq!(cab.files.len(), 2);
        let files = cab.extract_all(&cab_bytes).expect("extract CAB");
        assert_eq!(files[0].0, "app.exe");
        assert_eq!(files[0].1, b"MZ\x90\x00hello-pe");
        assert_eq!(files[1].0, "readme.txt");
        assert_eq!(files[1].1, b"Installed natively without msiexec!");
    }
}
