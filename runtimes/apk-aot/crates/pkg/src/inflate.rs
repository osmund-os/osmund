#![forbid(unsafe_code)]
//! Pure-Rust RFC 1951 raw DEFLATE decompressor (stored, fixed Huffman, dynamic Huffman)
//! with strict output-size bounds to prevent zip-bomb memory exhaustion.

const MAX_BITS: usize = 15;
const MAX_LCODES: usize = 286;
const MAX_DCODES: usize = 30;
const MAX_CODES: usize = MAX_LCODES + MAX_DCODES;

const LEN_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
    131, 163, 195, 227, 258,
];
const LEN_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12,
    13, 13,
];
const CODE_LEN_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    bit_buf: u32,
    bit_count: u8,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            bit_buf: 0,
            bit_count: 0,
        }
    }

    fn read_bits(&mut self, count: u8) -> Result<u32, String> {
        while self.bit_count < count {
            if self.pos >= self.data.len() {
                return Err("unexpected EOF in DEFLATE stream".into());
            }
            self.bit_buf |= (self.data[self.pos] as u32) << self.bit_count;
            self.pos += 1;
            self.bit_count += 8;
        }
        let mask = if count == 32 {
            u32::MAX
        } else {
            (1u32 << count) - 1
        };
        let val = self.bit_buf & mask;
        self.bit_buf >>= count;
        self.bit_count -= count;
        Ok(val)
    }

    fn align_byte(&mut self) {
        let drop = self.bit_count % 8;
        if drop > 0 {
            self.bit_buf >>= drop;
            self.bit_count -= drop;
        }
    }

    fn read_aligned_bytes(&mut self, len: usize) -> Result<Vec<u8>, String> {
        let mut out = Vec::with_capacity(len);
        while out.len() < len && self.bit_count >= 8 {
            out.push((self.bit_buf & 0xFF) as u8);
            self.bit_buf >>= 8;
            self.bit_count -= 8;
        }
        let rem = len - out.len();
        if self.pos + rem > self.data.len() {
            return Err("unexpected EOF in stored DEFLATE block".into());
        }
        out.extend_from_slice(&self.data[self.pos..self.pos + rem]);
        self.pos += rem;
        Ok(out)
    }
}

struct HuffmanTree {
    counts: [u16; MAX_BITS + 1],
    symbols: Vec<u16>,
}

impl HuffmanTree {
    fn from_lengths(lengths: &[u8]) -> Result<Self, String> {
        let mut counts = [0u16; MAX_BITS + 1];
        for &len in lengths {
            if (len as usize) > MAX_BITS {
                return Err("invalid Huffman code length".into());
            }
            counts[len as usize] += 1;
        }
        let mut offsets = [0u16; MAX_BITS + 1];
        for bits in 1..MAX_BITS {
            offsets[bits + 1] = offsets[bits] + counts[bits];
        }
        let mut symbols = vec![0u16; lengths.len()];
        for (sym, &len) in lengths.iter().enumerate() {
            if len != 0 {
                let idx = offsets[len as usize] as usize;
                if idx >= symbols.len() {
                    return Err("Huffman symbol table overflow".into());
                }
                symbols[idx] = sym as u16;
                offsets[len as usize] += 1;
            }
        }
        Ok(Self { counts, symbols })
    }

    fn decode(&self, reader: &mut BitReader<'_>) -> Result<u16, String> {
        let mut code: i32 = 0;
        let mut first: i32 = 0;
        let mut index: i32 = 0;
        for len in 1..=MAX_BITS {
            code |= reader.read_bits(1)? as i32;
            let count = self.counts[len] as i32;
            if code - count < first {
                let sym_idx = (index + (code - first)) as usize;
                return self
                    .symbols
                    .get(sym_idx)
                    .copied()
                    .ok_or_else(|| "Huffman decode index out of bounds".into());
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err("invalid Huffman code in DEFLATE stream".into())
    }
}

fn fixed_trees() -> Result<(HuffmanTree, HuffmanTree), String> {
    let mut lit_lengths = [0u8; 288];
    for b in &mut lit_lengths[0..144] {
        *b = 8;
    }
    for b in &mut lit_lengths[144..256] {
        *b = 9;
    }
    for b in &mut lit_lengths[256..280] {
        *b = 7;
    }
    for b in &mut lit_lengths[280..288] {
        *b = 8;
    }
    let dist_lengths = [5u8; 32];
    Ok((
        HuffmanTree::from_lengths(&lit_lengths)?,
        HuffmanTree::from_lengths(&dist_lengths)?,
    ))
}

/// Decompresses a raw RFC 1951 DEFLATE stream, failing if output exceeds `max_output_bytes`.
pub fn inflate_raw(input: &[u8], max_output_bytes: usize) -> Result<Vec<u8>, String> {
    let mut reader = BitReader::new(input);
    let mut out = Vec::new();

    loop {
        let bfinal = reader.read_bits(1)?;
        let btype = reader.read_bits(2)?;

        match btype {
            0 => {
                reader.align_byte();
                let header = reader.read_aligned_bytes(4)?;
                let len = u16::from_le_bytes([header[0], header[1]]);
                let nlen = u16::from_le_bytes([header[2], header[3]]);
                if len != !nlen {
                    return Err("corrupt stored DEFLATE block length".into());
                }
                if out.len().saturating_add(len as usize) > max_output_bytes {
                    return Err("DEFLATE output exceeds maximum allowed size".into());
                }
                let block = reader.read_aligned_bytes(len as usize)?;
                out.extend_from_slice(&block);
            }
            1 | 2 => {
                let (lit_tree, dist_tree) = if btype == 1 {
                    fixed_trees()?
                } else {
                    let hlit = (reader.read_bits(5)? as usize) + 257;
                    let hdist = (reader.read_bits(5)? as usize) + 1;
                    let hclen = (reader.read_bits(4)? as usize) + 4;
                    if hlit > MAX_LCODES || hdist > MAX_DCODES {
                        return Err("invalid dynamic Huffman header counts".into());
                    }
                    let mut cl_lengths = [0u8; 19];
                    for i in 0..hclen {
                        cl_lengths[CODE_LEN_ORDER[i]] = reader.read_bits(3)? as u8;
                    }
                    let cl_tree = HuffmanTree::from_lengths(&cl_lengths)?;
                    let total = hlit + hdist;
                    let mut lengths = [0u8; MAX_CODES];
                    let mut idx = 0;
                    while idx < total {
                        let sym = cl_tree.decode(&mut reader)?;
                        match sym {
                            0..=15 => {
                                lengths[idx] = sym as u8;
                                idx += 1;
                            }
                            16 => {
                                if idx == 0 {
                                    return Err("repeat code 16 with no previous length".into());
                                }
                                let repeat = (reader.read_bits(2)? as usize) + 3;
                                let prev = lengths[idx - 1];
                                if idx + repeat > total {
                                    return Err("repeat code 16 overflows code lengths".into());
                                }
                                for _ in 0..repeat {
                                    lengths[idx] = prev;
                                    idx += 1;
                                }
                            }
                            17 => {
                                let repeat = (reader.read_bits(3)? as usize) + 3;
                                if idx + repeat > total {
                                    return Err("repeat code 17 overflows code lengths".into());
                                }
                                idx += repeat;
                            }
                            18 => {
                                let repeat = (reader.read_bits(7)? as usize) + 11;
                                if idx + repeat > total {
                                    return Err("repeat code 18 overflows code lengths".into());
                                }
                                idx += repeat;
                            }
                            _ => return Err("invalid code-length symbol".into()),
                        }
                    }
                    (
                        HuffmanTree::from_lengths(&lengths[..hlit])?,
                        HuffmanTree::from_lengths(&lengths[hlit..hlit + hdist])?,
                    )
                };

                loop {
                    let sym = lit_tree.decode(&mut reader)?;
                    if sym < 256 {
                        if out.len() >= max_output_bytes {
                            return Err("DEFLATE output exceeds maximum allowed size".into());
                        }
                        out.push(sym as u8);
                    } else if sym == 256 {
                        break;
                    } else {
                        let len_idx = (sym - 257) as usize;
                        if len_idx >= LEN_BASE.len() {
                            return Err("invalid DEFLATE length symbol".into());
                        }
                        let length = LEN_BASE[len_idx] as usize
                            + reader.read_bits(LEN_EXTRA[len_idx])? as usize;
                        let dist_sym = dist_tree.decode(&mut reader)? as usize;
                        if dist_sym >= DIST_BASE.len() {
                            return Err("invalid DEFLATE distance symbol".into());
                        }
                        let distance = DIST_BASE[dist_sym] as usize
                            + reader.read_bits(DIST_EXTRA[dist_sym])? as usize;
                        if distance == 0 || distance > out.len() {
                            return Err("DEFLATE back-reference before start of output".into());
                        }
                        if out.len().saturating_add(length) > max_output_bytes {
                            return Err("DEFLATE output exceeds maximum allowed size".into());
                        }
                        for _ in 0..length {
                            let byte = out[out.len() - distance];
                            out.push(byte);
                        }
                    }
                }
            }
            _ => return Err("reserved DEFLATE block type 3".into()),
        }

        if bfinal != 0 {
            break;
        }
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inflate_stored_and_fixed_huffman_blocks() {
        // Stored block: "OSmund"
        let stored = [0x01, 0x06, 0x00, 0xF9, 0xFF, b'O', b'S', b'm', b'u', b'n', b'd'];
        assert_eq!(inflate_raw(&stored, 64).unwrap(), b"OSmund");

        // Fixed Huffman compressed "hello hello hello" (raw RFC 1951 stream)
        let fixed = [0xCB, 0x48, 0xCD, 0xC9, 0xC9, 0x57, 0xC8, 0x40, 0x90, 0x00];
        assert_eq!(inflate_raw(&fixed, 64).unwrap(), b"hello hello hello");

        // Output bound protection
        assert!(inflate_raw(&fixed, 4).is_err());
    }
}
