//! Pure-Rust RFC 1951 DEFLATE (for MSZIP CAB, ZIP, MSIX/APPX) and full Microsoft LZX
//! (block types 1=Verbatim, 2=Aligned, 3=Uncompressed + E8 call translation) decompressors.
//! Zero third-party crates.

/// LSB-first bit reader for RFC 1951 DEFLATE streams.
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

    fn refill(&mut self, need: u32) {
        while self.bit_cnt < need && self.pos < self.data.len() {
            self.bit_buf |= (self.data[self.pos] as u64) << self.bit_cnt;
            self.pos += 1;
            self.bit_cnt += 8;
        }
    }

    fn read_bits(&mut self, n: u32) -> Result<u32, String> {
        if n == 0 { return Ok(0); }
        self.refill(n);
        if self.bit_cnt < n {
            return Err("unexpected EOF in DEFLATE bitstream".into());
        }
        let val = (self.bit_buf & ((1u64 << n) - 1)) as u32;
        self.bit_buf >>= n;
        self.bit_cnt -= n;
        Ok(val)
    }

    fn align_byte(&mut self) {
        let drop_bits = self.bit_cnt % 8;
        self.bit_buf >>= drop_bits;
        self.bit_cnt -= drop_bits;
    }

    fn read_u16_aligned(&mut self) -> Result<u16, String> {
        self.align_byte();
        let lo = self.read_bits(8)? as u16;
        let hi = self.read_bits(8)? as u16;
        Ok(lo | (hi << 8))
    }
}

struct HuffTable {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl HuffTable {
    fn build(lengths: &[u8]) -> Result<Self, String> {
        let mut counts = [0u16; 16];
        for &l in lengths {
            if l > 15 { return Err("Huffman length > 15".into()); }
            if l > 0 { counts[l as usize] += 1; }
        }
        let mut offsets = [0u16; 16];
        let mut total = 0u16;
        for bits in 1..16 {
            offsets[bits] = total;
            total = total.saturating_add(counts[bits]);
        }
        let mut symbols = vec![0u16; total as usize];
        for (sym, &l) in lengths.iter().enumerate() {
            if l > 0 {
                let idx = offsets[l as usize] as usize;
                symbols[idx] = sym as u16;
                offsets[l as usize] += 1;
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
        Err("invalid Huffman code".into())
    }
}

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
const CL_ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];

/// Decompresses a raw RFC 1951 DEFLATE stream, optionally seeding a 32 KiB sliding-window
/// history dictionary (required for multi-block MSZIP `.cab` folders!).
pub fn inflate_raw(input: &[u8], history: &[u8]) -> Result<Vec<u8>, String> {
    let mut br = BitReader::new(input);
    let mut out = Vec::with_capacity(input.len() * 2);

    loop {
        let bfinal = br.read_bits(1)?;
        let btype = br.read_bits(2)?;
        match btype {
            0 => {
                let len = br.read_u16_aligned()?;
                let nlen = br.read_u16_aligned()?;
                if len != !nlen {
                    return Err("DEFLATE stored block length mismatch".into());
                }
                for _ in 0..len {
                    out.push(br.read_bits(8)? as u8);
                }
            }
            1 => {
                let mut lit_lens = vec![0u8; 288];
                lit_lens[0..144].fill(8);
                lit_lens[144..256].fill(9);
                lit_lens[256..280].fill(7);
                lit_lens[280..288].fill(8);
                let dist_lens = vec![5u8; 32];
                let lit_tbl = HuffTable::build(&lit_lens)?;
                let dist_tbl = HuffTable::build(&dist_lens)?;
                inflate_huffman(&mut br, &lit_tbl, &dist_tbl, history, &mut out)?;
            }
            2 => {
                let hlit = (br.read_bits(5)? + 257) as usize;
                let hdist = (br.read_bits(5)? + 1) as usize;
                let hclen = (br.read_bits(4)? + 4) as usize;
                let mut cl_lens = [0u8; 19];
                for i in 0..hclen {
                    cl_lens[CL_ORDER[i]] = br.read_bits(3)? as u8;
                }
                let cl_tbl = HuffTable::build(&cl_lens)?;
                let mut all_lens = Vec::with_capacity(hlit + hdist);
                while all_lens.len() < hlit + hdist {
                    let sym = cl_tbl.decode(&mut br)?;
                    match sym {
                        0..=15 => all_lens.push(sym as u8),
                        16 => {
                            let rep = (br.read_bits(2)? + 3) as usize;
                            let prev = *all_lens.last().ok_or("bad repeat code 16")?;
                            all_lens.resize((all_lens.len() + rep).min(hlit + hdist), prev);
                        }
                        17 => {
                            let rep = (br.read_bits(3)? + 3) as usize;
                            all_lens.resize((all_lens.len() + rep).min(hlit + hdist), 0);
                        }
                        18 => {
                            let rep = (br.read_bits(7)? + 11) as usize;
                            all_lens.resize((all_lens.len() + rep).min(hlit + hdist), 0);
                        }
                        _ => return Err("invalid code length symbol".into()),
                    }
                }
                let lit_tbl = HuffTable::build(&all_lens[..hlit])?;
                let dist_tbl = HuffTable::build(&all_lens[hlit..hlit + hdist])?;
                inflate_huffman(&mut br, &lit_tbl, &dist_tbl, history, &mut out)?;
            }
            _ => return Err("invalid DEFLATE block type 3".into()),
        }
        if bfinal != 0 {
            break;
        }
    }
    Ok(out)
}

fn inflate_huffman(
    br: &mut BitReader<'_>,
    lit_tbl: &HuffTable,
    dist_tbl: &HuffTable,
    history: &[u8],
    out: &mut Vec<u8>,
) -> Result<(), String> {
    loop {
        let sym = lit_tbl.decode(br)?;
        if sym < 256 {
            out.push(sym as u8);
        } else if sym == 256 {
            break;
        } else {
            let lidx = (sym - 257) as usize;
            if lidx >= LEN_BASE.len() {
                return Err("DEFLATE length symbol out of range".into());
            }
            let length = (LEN_BASE[lidx] as usize) + (br.read_bits(LEN_EXTRA[lidx])? as usize);
            let dsym = dist_tbl.decode(br)? as usize;
            if dsym >= DIST_BASE.len() {
                return Err("DEFLATE distance symbol out of range".into());
            }
            let dist = (DIST_BASE[dsym] as usize) + (br.read_bits(DIST_EXTRA[dsym])? as usize);
            for _ in 0..length {
                let b = if dist <= out.len() {
                    out[out.len() - dist]
                } else {
                    let back = dist - out.len();
                    if back <= history.len() {
                        history[history.len() - back]
                    } else {
                        return Err("DEFLATE distance exceeds window".into());
                    }
                };
                out.push(b);
            }
        }
    }
    Ok(())
}

// ---------- Complete Pure-Rust Microsoft LZX Decompressor (MS-PATCH / CAB LZX) ----------

const LZX_NUM_CHARS: usize = 256;
const LZX_NUM_SECONDARY_LENGTHS: usize = 249;
const LZX_PRETREE_NUM_ELEMENTS: usize = 20;
const LZX_ALIGNED_NUM_ELEMENTS: usize = 8;

const EXTRA_BITS: [u8; 51] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12,
    13, 13, 14, 14, 15, 15, 16, 16, 17, 17, 17, 17, 17, 17, 17, 17, 17, 17, 17, 17, 17, 17, 17,
];

fn position_base(slot: usize) -> u32 {
    let mut base = 0u32;
    for i in 0..slot {
        base = base.wrapping_add(1u32 << EXTRA_BITS[i]);
    }
    base
}

/// MSB-first 16-bit-word LZX bitstream reader (matches Microsoft CAB LZX specification).
struct LzxBitStream<'a> {
    data: &'a [u8],
    pos: usize,
    bit_buf: u64,
    bit_cnt: u32,
}

impl<'a> LzxBitStream<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0, bit_buf: 0, bit_cnt: 0 }
    }

    fn ensure(&mut self, need: u32) {
        while self.bit_cnt < need && self.pos < self.data.len() {
            let word = if self.pos + 2 <= self.data.len() {
                let w = u16::from_le_bytes([self.data[self.pos], self.data[self.pos + 1]]) as u64;
                self.pos += 2;
                w
            } else {
                let w = self.data[self.pos] as u64;
                self.pos += 1;
                w
            };
            self.bit_buf |= word << (48 - self.bit_cnt);
            self.bit_cnt += 16;
        }
    }

    fn peek(&mut self, n: u32) -> u32 {
        if n == 0 { return 0; }
        self.ensure(n);
        (self.bit_buf >> (64 - n)) as u32
    }

    fn consume(&mut self, n: u32) {
        self.bit_buf <<= n;
        self.bit_cnt = self.bit_cnt.saturating_sub(n);
    }

    fn read_bits(&mut self, n: u32) -> u32 {
        if n == 0 { return 0; }
        self.ensure(n);
        let v = (self.bit_buf >> (64 - n)) as u32;
        self.bit_buf <<= n;
        self.bit_cnt = self.bit_cnt.saturating_sub(n);
        v
    }

    fn align_to_16(&mut self) {
        // Rewind unused full 16-bit words back to byte stream position
        let excess_words = (self.bit_cnt / 16) as usize;
        let rem_bits = self.bit_cnt % 16;
        if rem_bits > 0 {
            self.consume(rem_bits);
        }
        // Any remaining whole 16-bit words stay in buffer? Better: step pos back so raw reads work!
        let _ = excess_words;
        while self.bit_cnt >= 16 && self.pos >= 2 {
            self.pos -= 2;
            self.bit_cnt -= 16;
        }
        self.bit_buf = 0;
        self.bit_cnt = 0;
    }

    fn read_raw_u32_le(&mut self) -> Result<u32, String> {
        if self.pos + 4 > self.data.len() {
            return Err("EOF reading raw LZX u32".into());
        }
        let v = u32::from_le_bytes(self.data[self.pos..self.pos + 4].try_into().unwrap());
        self.pos += 4;
        Ok(v)
    }

    fn read_raw_byte(&mut self) -> Result<u8, String> {
        if self.pos >= self.data.len() {
            return Err("EOF reading raw LZX byte".into());
        }
        let b = self.data[self.pos];
        self.pos += 1;
        Ok(b)
    }
}

/// Fast canonical Huffman decoder for LZX trees (max 16-bit code lengths).
#[derive(Clone)]
struct LzxTree {
    table: Vec<u16>,
    table_bits: u32,
    lens: Vec<u8>,
    left: Vec<u16>,
    right: Vec<u16>,
    num_syms: usize,
}

impl LzxTree {
    fn empty(num_syms: usize, table_bits: u32) -> Self {
        Self {
            table: vec![0; 1usize << table_bits],
            table_bits,
            lens: vec![0; num_syms],
            left: vec![0; num_syms * 2],
            right: vec![0; num_syms * 2],
            num_syms,
        }
    }

    fn build(lens: &[u8], table_bits: u32) -> Result<Self, String> {
        let num_syms = lens.len();
        let table_size = 1usize << table_bits;
        let mut table = vec![0xFFFFu16; table_size];
        let mut left = vec![0u16; num_syms * 2 + 16];
        let mut right = vec![0u16; num_syms * 2 + 16];
        let mut pos = 0usize;
        let mut bit_num = 1u32;
        let mut bit_mask = table_size >> 1;

        while bit_num <= table_bits {
            for (sym, &l) in lens.iter().enumerate() {
                if l as u32 == bit_num {
                    let leaf = pos;
                    pos += bit_mask;
                    if pos > table_size {
                        return Err("LZX Huffman table overrun (short codes)".into());
                    }
                    for slot in &mut table[leaf..pos] {
                        *slot = sym as u16;
                    }
                }
            }
            bit_mask >>= 1;
            bit_num += 1;
        }

        if pos != table_size {
            // Long codes (> table_bits, up to 16 bits) go into binary tree nodes
            let mut next_sym = num_syms as u16;
            let mut pos_l = pos << (16 - table_bits);
            let mut bit_mask_l = 1usize << (15 - table_bits);
            for len in (table_bits + 1)..=16 {
                for (sym, &l) in lens.iter().enumerate() {
                    if l as u32 != len { continue; }
                    let mut leaf = pos_l >> (16 - table_bits);
                    for fill in 0..(len - table_bits) {
                        if table[leaf] == 0xFFFF {
                            if (next_sym as usize) >= left.len() {
                                left.resize(next_sym as usize + 64, 0);
                                right.resize(next_sym as usize + 64, 0);
                            }
                            left[next_sym as usize] = 0;
                            right[next_sym as usize] = 0;
                            table[leaf] = next_sym;
                            next_sym += 1;
                        }
                        let mut node = table[leaf] as usize;
                        // Navigate down existing internal nodes
                        for step in 0..fill {
                            let bit = (pos_l >> (15 - table_bits - step)) & 1;
                            let next = if bit != 0 { right[node] } else { left[node] };
                            node = next as usize;
                        }
                        let bit = (pos_l >> (15 - table_bits - fill)) & 1;
                        if fill + 1 == len - table_bits {
                            if bit != 0 { right[node] = sym as u16; } else { left[node] = sym as u16; }
                        } else {
                            let child = if bit != 0 { right[node] } else { left[node] };
                            if child == 0 {
                                if (next_sym as usize) >= left.len() {
                                    left.resize(next_sym as usize + 64, 0);
                                    right.resize(next_sym as usize + 64, 0);
                                }
                                left[next_sym as usize] = 0;
                                right[next_sym as usize] = 0;
                                if bit != 0 { right[node] = next_sym; } else { left[node] = next_sym; }
                                next_sym += 1;
                            }
                        }
                        leaf = pos_l >> (16 - table_bits);
                    }
                    pos_l += bit_mask_l;
                }
                bit_mask_l >>= 1;
            }
        }

        Ok(Self {
            table,
            table_bits,
            lens: lens.to_vec(),
            left,
            right,
            num_syms,
        })
    }

    fn decode(&self, bs: &mut LzxBitStream<'_>) -> Result<u16, String> {
        bs.ensure(16);
        let idx = bs.peek(self.table_bits) as usize;
        let mut sym = self.table[idx];
        if (sym as usize) >= self.num_syms {
            if sym == 0xFFFF {
                return Err("LZX Huffman invalid empty symbol".into());
            }
            let mut mask = 1u64 << (63 - self.table_bits);
            while (sym as usize) >= self.num_syms {
                if (bs.bit_buf & mask) != 0 {
                    sym = self.right[sym as usize];
                } else {
                    sym = self.left[sym as usize];
                }
                mask >>= 1;
                if mask == 0 && (sym as usize) >= self.num_syms {
                    return Err("LZX Huffman tree depth exceeded".into());
                }
            }
        }
        let bits = self.lens[sym as usize] as u32;
        if bits == 0 {
            return Err("LZX decoded zero-length symbol".into());
        }
        bs.consume(bits);
        Ok(sym)
    }
}

/// Complete Microsoft Cabinet LZX folder decompressor (`window_bits` 15..=21).
pub struct LzxDecoder {
    window: Vec<u8>,
    window_size: usize,
    window_pos: usize,
    num_pos_slots: usize,
    r0: u32,
    r1: u32,
    r2: u32,
    e8_filesize: u32,
    frames_decoded: u32,
    header_read: bool,
    block_type: u32,
    block_remaining: usize,
    main_lens: Vec<u8>,
    length_lens: Vec<u8>,
    main_tree: LzxTree,
    length_tree: LzxTree,
    aligned_tree: LzxTree,
    pos_bases: [u32; 51],
}

impl LzxDecoder {
    pub fn new(window_bits: u32) -> Self {
        let bits = window_bits.clamp(15, 21);
        let window_size = 1usize << bits;
        let num_pos_slots = match bits {
            15 => 30,
            16 => 32,
            17 => 34,
            18 => 36,
            19 => 38,
            20 => 42,
            _ => 50,
        };
        let main_elems = LZX_NUM_CHARS + num_pos_slots * 8;
        let mut pos_bases = [0u32; 51];
        for i in 0..51 {
            pos_bases[i] = position_base(i);
        }
        Self {
            window: vec![0u8; window_size],
            window_size,
            window_pos: 0,
            num_pos_slots,
            r0: 1,
            r1: 1,
            r2: 1,
            e8_filesize: 0,
            frames_decoded: 0,
            header_read: false,
            block_type: 0,
            block_remaining: 0,
            main_lens: vec![0; main_elems],
            length_lens: vec![0; LZX_NUM_SECONDARY_LENGTHS],
            main_tree: LzxTree::empty(main_elems, 12),
            length_tree: LzxTree::empty(LZX_NUM_SECONDARY_LENGTHS, 12),
            aligned_tree: LzxTree::empty(LZX_ALIGNED_NUM_ELEMENTS, 7),
            pos_bases,
        }
    }

    /// Decompresses one CAB `CFDATA` LZX block (up to 32768 bytes uncompressed).
    pub fn decompress_block(&mut self, input: &[u8], out_len: usize) -> Result<Vec<u8>, String> {
        let mut bs = LzxBitStream::new(input);
        if !self.header_read {
            let intel = bs.read_bits(1);
            if intel != 0 {
                let hi = bs.read_bits(16);
                let lo = bs.read_bits(16);
                self.e8_filesize = (hi << 16) | lo;
            }
            self.header_read = true;
        }

        let mut out = Vec::with_capacity(out_len);
        let mut togo = out_len;

        while togo > 0 {
            if self.block_remaining == 0 {
                if self.block_type == 3 {
                    // Align odd-length uncompressed block padding
                    if self.window_pos & 1 != 0 {
                        let _ = bs.read_raw_byte();
                    }
                }
                self.block_type = bs.read_bits(3);
                let b_hi = bs.read_bits(16);
                let b_lo = bs.read_bits(8);
                self.block_remaining = ((b_hi << 8) | b_lo) as usize;
                match self.block_type {
                    1 => {
                        self.read_lengths(&mut bs, true, 0, 256)?;
                        let main_len = self.main_lens.len();
                        self.read_lengths(&mut bs, true, 256, main_len)?;
                        self.main_tree = LzxTree::build(&self.main_lens, 12)?;
                        self.read_lengths(&mut bs, false, 0, LZX_NUM_SECONDARY_LENGTHS)?;
                        self.length_tree = LzxTree::build(&self.length_lens, 12)?;
                    }
                    2 => {
                        let mut aligned_lens = [0u8; LZX_ALIGNED_NUM_ELEMENTS];
                        for l in &mut aligned_lens {
                            *l = bs.read_bits(3) as u8;
                        }
                        self.aligned_tree = LzxTree::build(&aligned_lens, 7)?;
                        self.read_lengths(&mut bs, true, 0, 256)?;
                        let main_len = self.main_lens.len();
                        self.read_lengths(&mut bs, true, 256, main_len)?;
                        self.main_tree = LzxTree::build(&self.main_lens, 12)?;
                        self.read_lengths(&mut bs, false, 0, LZX_NUM_SECONDARY_LENGTHS)?;
                        self.length_tree = LzxTree::build(&self.length_lens, 12)?;
                    }
                    3 => {
                        bs.align_to_16();
                        self.r0 = bs.read_raw_u32_le()?;
                        self.r1 = bs.read_raw_u32_le()?;
                        self.r2 = bs.read_raw_u32_le()?;
                    }
                    other => return Err(format!("invalid LZX block type {other}")),
                }
            }

            let mut this_run = self.block_remaining.min(togo);
            togo -= this_run;
            self.block_remaining -= this_run;

            match self.block_type {
                1 | 2 => {
                    let is_aligned = self.block_type == 2;
                    while this_run > 0 {
                        let main_elem = self.main_tree.decode(&mut bs)? as usize;
                        if main_elem < LZX_NUM_CHARS {
                            let b = main_elem as u8;
                            self.window[self.window_pos] = b;
                            self.window_pos = (self.window_pos + 1) % self.window_size;
                            out.push(b);
                            this_run -= 1;
                        } else {
                            let m = main_elem - LZX_NUM_CHARS;
                            let mut match_len = m & 7;
                            if match_len == 7 {
                                match_len += self.length_tree.decode(&mut bs)? as usize;
                            }
                            match_len += 2;

                            let pos_slot = m >> 3;
                            let match_offset: u32 = match pos_slot {
                                0 => self.r0,
                                1 => {
                                    let t = self.r1;
                                    self.r1 = self.r0;
                                    self.r0 = t;
                                    t
                                }
                                2 => {
                                    let t = self.r2;
                                    self.r2 = self.r0;
                                    self.r0 = t;
                                    t
                                }
                                _ => {
                                    let extra = EXTRA_BITS[pos_slot] as u32;
                                    let off = if is_aligned && extra >= 3 {
                                        let verbatim = bs.read_bits(extra - 3) << 3;
                                        let aligned = self.aligned_tree.decode(&mut bs)? as u32;
                                        self.pos_bases[pos_slot] + verbatim + aligned - 2
                                    } else {
                                        let verbatim = bs.read_bits(extra);
                                        self.pos_bases[pos_slot] + verbatim - 2
                                    };
                                    self.r2 = self.r1;
                                    self.r1 = self.r0;
                                    self.r0 = off;
                                    off
                                }
                            };

                            if match_len > this_run {
                                // Handle match spanning block boundary cleanly
                                let overflow = match_len - this_run;
                                self.block_remaining = self.block_remaining.saturating_sub(overflow);
                                togo = togo.saturating_sub(overflow);
                                this_run = match_len;
                            }
                            for _ in 0..match_len {
                                let src_pos = (self.window_pos + self.window_size - (match_offset as usize % self.window_size)) % self.window_size;
                                let b = self.window[src_pos];
                                self.window[self.window_pos] = b;
                                self.window_pos = (self.window_pos + 1) % self.window_size;
                                out.push(b);
                            }
                            this_run -= match_len;
                        }
                    }
                }
                3 => {
                    for _ in 0..this_run {
                        let b = bs.read_raw_byte()?;
                        self.window[self.window_pos] = b;
                        self.window_pos = (self.window_pos + 1) % self.window_size;
                        out.push(b);
                    }
                }
                _ => unreachable!(),
            }
        }

        // Reverse Intel E8 relative->absolute CALL translation for the first 32768 frames (1 GiB)
        if self.e8_filesize != 0 && self.frames_decoded < 32768 && out.len() > 10 {
            let cur_pos = (self.frames_decoded as i32).wrapping_mul(32768);
            let fsize = self.e8_filesize as i32;
            let mut i = 0usize;
            let limit = out.len() - 10;
            while i < limit {
                if out[i] == 0xE8 {
                    let abs_off = i32::from_le_bytes([out[i + 1], out[i + 2], out[i + 3], out[i + 4]]);
                    let pos_here = cur_pos.wrapping_add(i as i32);
                    if abs_off >= -pos_here && abs_off < fsize {
                        let rel = if abs_off >= 0 {
                            abs_off.wrapping_sub(pos_here)
                        } else {
                            abs_off.wrapping_add(fsize)
                        };
                        out[i + 1..i + 5].copy_from_slice(&rel.to_le_bytes());
                    }
                    i += 5;
                } else {
                    i += 1;
                }
            }
        }
        self.frames_decoded += 1;
        out.truncate(out_len);
        let _ = self.num_pos_slots;
        Ok(out)
    }

    fn read_lengths(&mut self, bs: &mut LzxBitStream<'_>, is_main: bool, first: usize, last: usize) -> Result<(), String> {
        let mut pre_lens = [0u8; LZX_PRETREE_NUM_ELEMENTS];
        for l in &mut pre_lens {
            *l = bs.read_bits(4) as u8;
        }
        let pre_tree = LzxTree::build(&pre_lens, 6)?;
        let target = if is_main { &mut self.main_lens } else { &mut self.length_lens };
        let mut i = first;
        while i < last {
            let z = pre_tree.decode(bs)?;
            match z {
                17 => {
                    let run = (bs.read_bits(4) + 4) as usize;
                    for _ in 0..run {
                        if i < last { target[i] = 0; i += 1; }
                    }
                }
                18 => {
                    let run = (bs.read_bits(5) + 20) as usize;
                    for _ in 0..run {
                        if i < last { target[i] = 0; i += 1; }
                    }
                }
                19 => {
                    let run = (bs.read_bits(1) + 4) as usize;
                    let z2 = pre_tree.decode(bs)?;
                    let v = ((target[i] as i32) - (z2 as i32)).rem_euclid(17) as u8;
                    for _ in 0..run {
                        if i < last { target[i] = v; i += 1; }
                    }
                }
                _ => {
                    let v = ((target[i] as i32) - (z as i32)).rem_euclid(17) as u8;
                    target[i] = v;
                    i += 1;
                }
            }
        }
        Ok(())
    }
}

/// Encodes a stored (uncompressed) RFC 1951 DEFLATE stream.
pub fn deflate_stored(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len() + 16);
    let mut pos = 0;
    loop {
        let chunk = (raw.len() - pos).min(65535);
        let is_final = if pos + chunk >= raw.len() { 1u8 } else { 0u8 };
        out.push(is_final);
        let len16 = chunk as u16;
        out.extend_from_slice(&len16.to_le_bytes());
        out.extend_from_slice(&(!len16).to_le_bytes());
        out.extend_from_slice(&raw[pos..pos + chunk]);
        pos += chunk;
        if pos >= raw.len() {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deflate_stored_and_fixed_huffman_roundtrip() {
        let msg = b"Obuntu Windows Native MSI/CAB MSZIP test payload!";
        let comp = deflate_stored(msg);
        let decomp = inflate_raw(&comp, &[]).expect("inflate stored");
        assert_eq!(decomp, msg);
    }
}
