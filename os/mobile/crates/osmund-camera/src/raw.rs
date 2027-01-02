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

/// A part of a frame, in the sensor's own pixels. Every number is even, so the colour pattern stays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Part {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

impl Part {
    /// The middle of a `width` by `height` frame in the shape `across` to `down` (upright, as it is looked at),
    /// `zoom` times as near.
    pub fn middle(
        (width, height): (usize, usize),
        turns: u8,
        (across, down): (usize, usize),
        zoom: f32,
    ) -> Self {
        let (a, d) = if turns % 2 == 1 {
            (down, across)
        } else {
            (across, down)
        };
        let (w, h) = if width * d > height * a {
            (height as f32 * a as f32 / d as f32, height as f32)
        } else {
            (width as f32, width as f32 * d as f32 / a as f32)
        };
        // Whole steps of four, so that no row is left with a rest
        let even = |v: f32, most: usize| {
            ((v / zoom.max(1.0) / 4.0).round() as usize * 4).clamp(16.min(most), most)
        };
        let (w, h) = (even(w, width), even(h, height));
        Self {
            x: (width - w) / 4 * 2,
            y: (height - h) / 4 * 2,
            width: w,
            height: h,
        }
    }
}

impl Raw {
    /// Cuts a part out, into memory nobody needs any more.
    pub fn part(&self, p: Part, mut data: Vec<u16>) -> Self {
        data.clear();
        data.reserve(p.width * p.height);
        for row in self.data.chunks_exact(self.width).skip(p.y).take(p.height) {
            data.extend_from_slice(&row[p.x..p.x + p.width]);
        }
        Self {
            width: p.width,
            height: p.height,
            bayer: self.bayer,
            data,
        }
    }

    /// Half as wide and high with the same colour pattern, each sample the average of four: what the sensor itself
    /// gives for its smaller picture.
    pub fn half(&self) -> Self {
        let (w, h) = (self.width / 8 * 4, self.height / 4 * 2);
        let at = |x: usize, y: usize| u32::from(self.data[y * self.width + x]);
        let mut data = Vec::with_capacity(w * h);
        for y in 0..h {
            let sy = y / 2 * 4 + y % 2;
            for x in 0..w {
                let sx = x / 2 * 4 + x % 2;
                let sum = at(sx, sy) + at(sx + 2, sy) + at(sx, sy + 2) + at(sx + 2, sy + 2);
                data.push(((sum + 2) / 4) as u16);
            }
        }
        Self {
            width: w,
            height: h,
            bayer: self.bayer,
            data,
        }
    }
}

/// How a driver lays samples out in memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Packing {
    /// Ten bits, four samples in five bytes, as on the wire: the phone's
    Ten,
    /// Eight bits a sample
    Eight,
    /// Ten bits in the low end of two bytes
    Words,
}

impl Packing {
    /// Bytes of picture in a line.
    pub fn line(self, width: usize) -> usize {
        match self {
            Self::Ten => packed_line(width),
            Self::Eight => width,
            Self::Words => width * 2,
        }
    }

    pub fn unpack(
        self,
        old: Vec<u16>,
        bytes: &[u8],
        width: usize,
        height: usize,
        stride: usize,
        bayer: Bayer,
    ) -> Result<Raw, String> {
        if self == Self::Ten {
            return unpack10_into(old, bytes, width, height, stride, bayer);
        }
        let line = self.line(width);
        if width < 2
            || height < 2
            || !width.is_multiple_of(2)
            || !height.is_multiple_of(2)
            || stride < line
        {
            return Err(format!(
                "a {width}x{height} frame at {stride} bytes a line isn't whole Bayer cells"
            ));
        }
        if bytes.len() < stride * (height - 1) + line {
            return Err(format!("the frame has only {} bytes", bytes.len()));
        }
        let lines = (0..height).map(|y| &bytes[y * stride..y * stride + line]);
        let data = if self == Self::Eight {
            lines
                .flatten()
                .map(|&b| u16::from(b) << 2 | u16::from(b) >> 6)
                .collect()
        } else {
            lines
                .flat_map(|l| l.as_chunks::<2>().0)
                .map(|&w| u16::from_le_bytes(w).min(1023))
                .collect()
        };
        Ok(Raw {
            width,
            height,
            bayer,
            data,
        })
    }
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
    unpack10_into(Vec::new(), bytes, width, height, stride, bayer)
}

/// The same into the memory of a frame nobody needs any more: new memory for each costs more than the unpacking.
pub fn unpack10_into(
    mut data: Vec<u16>,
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
    data.resize(width * height, 0);
    for (row, from) in data.chunks_exact_mut(width).zip(bytes.chunks(stride)) {
        let groups = from[..line].as_chunks::<5>().0;
        for (o, g) in row.as_chunks_mut::<4>().0.iter_mut().zip(groups) {
            for i in 0..4 {
                o[i] = u16::from(g[i]) << 2 | u16::from(g[4] >> (2 * i) & 3);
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
