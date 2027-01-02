//! Works through 64-bit Arm code one instruction at a time, as far as the camera library's small
//! list builders need. Nothing it does reaches the computer: the code sees only this memory, and
//! every call out of the function ends up in `Outside`. An instruction not known here is an
//! error, never a guess.

use super::library::Library;

const STACK: u64 = 0x7000_0000;
const STACK_LEN: usize = 256 << 10;
const HEAP: u64 = 0x5000_0000;
const HEAP_LEN: usize = 4 << 20;
const THREAD: u64 = 0x6000_0000;
const THREAD_LEN: usize = 4096;
/// Calls to these addresses are for the outside: number `(address - TRAP) / 16`
pub const TRAP: u64 = 0x6800_0000;
const HOME: u64 = 0x6f00_0000;
const STEPS: u32 = 2_000_000;

pub enum Call<'a> {
    /// A function from another library, by name
    Import(&'a str),
    /// Another function of this library
    Inside(u64),
    /// One of our own stand-ins
    Trap(u64),
}

/// What the code's calls lead to. The answer goes in register 0.
pub trait Outside {
    fn call(&mut self, m: &mut Machine, what: &Call<'_>) -> Result<u64, String>;
}

pub struct Machine {
    image: Vec<u8>,
    stack: Vec<u8>,
    heap: Vec<u8>,
    thread: Vec<u8>,
    used: usize,
    pub x: [u64; 31],
    sp: u64,
    v: [u128; 32],
    // negative, zero, carry, overflow
    flags: [bool; 4],
    pc: u64,
}

fn ones(n: u32) -> u64 {
    if n >= 64 {
        !0
    } else {
        (1 << n) - 1
    }
}

/// A field of an instruction.
fn bits(w: u32, at: u32, len: u32) -> u32 {
    w >> at & ones(len) as u32
}

fn signed(v: u64, len: u32) -> i64 {
    (v << (64 - len)) as i64 >> (64 - len)
}

fn width(wide: bool) -> u32 {
    if wide {
        64
    } else {
        32
    }
}

/// The repeating bit patterns of the logical instructions (Arm ARM, DecodeBitMasks).
fn pattern(n: u32, turn: u32, size: u32, wide: bool) -> Option<(u64, u32)> {
    let len = 31 - (n << 6 | (!size & 0x3f)).checked_ilog2().map(|l| 31 - l)?;
    let element = 1 << len;
    let (s, r) = (size & (element - 1), turn & (element - 1));
    if len == 0 || s == element - 1 || (!wide && n == 1) {
        return None;
    }
    let one = ones(s + 1);
    let one = if r == 0 {
        one
    } else {
        (one >> r | one << (element - r)) & ones(element)
    };
    let all = (0..64 / element).fold(0, |v, i| v | one << (i * element));
    Some((all & ones(width(wide)), element))
}

impl Machine {
    pub fn new(library: &Library) -> Self {
        Self {
            image: library.image.clone(),
            stack: vec![0; STACK_LEN],
            heap: vec![0; HEAP_LEN],
            thread: vec![0; THREAD_LEN],
            used: 0,
            x: [0; 31],
            sp: 0,
            v: [0; 32],
            flags: [false; 4],
            pc: 0,
        }
    }

    fn memory(&mut self, at: u64, len: usize) -> Result<&mut [u8], String> {
        let (base, m) = match at {
            STACK.. => (STACK, &mut self.stack),
            THREAD..TRAP => (THREAD, &mut self.thread),
            HEAP..THREAD => (HEAP, &mut self.heap),
            _ => (0, &mut self.image),
        };
        let i = (at - base) as usize;
        i.checked_add(len)
            .and_then(|end| m.get_mut(i..end))
            .ok_or_else(|| format!("no memory at {at:#x}"))
    }

    pub fn load(&mut self, at: u64, len: usize) -> Result<u128, String> {
        let mut v = [0; 16];
        v[..len].copy_from_slice(self.memory(at, len)?);
        Ok(u128::from_le_bytes(v))
    }

    pub fn store(&mut self, at: u64, len: usize, v: u128) -> Result<(), String> {
        self.memory(at, len)?
            .copy_from_slice(&v.to_le_bytes()[..len]);
        Ok(())
    }

    /// Room for the code to use, zeroed.
    pub fn room(&mut self, len: usize) -> Result<u64, String> {
        let at = self.used;
        self.used = at
            .checked_add(len.max(1))
            .ok_or("too much memory")?
            .next_multiple_of(16);
        if self.used > HEAP_LEN {
            return Err("the code wants too much memory".to_owned());
        }
        self.heap[at..self.used].fill(0);
        Ok(HEAP + at as u64)
    }

    pub fn forget_rooms(&mut self) {
        self.used = 0;
    }

    fn get(&self, n: u32) -> u64 {
        self.x.get(n as usize).copied().unwrap_or(0)
    }
    fn get_sp(&self, n: u32) -> u64 {
        if n == 31 {
            self.sp
        } else {
            self.get(n)
        }
    }
    fn set(&mut self, n: u32, v: u64, wide: bool) {
        if let Some(r) = self.x.get_mut(n as usize) {
            *r = if wide { v } else { v & ones(32) };
        }
    }
    fn set_sp(&mut self, n: u32, v: u64, wide: bool) {
        if n == 31 {
            self.sp = v
        } else {
            self.set(n, v, wide)
        }
    }

    fn add(&mut self, a: u64, b: u64, less: bool, wide: bool, note: bool) -> u64 {
        let w = width(wide);
        let (a, b) = (a & ones(w), if less { !b } else { b } & ones(w));
        let full = u128::from(a) + u128::from(b) + u128::from(less);
        let v = full as u64 & ones(w);
        if note {
            let sign = |v: u64| v >> (w - 1) & 1 == 1;
            self.flags = [
                sign(v),
                v == 0,
                full >> w != 0,
                sign(a) == sign(b) && sign(v) != sign(a),
            ];
        }
        v
    }

    fn holds(&self, condition: u32) -> bool {
        let [n, z, c, v] = self.flags;
        let yes = match condition >> 1 {
            0 => z,
            1 => c,
            2 => n,
            3 => v,
            4 => c && !z,
            5 => n == v,
            6 => n == v && !z,
            _ => return true,
        };
        yes != (condition & 1 == 1)
    }

    fn shifted(&self, w: u32, wide: bool) -> u64 {
        let (v, by) = (self.get(bits(w, 16, 5)) & ones(width(wide)), bits(w, 10, 6));
        let v = match bits(w, 22, 2) {
            0 => v << by,
            1 => v >> by,
            2 => (signed(v, width(wide)) >> by) as u64,
            _ => v >> by | v << ((width(wide) - by) % 64),
        };
        v & ones(width(wide))
    }

    fn extended(&self, w: u32, by: u32) -> u64 {
        let (v, how) = (self.get(bits(w, 16, 5)), bits(w, 13, 3));
        let len = 8 << (how & 3);
        (if how & 4 == 0 {
            v & ones(len)
        } else {
            signed(v, len) as u64
        }) << by
    }

    /// Works through a function. Fails on anything unexpected.
    pub fn run(
        &mut self,
        library: &Library,
        start: u64,
        out: &mut dyn Outside,
    ) -> Result<(), String> {
        self.sp = STACK + STACK_LEN as u64 - 4096;
        self.x[30] = HOME;
        self.pc = start;
        for _ in 0..STEPS {
            if self.pc == HOME {
                return Ok(());
            }
            if !library.code.contains(&self.pc) || !self.pc.is_multiple_of(4) {
                return Err(format!("the code went astray to {:#x}", self.pc));
            }
            let (at, w) = (self.pc, library.word(self.pc));
            self.pc += 4;
            self.step(library, at, w, out)
                .map_err(|e| format!("{e} (at {at:#x}, instruction {w:#010x})"))?;
        }
        Err("the code doesn't end".to_owned())
    }

    fn call(&mut self, library: &Library, to: u64, out: &mut dyn Outside) -> Result<(), String> {
        let name = library.imports.get(&to);
        let what = match name {
            Some(n) => Call::Import(n),
            None if (TRAP..HOME).contains(&to) => Call::Trap((to - TRAP) / 16),
            None if library.code.contains(&to) => Call::Inside(to),
            None => return Err(format!("a call to nowhere ({to:#x})")),
        };
        self.x[0] = out.call(self, &what)?;
        Ok(())
    }

    fn step(
        &mut self,
        library: &Library,
        at: u64,
        w: u32,
        out: &mut dyn Outside,
    ) -> Result<(), String> {
        let wide = w >> 31 == 1;
        let (rd, rn) = (bits(w, 0, 5), bits(w, 5, 5));
        let jump = |len: u32, from: u32| {
            at.wrapping_add_signed(signed(bits(w, from, len).into(), len) * 4)
        };

        // Hints: nop, and the markers that guard jumps and returns
        if w & 0xffff_f01f == 0xd503_201f {
            return Ok(());
        }
        // b, bl
        if w & 0x7c00_0000 == 0x1400_0000 {
            let to = jump(26, 0);
            if wide {
                return self.call(library, to, out);
            }
            self.pc = to;
            // A jump out of the function at its end is a call whose answer is ours
            if library.imports.contains_key(&to) {
                self.call(library, to, out)?;
                self.pc = self.x[30];
            }
            return Ok(());
        }
        // b.condition
        if w & 0xff00_0010 == 0x5400_0000 {
            if self.holds(bits(w, 0, 4)) {
                self.pc = jump(19, 5);
            }
            return Ok(());
        }
        // cbz, cbnz
        if w & 0x7e00_0000 == 0x3400_0000 {
            if (self.get(rd) & ones(width(wide)) == 0) != (bits(w, 24, 1) == 1) {
                self.pc = jump(19, 5);
            }
            return Ok(());
        }
        // tbz, tbnz
        if w & 0x7e00_0000 == 0x3600_0000 {
            if self.get(rd) >> (bits(w, 31, 1) << 5 | bits(w, 19, 5)) & 1
                == u64::from(bits(w, 24, 1))
            {
                self.pc = jump(14, 5);
            }
            return Ok(());
        }
        // br, blr, ret
        match w & 0xffff_fc1f {
            0xd61f_0000 | 0xd65f_0000 => {
                self.pc = self.get(rn);
                return Ok(());
            }
            0xd63f_0000 => return self.call(library, self.get(rn), out),
            _ => {}
        }
        // mrs: only the thread's own memory
        if w & 0xffff_ffe0 == 0xd53b_d040 {
            self.set(rd, THREAD + 1024, true);
            return Ok(());
        }
        // adr, adrp
        if w & 0x1f00_0000 == 0x1000_0000 {
            let v = signed((bits(w, 5, 19) << 2 | bits(w, 29, 2)).into(), 21);
            let v = if wide {
                (at & !0xfff).wrapping_add_signed(v << 12)
            } else {
                at.wrapping_add_signed(v)
            };
            self.set(rd, v, true);
            return Ok(());
        }
        let (less, note) = (bits(w, 30, 1) == 1, bits(w, 29, 1) == 1);
        match w & 0x1f80_0000 {
            // add, sub with a number
            0x1100_0000 => {
                let b = u64::from(bits(w, 10, 12)) << (12 * bits(w, 22, 1));
                let v = self.add(self.get_sp(rn), b, less, wide, note);
                if note {
                    self.set(rd, v, wide)
                } else {
                    self.set_sp(rd, v, wide)
                }
                return Ok(());
            }
            // and, orr, eor, ands with a pattern
            0x1200_0000 => {
                let (m, _) = pattern(bits(w, 22, 1), bits(w, 16, 6), bits(w, 10, 6), wide)
                    .ok_or("a pattern that isn't one")?;
                return self.logic(w, m, wide, true);
            }
            // movn, movz, movk
            0x1280_0000 => {
                let by = 16 * bits(w, 21, 2);
                let v = u64::from(bits(w, 5, 16)) << by;
                let v = match bits(w, 29, 2) {
                    0 => !v,
                    2 => v,
                    3 => self.get(rd) & !(0xffff << by) | v,
                    _ => return Err("an unknown instruction".to_owned()),
                };
                self.set(rd, v, wide);
                return Ok(());
            }
            // sbfm, bfm, ubfm: every shift by a number, and the extensions
            0x1300_0000 => {
                let (r, s, len) = (bits(w, 16, 6), bits(w, 10, 6), width(wide));
                let from = self.get(rn) & ones(len);
                let (field, size, up) = if s >= r {
                    (from >> r, s - r + 1, 0)
                } else {
                    (from, s + 1, len - r)
                };
                let v = match bits(w, 29, 2) {
                    0 => (signed(field & ones(size), size) as u64) << up,
                    1 => self.get(rd) & !(ones(size) << up) | (field & ones(size)) << up,
                    2 => (field & ones(size)) << up,
                    _ => return Err("an unknown instruction".to_owned()),
                };
                self.set(rd, v, wide);
                return Ok(());
            }
            _ => {}
        }
        // and, orr, eor, ands and their opposites, with a register
        if w & 0x1f00_0000 == 0x0a00_0000 {
            let m = self.shifted(w, wide);
            return self.logic(w, if bits(w, 21, 1) == 1 { !m } else { m }, wide, false);
        }
        // add, sub with a register
        if w & 0x1f00_0000 == 0x0b00_0000 {
            if bits(w, 21, 1) == 0 {
                let v = self.add(self.get(rn), self.shifted(w, wide), less, wide, note);
                self.set(rd, v, wide);
            } else {
                let v = self.add(
                    self.get_sp(rn),
                    self.extended(w, bits(w, 10, 3)),
                    less,
                    wide,
                    note,
                );
                if note {
                    self.set(rd, v, wide)
                } else {
                    self.set_sp(rd, v, wide)
                }
            }
            return Ok(());
        }
        // csel, csinc, csinv, csneg
        if w & 0x3fe0_0800 == 0x1a80_0000 {
            let other = self.get(bits(w, 16, 5));
            let v = match (self.holds(bits(w, 12, 4)), less, bits(w, 10, 1) == 1) {
                (true, _, _) => self.get(rn),
                (false, false, false) => other,
                (false, false, true) => other.wrapping_add(1),
                (false, true, false) => !other,
                (false, true, true) => other.wrapping_neg(),
            };
            self.set(rd, v, wide);
            return Ok(());
        }
        // madd, msub and their widening forms (mul, smull, umull)
        if w & 0x7f00_0000 == 0x1b00_0000 {
            let (a, b, c) = (
                self.get(rn),
                self.get(bits(w, 16, 5)),
                self.get(bits(w, 10, 5)),
            );
            let product = match bits(w, 21, 3) {
                0 => a.wrapping_mul(b),
                1 => signed(a, 32).wrapping_mul(signed(b, 32)) as u64,
                5 => (a & ones(32)) * (b & ones(32)),
                _ => return Err("an unknown instruction".to_owned()),
            };
            self.set(
                rd,
                if bits(w, 15, 1) == 1 {
                    c.wrapping_sub(product)
                } else {
                    c.wrapping_add(product)
                },
                wide,
            );
            return Ok(());
        }
        if w & 0x0a00_0000 == 0x0800_0000 {
            return self.transfer(w);
        }
        self.vector(w)
    }

    fn logic(&mut self, w: u32, m: u64, wide: bool, number: bool) -> Result<(), String> {
        let a = self.get(bits(w, 5, 5));
        let v = match bits(w, 29, 2) {
            1 => a | m,
            2 => a ^ m,
            _ => a & m,
        } & ones(width(wide));
        let rd = bits(w, 0, 5);
        if bits(w, 29, 2) == 3 {
            self.flags = [v >> (width(wide) - 1) == 1, v == 0, false, false];
            self.set(rd, v, wide);
        } else if number {
            self.set_sp(rd, v, wide);
        } else {
            self.set(rd, v, wide);
        }
        Ok(())
    }

    /// Loads and stores.
    fn transfer(&mut self, w: u32) -> Result<(), String> {
        let (rt, rn, vector) = (bits(w, 0, 5), bits(w, 5, 5), bits(w, 26, 1) == 1);
        let base = self.get_sp(rn);
        let unknown = || Err("an unknown load or store".to_owned());

        // Two registers at once
        if w & 0x3a00_0000 == 0x2800_0000 {
            let (kind, load) = (bits(w, 30, 2), bits(w, 22, 1) == 1);
            let len = match (vector, kind) {
                (true, 0..=2) => 4usize << kind,
                (false, 0) => 4,
                (false, 2) => 8,
                _ => return unknown(),
            };
            let by = signed(bits(w, 15, 7).into(), 7) * len as i64;
            let (at, after) = match bits(w, 23, 2) {
                1 => (base, Some(base.wrapping_add_signed(by))),
                3 => (
                    base.wrapping_add_signed(by),
                    Some(base.wrapping_add_signed(by)),
                ),
                _ => (base.wrapping_add_signed(by), None),
            };
            for (i, r) in [rt, bits(w, 10, 5)].into_iter().enumerate() {
                self.one(
                    at.wrapping_add((i * len) as u64),
                    len,
                    r,
                    vector,
                    load,
                    None,
                )?;
            }
            if let Some(a) = after {
                self.set_sp(rn, a, true);
            }
            return Ok(());
        }
        // ldapr: a plain load here, where there is only one thread
        if w & 0x3fff_fc00 == 0x38bf_c000 {
            return self.one(base, 1 << bits(w, 30, 2), rt, false, true, None);
        }
        if w & 0x3a00_0000 != 0x3800_0000 {
            return unknown();
        }
        let (size, op) = (bits(w, 30, 2), bits(w, 22, 2));
        let (scale, load, sign) = if vector {
            (size | (op & 2) << 1, op & 1 == 1, None)
        } else {
            // 2 and 3: sign-extending loads, to 64 and to 32 bits
            (size, op != 0, (op >= 2).then_some(op == 2))
        };
        if scale > 4 || (size == 3 && sign.is_some()) {
            return unknown();
        }
        let len = 1usize << scale;
        let short = signed(bits(w, 12, 9).into(), 9);
        let (at, after) = if bits(w, 24, 1) == 1 {
            (base.wrapping_add(u64::from(bits(w, 10, 12)) << scale), None)
        } else {
            match (bits(w, 21, 1), bits(w, 10, 2)) {
                (0, 0) => (base.wrapping_add_signed(short), None),
                (0, 1) => (base, Some(base.wrapping_add_signed(short))),
                (0, 3) => (
                    base.wrapping_add_signed(short),
                    Some(base.wrapping_add_signed(short)),
                ),
                (1, 2) => (
                    base.wrapping_add(self.extended(w, scale * bits(w, 12, 1))),
                    None,
                ),
                _ => return unknown(),
            }
        };
        self.one(at, len, rt, vector, load, sign)?;
        if let Some(a) = after {
            self.set_sp(rn, a, true);
        }
        Ok(())
    }

    fn one(
        &mut self,
        at: u64,
        len: usize,
        r: u32,
        vector: bool,
        load: bool,
        sign: Option<bool>,
    ) -> Result<(), String> {
        if !load {
            let v = if vector {
                self.v[r as usize]
            } else {
                self.get(r).into()
            };
            return self.store(at, len, v);
        }
        let v = self.load(at, len)?;
        if vector {
            self.v[r as usize] = v;
        } else if let Some(wide) = sign {
            self.set(r, signed(v as u64, len as u32 * 8) as u64, wide);
        } else {
            self.set(r, v as u64, true);
        }
        Ok(())
    }

    /// The few vector instructions the builders use.
    fn vector(&mut self, w: u32) -> Result<(), String> {
        let (rd, rn, rm) = (
            bits(w, 0, 5) as usize,
            bits(w, 5, 5) as usize,
            bits(w, 16, 5) as usize,
        );
        let whole = bits(w, 30, 1) == 1;
        let half = |v: u128| if whole { v } else { v & u128::from(u64::MAX) };
        // movi with 64-bit lanes: each bit of the number fills a byte
        if w & 0xbff8_fc00 == 0x2f00_e400 {
            let number = bits(w, 16, 3) << 5 | bits(w, 5, 5);
            let lane = (0..8)
                .filter(|i| number >> i & 1 == 1)
                .fold(0u128, |v, i| v | 0xff << (8 * i));
            self.v[rd] = half(lane | lane << 64);
            return Ok(());
        }
        // movi with 32-bit lanes and a byte shift (0, 8, 16 or 24)
        if w & 0xbff8_9c00 == 0x0f00_0400 {
            let number = u64::from(bits(w, 16, 3) << 5 | bits(w, 5, 5));
            let lane = number << (bits(w, 13, 2) * 8);
            let pair = u128::from(lane | lane << 32);
            self.v[rd] = half(pair | pair << 64);
            return Ok(());
        }
        let lane = bits(w, 16, 5).trailing_zeros();
        let lanes = |v: u128, size: u32, f: &dyn Fn(u64) -> u64| {
            (0..128 / size).fold(0u128, |all, i| {
                let one = (v >> (i * size)) as u64 & ones(size);
                all | u128::from(f(one) & ones(size)) << (i * size)
            })
        };
        // dup: one register in every lane
        if w & 0xbfe0_fc00 == 0x0e00_0c00 && lane < 4 {
            let v = self.get(rn as u32);
            self.v[rd] = half(lanes(0, 8 << lane, &|_| v));
            return Ok(());
        }
        // shl
        if w & 0xbf80_fc00 == 0x0f00_5400 && bits(w, 19, 4) != 0 {
            let size = 8 << bits(w, 19, 4).ilog2();
            let by = bits(w, 16, 7) - size;
            self.v[rd] = half(lanes(self.v[rn], size, &|v| v << by));
            return Ok(());
        }
        // ushll: lanes to twice their size
        if w & 0xbf80_fc00 == 0x2f00_a400 && bits(w, 19, 4) != 0 {
            let size = 8 << bits(w, 19, 4).ilog2();
            let by = bits(w, 16, 7) - size;
            let from = if whole { self.v[rn] >> 64 } else { self.v[rn] };
            self.v[rd] = (0..64 / size).fold(0u128, |all, i| {
                let one = (from >> (i * size)) as u64 & ones(size);
                all | u128::from(one << by) << (2 * i * size)
            });
            return Ok(());
        }
        // cmlt with zero: all ones where negative
        if w & 0xbf3f_fc00 == 0x0e20_a800 {
            let size = 8 << bits(w, 22, 2);
            self.v[rd] = half(lanes(self.v[rn], size, &|v| {
                if v >> (size - 1) == 1 {
                    !0
                } else {
                    0
                }
            }));
            return Ok(());
        }
        // bsl
        if w & 0xbfe0_fc00 == 0x2e60_1c00 {
            let choose = self.v[rd];
            self.v[rd] = half(self.v[rn] & choose | self.v[rm] & !choose);
            return Ok(());
        }
        Err("an instruction this program doesn't know".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Nothing;
    impl Outside for Nothing {
        fn call(&mut self, m: &mut Machine, what: &Call<'_>) -> Result<u64, String> {
            match what {
                Call::Trap(n) => Ok(n + m.x[0]),
                _ => Err("no".to_owned()),
            }
        }
    }

    /// Runs a few instructions, then `ret`. What they should give is worked out by hand from the
    /// Arm architecture manual, and each word was read back with a disassembler.
    fn after(words: &[u32], x: &[(usize, u64)]) -> Result<Machine, String> {
        let image: Vec<u8> = words
            .iter()
            .chain(&[0xd65f_03c0])
            .flat_map(|w| w.to_le_bytes())
            .collect();
        let library = Library {
            code: 0..image.len() as u64,
            image,
            imports: std::collections::HashMap::new(),
        };
        let mut m = Machine::new(&library);
        x.iter().for_each(|&(r, v)| m.x[r] = v);
        m.run(&library, 0, &mut Nothing)?;
        Ok(m)
    }

    #[test]
    fn arithmetic() {
        // mov w8,#0xde83; movk w8,#0x431b,lsl#16; smull x8,w22,w8; asr x8,x8,#50; add w25,w8,w8,lsr#31
        let million = [
            0x529b_d068,
            0x72a8_6368,
            0x9b28_7ec8,
            0x9372_fd08,
            0x0b48_7d19,
        ];
        assert_eq!(after(&million, &[(22, 1_548_288_000)]).unwrap().x[25], 1548);
        // sub w9,w25,#0x5dc; cmp w9,#0x1f4; mov w8,#0x300; csel x9,x8,xzr,lo
        let choose = [0x5117_7329, 0x7107_d13f, 0x5280_6008, 0x9a9f_3109];
        for (rate, want) in [(1499, 0), (1500, 0x300), (1999, 0x300), (2000, 0)] {
            assert_eq!(after(&choose, &[(25, rate)]).unwrap().x[9], want, "{rate}");
        }
        // and w12,w13,#0xfffffffe; and x1,x8,#0xfffffffffffffffe; ubfiz x8,x8,#8,#32
        let m = after(
            &[0x121f_79ac, 0x927f_f901, 0xd378_7d08],
            &[(13, 0x1_0000_0007), (8, 0xff_ffff_ffff)],
        )
        .unwrap();
        assert_eq!(
            (m.x[12], m.x[1], m.x[8]),
            (6, 0xff_ffff_fffe, 0xff_ffff_ff00)
        );
        // movi v11.2s, #0x1; movi v12.4s, #0xab, lsl #8
        let m = after(&[0x0f00_042b, 0x4f05_256c], &[]).unwrap();
        assert_eq!(m.v[11], 0x0000_0001_0000_0001);
        assert_eq!(m.v[12], 0x0000_ab00_0000_ab00_0000_ab00_0000_ab00);
    }

    #[test]
    fn memory_and_calls() {
        // str x0,[sp,#-16]!; ldr w1,[sp],#8; ldrsw x2,[sp,#-8]; stp x0,x1,[sp]; ldp x3,x4,[sp]
        let m = after(
            &[
                0xf81f_0fe0,
                0xb840_87e1,
                0xb89f_83e2,
                0xa900_07e0,
                0xa940_13e3,
            ],
            &[(0, 0x1_8000_0001)],
        )
        .unwrap();
        assert_eq!((m.x[1], m.x[2]), (0x8000_0001, 0xffff_ffff_8000_0001));
        assert_eq!((m.x[3], m.x[4]), (0x1_8000_0001, 0x8000_0001));
        // mov x19,x30; blr x9; mov x30,x19
        let m = after(
            &[0xaa1e_03f3, 0xd63f_0120, 0xaa13_03fe],
            &[(0, 5), (9, TRAP + 32)],
        )
        .unwrap();
        assert_eq!(m.x[0], 7);
    }

    #[test]
    fn it_stops_rather_than_guess() {
        assert!(after(&[0x1e61_2800], &[]).is_err(), "fadd d0, d0, d1");
        assert!(
            after(&[0xf940_0001], &[(0, 0x9999_9999_9999)]).is_err(),
            "memory that isn't there"
        );
        assert!(
            after(&[0x1400_0000], &[])
                .err()
                .unwrap()
                .contains("doesn't end"),
            "a loop on itself"
        );
        assert!(
            after(&[0xd61f_0000], &[(0, 0x40_0000)]).is_err(),
            "a jump out"
        );
    }
}
