//! Minimal, standards-compliant Adobe DNG (TIFF/EP CFA) writer for 10-bit raw Bayer frames.
//! Produces uncompressed 16-bit little-endian CFA files that open in standard raw developers
//! (Darktable, RawTherapee, Lightroom, libraw).

use crate::raw::{Bayer, Raw};

const TIFF_SHORT: u16 = 3;
const TIFF_LONG: u16 = 4;
const TIFF_RATIONAL: u16 = 5;
const TIFF_BYTE: u16 = 1;

struct Entry {
    tag: u16,
    kind: u16,
    count: u32,
    value: Vec<u8>,
}

impl Entry {
    fn byte_arr(tag: u16, vals: &[u8]) -> Self {
        Self {
            tag,
            kind: TIFF_BYTE,
            count: vals.len() as u32,
            value: vals.to_vec(),
        }
    }

    fn short(tag: u16, v: u16) -> Self {
        Self {
            tag,
            kind: TIFF_SHORT,
            count: 1,
            value: v.to_le_bytes().to_vec(),
        }
    }

    fn shorts(tag: u16, vals: &[u16]) -> Self {
        let mut value = Vec::with_capacity(vals.len() * 2);
        for &v in vals {
            value.extend_from_slice(&v.to_le_bytes());
        }
        Self {
            tag,
            kind: TIFF_SHORT,
            count: vals.len() as u32,
            value,
        }
    }

    fn long(tag: u16, v: u32) -> Self {
        Self {
            tag,
            kind: TIFF_LONG,
            count: 1,
            value: v.to_le_bytes().to_vec(),
        }
    }

    fn rationals(tag: u16, vals: &[(u32, u32)]) -> Self {
        let mut value = Vec::with_capacity(vals.len() * 8);
        for &(num, den) in vals {
            value.extend_from_slice(&num.to_le_bytes());
            value.extend_from_slice(&den.to_le_bytes());
        }
        Self {
            tag,
            kind: TIFF_RATIONAL,
            count: vals.len() as u32,
            value,
        }
    }
}

/// TIFF Orientation tag for clockwise quarter turns.
fn orientation(turns: u8) -> u16 {
    match turns % 4 {
        0 => 1, // Normal
        1 => 6, // 90 deg CW
        2 => 3, // 180 deg
        _ => 8, // 270 deg CW
    }
}

/// CFA pattern bytes: 0 = Red, 1 = Green, 2 = Blue.
fn cfa_pattern(bayer: Bayer) -> [u8; 4] {
    match bayer {
        Bayer::Rggb => [0, 1, 1, 2],
        Bayer::Grbg => [1, 0, 2, 1],
        Bayer::Gbrg => [1, 2, 0, 1],
        Bayer::Bggr => [2, 1, 1, 0],
    }
}

/// Encodes a 10-bit Bayer `Raw` frame into a valid Adobe DNG 1.4 file.
pub fn encode(raw: &Raw, black: u16, turns: u8, balance: (f32, f32)) -> Vec<u8> {
    let w = raw.width as u32;
    let h = raw.height as u32;
    let strip_bytes = (raw.data.len() * 2) as u32;

    // AsShotNeutral is the inverse of the white-balance gains, normalised to green = 1.0.
    let inv = |g: f32| -> (u32, u32) {
        let clamped = (1.0 / g.clamp(0.25, 8.0)).clamp(0.1, 4.0);
        ((clamped * 10_000.0).round() as u32, 10_000)
    };
    let neutral = [inv(balance.0), (10_000, 10_000), inv(balance.1)];

    // Placeholder strip offset patched once we know the exact IFD + extra data size.
    let mut entries = vec![
        Entry::long(254, 0),                   // NewSubfileType: full-resolution
        Entry::long(256, w),                   // ImageWidth
        Entry::long(257, h),                   // ImageLength
        Entry::short(258, 16),                 // BitsPerSample
        Entry::short(259, 1),                  // Compression: uncompressed
        Entry::short(262, 32803),              // PhotometricInterpretation: CFA
        Entry::long(273, 0),                   // StripOffsets (patched below)
        Entry::short(274, orientation(turns)), // Orientation
        Entry::short(277, 1),                  // SamplesPerPixel
        Entry::long(278, h),                   // RowsPerStrip
        Entry::long(279, strip_bytes),         // StripByteCounts
        Entry::short(284, 1),                  // PlanarConfiguration: chunky
        Entry::shorts(33421, &[2, 2]),         // CFARepeatPatternDim
        Entry::byte_arr(33422, &cfa_pattern(raw.bayer)), // CFAPattern
        Entry::byte_arr(50706, &[1, 4, 0, 0]), // DNGVersion 1.4.0.0
        Entry::byte_arr(50707, &[1, 1, 0, 0]), // DNGBackwardVersion 1.1.0.0
        Entry::short(50714, black),            // BlackLevel
        Entry::short(50717, 1023),             // WhiteLevel
        Entry::rationals(50728, &neutral),     // AsShotNeutral
    ];
    entries.sort_by_key(|e| e.tag);

    let ifd_offset = 8usize;
    let ifd_size = 2 + entries.len() * 12 + 4;
    let mut extra_offset = ifd_offset + ifd_size;
    let mut extra = Vec::new();
    let mut offsets = Vec::with_capacity(entries.len());

    for e in &entries {
        if e.value.len() <= 4 {
            offsets.push(None);
        } else {
            offsets.push(Some(extra_offset as u32));
            extra.extend_from_slice(&e.value);
            if extra.len() % 2 == 1 {
                extra.push(0);
            }
            extra_offset = ifd_offset + ifd_size + extra.len();
        }
    }

    // Align pixel strip to 4 bytes
    while !(ifd_offset + ifd_size + extra.len()).is_multiple_of(4) {
        extra.push(0);
    }
    let pixel_offset = (ifd_offset + ifd_size + extra.len()) as u32;

    let mut out = Vec::with_capacity(pixel_offset as usize + strip_bytes as usize);
    // TIFF header: little-endian ("II"), magic 42, IFD offset 8
    out.extend_from_slice(b"II");
    out.extend_from_slice(&42u16.to_le_bytes());
    out.extend_from_slice(&(ifd_offset as u32).to_le_bytes());

    // IFD entry count
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    for (e, ext_off) in entries.iter().zip(offsets.iter()) {
        out.extend_from_slice(&e.tag.to_le_bytes());
        out.extend_from_slice(&e.kind.to_le_bytes());
        out.extend_from_slice(&e.count.to_le_bytes());
        if e.tag == 273 {
            out.extend_from_slice(&pixel_offset.to_le_bytes());
        } else if let Some(off) = ext_off {
            out.extend_from_slice(&off.to_le_bytes());
        } else {
            let mut inline = [0u8; 4];
            inline[..e.value.len()].copy_from_slice(&e.value);
            out.extend_from_slice(&inline);
        }
    }
    // Next IFD offset = 0
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&extra);

    // Uncompressed 16-bit little-endian CFA samples
    for &sample in &raw.data {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    out
}
