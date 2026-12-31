//! Raw Bayer frames as the camera link packs them.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bayer {
    Rggb,
    Grbg,
    Gbrg,
    Bggr,
}

impl Bayer {
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "rggb" => Some(Self::Rggb),
            "grbg" => Some(Self::Grbg),
            "gbrg" => Some(Self::Gbrg),
            "bggr" => Some(Self::Bggr),
            _ => None,
        }
    }

    /// Where red sits in each 2x2 cell: (column, row). Blue is on the other corner.
    pub fn red(self) -> (usize, usize) {
        match self {
            Self::Rggb => (0, 0),
            Self::Grbg => (1, 0),
            Self::Gbrg => (0, 1),
            Self::Bggr => (1, 1),
        }
    }
}

/// One frame, ten bits a sample.
#[derive(Clone, Debug)]
pub struct Raw {
    pub width: usize,
    pub height: usize,
    pub bayer: Bayer,
    pub data: Vec<u16>,
}

/// Bytes of picture in a packed ten-bit line, before the padding.
pub fn packed_line(width: usize) -> usize {
    (width * 5).div_ceil(4)
}

/// Unpacks MIPI RAW10: four samples' high bytes, then one byte with their low two bits.
pub fn unpack10(
    bytes: &[u8],
    width: usize,
    height: usize,
    stride: usize,
    bayer: Bayer,
) -> Result<Raw, String> {
    if width == 0 || height == 0 || !width.is_multiple_of(4) || !height.is_multiple_of(2) {
        return Err(format!(
            "a {width}x{height} frame can't be packed ten-bit Bayer"
        ));
    }
    let line = packed_line(width);
    if stride < line {
        return Err(format!(
            "{stride} bytes a line is too few for {width} pixels ({line} needed)"
        ));
    }
    let need = stride * (height - 1) + line;
    if bytes.len() < need {
        return Err(format!(
            "the frame has {} bytes, {need} needed",
            bytes.len()
        ));
    }
    let mut data = Vec::with_capacity(width * height);
    for y in 0..height {
        for g in bytes[y * stride..y * stride + line].as_chunks::<5>().0 {
            for i in 0..4 {
                data.push(u16::from(g[i]) << 2 | u16::from(g[4] >> (2 * i) & 3));
            }
        }
    }
    Ok(Raw {
        width,
        height,
        bayer,
        data,
    })
}

/// Packs a frame again: the tests and the pretend camera use it.
pub fn pack10(raw: &Raw, stride: usize) -> Vec<u8> {
    let mut out = vec![0u8; stride * raw.height];
    for y in 0..raw.height {
        let src = &raw.data[y * raw.width..(y + 1) * raw.width];
        for (g, o) in src
            .as_chunks::<4>()
            .0
            .iter()
            .zip(out[y * stride..].as_chunks_mut::<5>().0)
        {
            for i in 0..4 {
                o[i] = (g[i] >> 2) as u8;
                o[4] |= ((g[i] & 3) as u8) << (2 * i);
            }
        }
    }
    out
}
