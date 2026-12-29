//! Zero-dependency RFC-1950 (zlib) / RFC-1951 (DEFLATE) / RFC-1952 (gzip) fallback codec.
//!
//! Used automatically by `compress.rs` only when the host OS does not provide a native
//! shared `libz.so.1` / `zlib1.dll` (for example on stock Windows 11 machines without MSYS2/vcpkg),
//! ensuring `.dmg`, `.pkg`, and `.zip` extraction works out-of-the-box everywhere.

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    bit_buf: u64,
    bit_cnt: u32,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0, bit_buf: 0, bit_cnt: 0 }
    }

    #[inline]
    fn fill(&mut self, n: u32) -> Result<(), String> {
        while self.bit_cnt < n {
            if self.pos >= self.data.len() {
                return Err("unexpected EOF in deflate stream".into());
            }
            self.bit_buf |= (self.data[self.pos] as u64) << self.bit_cnt;
            self.pos += 1;
            self.bit_cnt += 8;
        }
        Ok(())
    }

    #[inline]
    fn read_bits(&mut self, n: u32) -> Result<u32, String> {
        if n == 0 {
            return Ok(0);
        }
        self.fill(n)?;
        let val = (self.bit_buf & ((1u64 << n) - 1)) as u32;
        self.bit_buf >>= n;
        self.bit_cnt -= n;
        Ok(val)
    }

    fn align_byte(&mut self) {
        let drop_bits = self.bit_cnt & 7;
        self.bit_buf >>= drop_bits;
        self.bit_cnt -= drop_bits;
    }

    fn read_aligned_bytes(&mut self, dst: &mut [u8]) -> Result<(), String> {
        self.align_byte();
        for b in dst.iter_mut() {
            if self.bit_cnt >= 8 {
                *b = (self.bit_buf & 0xff) as u8;
                self.bit_buf >>= 8;
                self.bit_cnt -= 8;
            } else if self.pos < self.data.len() {
                *b = self.data[self.pos];
                self.pos += 1;
            } else {
                return Err("unexpected EOF in stored deflate block".into());
            }
        }
        Ok(())
    }
}

struct HuffTree {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl HuffTree {
    fn from_lengths(lengths: &[u8]) -> Result<Self, String> {
        let mut counts = [0u16; 16];
        for &len in lengths {
            if len as usize >= 16 {
                return Err("invalid huffman code length".into());
            }
            if len > 0 {
                counts[len as usize] += 1;
            }
        }
        let mut offsets = [0u16; 16];
        let mut total = 0u16;
        for bits in 1..16 {
            offsets[bits] = total;
            total = total.saturating_add(counts[bits]);
        }
        let mut symbols = vec![0u16; total as usize];
        for (sym, &len) in lengths.iter().enumerate() {
            if len > 0 {
                let idx = offsets[len as usize] as usize;
                offsets[len as usize] += 1;
                symbols[idx] = sym as u16;
            }
        }
        Ok(Self { counts, symbols })
    }

    fn decode(&self, br: &mut BitReader<'_>) -> Result<u16, String> {
        let mut code = 0i32;
        let mut first = 0i32;
        let mut index = 0i32;
        for len in 1..16 {
            code |= br.read_bits(1)? as i32;
            let count = self.counts[len] as i32;
            if code - count < first {
                return Ok(self.symbols[(index + (code - first)) as usize]);
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err("invalid huffman symbol in deflate stream".into())
    }
}

fn fixed_trees() -> (HuffTree, HuffTree) {
    let mut ll = [0u8; 288];
    for b in ll.iter_mut().take(144) { *b = 8; }
    for b in ll[144..256].iter_mut() { *b = 9; }
    for b in ll[256..280].iter_mut() { *b = 7; }
    for b in ll[280..288].iter_mut() { *b = 8; }
    let dist = [5u8; 32];
    (HuffTree::from_lengths(&ll).unwrap(), HuffTree::from_lengths(&dist).unwrap())
}

fn decode_huff_block(br: &mut BitReader<'_>, ll: &HuffTree, dist: &HuffTree, out: &mut Vec<u8>) -> Result<(), String> {
    const LEN_BASE: [u16; 29] = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31,
        35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258,
    ];
    const LEN_EXTRA: [u32; 29] = [
        0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2,
        3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
    ];
    const DIST_BASE: [u16; 30] = [
        1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193,
        257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
    ];
    const DIST_EXTRA: [u32; 30] = [
        0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6,
        7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13,
    ];

    loop {
        let sym = ll.decode(br)?;
        if sym < 256 {
            out.push(sym as u8);
        } else if sym == 256 {
            return Ok(());
        } else {
            let li = (sym - 257) as usize;
            if li >= LEN_BASE.len() {
                return Err(format!("invalid deflate length symbol {sym}"));
            }
            let length = LEN_BASE[li] as usize + br.read_bits(LEN_EXTRA[li])? as usize;
            let ds = dist.decode(br)? as usize;
            if ds >= DIST_BASE.len() {
                return Err(format!("invalid deflate distance symbol {ds}"));
            }
            let distance = DIST_BASE[ds] as usize + br.read_bits(DIST_EXTRA[ds])? as usize;
            if distance == 0 || distance > out.len() {
                return Err("deflate back-reference out of bounds".into());
            }
            for _ in 0..length {
                let b = out[out.len() - distance];
                out.push(b);
            }
        }
    }
}

pub fn inflate_raw(input: &[u8]) -> Result<Vec<u8>, String> {
    let mut br = BitReader::new(input);
    let mut out = Vec::with_capacity(input.len().saturating_mul(2).max(256));
    loop {
        let bfinal = br.read_bits(1)?;
        let btype = br.read_bits(2)?;
        match btype {
            0 => {
                let mut hdr = [0u8; 4];
                br.read_aligned_bytes(&mut hdr)?;
                let len = u16::from_le_bytes([hdr[0], hdr[1]]);
                let nlen = u16::from_le_bytes([hdr[2], hdr[3]]);
                if len != !nlen {
                    return Err("invalid stored deflate block length".into());
                }
                let start = out.len();
                out.resize(start + len as usize, 0);
                br.read_aligned_bytes(&mut out[start..])?;
            }
            1 => {
                let (ll, dist) = fixed_trees();
                decode_huff_block(&mut br, &ll, &dist, &mut out)?;
            }
            2 => {
                const CL_ORDER: [usize; 19] = [
                    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
                ];
                let hlit = br.read_bits(5)? as usize + 257;
                let hdist = br.read_bits(5)? as usize + 1;
                let hclen = br.read_bits(4)? as usize + 4;
                let mut cl_lens = [0u8; 19];
                for i in 0..hclen {
                    cl_lens[CL_ORDER[i]] = br.read_bits(3)? as u8;
                }
                let cl_tree = HuffTree::from_lengths(&cl_lens)?;
                let total = hlit + hdist;
                let mut lens = Vec::with_capacity(total);
                while lens.len() < total {
                    let s = cl_tree.decode(&mut br)?;
                    match s {
                        0..=15 => lens.push(s as u8),
                        16 => {
                            let prev = *lens.last().ok_or("invalid RLE 16 in deflate")?;
                            let rep = br.read_bits(2)? as usize + 3;
                            lens.extend(std::iter::repeat_n(prev, rep));
                        }
                        17 => {
                            let rep = br.read_bits(3)? as usize + 3;
                            lens.extend(std::iter::repeat_n(0u8, rep));
                        }
                        18 => {
                            let rep = br.read_bits(7)? as usize + 11;
                            lens.extend(std::iter::repeat_n(0u8, rep));
                        }
                        _ => return Err("invalid code-length symbol".into()),
                    }
                }
                let ll = HuffTree::from_lengths(&lens[..hlit])?;
                let dist = HuffTree::from_lengths(&lens[hlit..total])?;
                decode_huff_block(&mut br, &ll, &dist, &mut out)?;
            }
            _ => return Err("invalid deflate block type 3".into()),
        }
        if bfinal != 0 {
            break;
        }
    }
    Ok(out)
}

fn adler32(data: &[u8]) -> u32 {
    const MOD: u32 = 65521;
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in data {
        a = (a + byte as u32) % MOD;
        b = (b + a) % MOD;
    }
    (b << 16) | a
}

pub fn decompress_zlib(input: &[u8]) -> Result<Vec<u8>, String> {
    if input.len() < 6 {
        return Err("zlib stream too short".into());
    }
    let cmf = input[0];
    let flg = input[1];
    if (cmf & 0x0f) != 8 || (((cmf as u16) << 8) | flg as u16) % 31 != 0 {
        return Err("invalid zlib header".into());
    }
    let start = if (flg & 0x20) != 0 { 6 } else { 2 };
    if start >= input.len() {
        return Err("truncated zlib header".into());
    }
    inflate_raw(&input[start..])
}

pub fn decompress_gzip(input: &[u8]) -> Result<Vec<u8>, String> {
    if input.len() < 18 || input[0] != 0x1f || input[1] != 0x8b || input[2] != 8 {
        return Err("invalid gzip header".into());
    }
    let flg = input[3];
    let mut pos = 10usize;
    if (flg & 0x04) != 0 {
        if pos + 2 > input.len() { return Err("truncated gzip extra".into()); }
        let xlen = u16::from_le_bytes([input[pos], input[pos + 1]]) as usize;
        pos += 2 + xlen;
    }
    if (flg & 0x08) != 0 {
        while pos < input.len() && input[pos] != 0 { pos += 1; }
        pos += 1;
    }
    if (flg & 0x10) != 0 {
        while pos < input.len() && input[pos] != 0 { pos += 1; }
        pos += 1;
    }
    if (flg & 0x02) != 0 {
        pos += 2;
    }
    if pos >= input.len() {
        return Err("truncated gzip stream".into());
    }
    inflate_raw(&input[pos..])
}

pub fn compress_zlib(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len() + 16);
    // RFC-1950 zlib header: CMF=0x78 (deflate, 32K window), FLG=0x01 (check bits valid)
    out.push(0x78);
    out.push(0x01);
    let mut pos = 0usize;
    loop {
        let rem = input.len() - pos;
        let chunk = rem.min(65535);
        let is_final = pos + chunk == input.len();
        out.push(if is_final { 0x01 } else { 0x00 }); // BFINAL + BTYPE=00 (stored)
        let len = chunk as u16;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(&input[pos..pos + chunk]);
        pos += chunk;
        if is_final {
            break;
        }
    }
    out.extend_from_slice(&adler32(input).to_be_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_decodes_both_stored_and_huffman_zlib() {
        let payload = b"Obuntu Mac AOT universal DMG/PKG/ZIP deflate fallback test payload! ".repeat(12);
        let stored = compress_zlib(&payload);
        assert_eq!(decompress_zlib(&stored).unwrap(), payload);
        // Also verify against native libz compressed stream (dynamic/fixed Huffman + LZ77) when present
        if let Ok(huff) = crate::compress::compress_zlib(&payload) {
            assert_eq!(decompress_zlib(&huff).unwrap(), payload);
        }
    }
}
