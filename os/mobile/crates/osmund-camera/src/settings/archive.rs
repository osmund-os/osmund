//! Zip files: the list of what is in one, and unpacking (RFC 1951). Written for factory images,
//! so it reads zips inside zips without copying them out, and checks every byte it unpacks.

use std::fs::File;
use std::io::Write;
use std::os::unix::fs::FileExt;
use std::sync::Arc;

#[derive(Clone)]
enum From {
    File(Arc<File>),
    Memory(Arc<Vec<u8>>),
}

/// A stretch of a file, or of memory.
#[derive(Clone)]
pub struct Window {
    from: From,
    at: u64,
    len: u64,
}

impl Window {
    pub fn whole(file: File) -> std::io::Result<Self> {
        let len = file.metadata()?.len();
        Ok(Self {
            from: From::File(Arc::new(file)),
            at: 0,
            len,
        })
    }

    pub fn memory(bytes: Arc<Vec<u8>>) -> Self {
        let len = bytes.len() as u64;
        Self {
            from: From::Memory(bytes),
            at: 0,
            len,
        }
    }

    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn part(&self, at: u64, len: u64) -> Result<Self, String> {
        if at.checked_add(len).is_none_or(|end| end > self.len) {
            return Err("the file is cut short".to_owned());
        }
        Ok(Self {
            from: self.from.clone(),
            at: self.at + at,
            len,
        })
    }

    pub fn read(&self, at: u64, len: usize) -> Result<Vec<u8>, String> {
        let part = self.part(at, len as u64)?;
        let mut out = vec![0; len];
        match &self.from {
            From::File(f) => f
                .read_exact_at(&mut out, part.at)
                .map_err(|e| e.to_string())?,
            From::Memory(m) => out.copy_from_slice(&m[part.at as usize..part.at as usize + len]),
        }
        Ok(out)
    }
}

/// Little-endian numbers in a slice; None past its end.
pub fn number<const N: usize>(b: &[u8], at: usize) -> Option<u64> {
    let mut v = [0; 8];
    v[..N].copy_from_slice(b.get(at..at.checked_add(N)?)?);
    Some(u64::from_le_bytes(v))
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub size: u64,
    packed: u64,
    method: u64,
    crc: u32,
    header: u64,
}

pub fn entries(w: &Window) -> Result<Vec<Entry>, String> {
    let bad = "the zip's list is damaged";
    // The end record: the last 22 bytes, unless a comment follows
    let tail_len = w.len().min(22 + 65_535);
    let tail = w.read(w.len() - tail_len, tail_len as usize)?;
    let end = (0..=tail.len().saturating_sub(22))
        .rev()
        .find(|&i| tail[i..].starts_with(b"PK\x05\x06"))
        .ok_or(bad)?;
    let get = |at| number::<4>(&tail, end + at).ok_or(bad);
    let (len, at) = (get(12)?, get(16)?);
    if at == 0xffff_ffff || len > 64 << 20 {
        return Err("this zip is bigger than this program reads".to_owned());
    }
    let list = w.read(at, len as usize)?;
    let mut out = Vec::new();
    let mut i = 0;
    while i < list.len() {
        if !list[i..].starts_with(b"PK\x01\x02") {
            return Err(bad.to_owned());
        }
        let two = |at| number::<2>(&list, i + at).ok_or(bad);
        let four = |at| number::<4>(&list, i + at).ok_or(bad);
        let name_len = two(28)? as usize;
        let name = list.get(i + 46..i + 46 + name_len).ok_or(bad)?;
        out.push(Entry {
            name: String::from_utf8_lossy(name).into_owned(),
            size: four(24)?,
            packed: four(20)?,
            method: two(10)?,
            crc: four(16)? as u32,
            header: four(42)?,
        });
        i += 46 + name_len + two(30)? as usize + two(32)? as usize;
    }
    Ok(out)
}

fn body(w: &Window, e: &Entry) -> Result<Window, String> {
    let head = w.read(e.header, 30)?;
    if !head.starts_with(b"PK\x03\x04") {
        return Err(format!("{} is damaged", e.name));
    }
    let skip = 30 + number::<2>(&head, 26).unwrap_or(0) + number::<2>(&head, 28).unwrap_or(0);
    w.part(e.header + skip, e.packed)
}

/// An entry that was put in without packing, where it lies.
pub fn stored(w: &Window, e: &Entry) -> Result<Window, String> {
    if e.method != 0 || e.size != e.packed {
        return Err(format!(
            "{} is packed in a way this program doesn't expect",
            e.name
        ));
    }
    body(w, e)
}

/// Unpacks an entry and checks it against the zip's own checksum.
pub fn unpack(w: &Window, e: &Entry, out: &mut dyn Write) -> Result<(), String> {
    let body = body(w, e)?;
    let mut sum = Sum {
        out,
        crc: !0,
        size: 0,
        table: crc_table(),
    };
    match e.method {
        0 => {
            let mut at = 0;
            while at < body.len() {
                let n = (body.len() - at).min(1 << 20) as usize;
                sum.write(&body.read(at, n)?)?;
                at += n as u64;
            }
        }
        8 => Inflate::new(&body).run(&mut sum)?,
        m => return Err(format!("{} is packed in an unknown way ({m})", e.name)),
    }
    if !sum.crc != e.crc || sum.size != e.size {
        return Err(format!("{} is damaged: download the image again", e.name));
    }
    Ok(())
}

struct Sum<'a> {
    out: &'a mut dyn Write,
    crc: u32,
    size: u64,
    table: Box<[[u32; 256]; 8]>,
}

fn crc_table() -> Box<[[u32; 256]; 8]> {
    let mut t = Box::new([[0u32; 256]; 8]);
    for (i, v) in t[0].iter_mut().enumerate() {
        *v = (0..8).fold(i as u32, |c, _| {
            if c & 1 == 1 {
                c >> 1 ^ 0xedb8_8320
            } else {
                c >> 1
            }
        });
    }
    for k in 1..8 {
        for i in 0..256 {
            let c = t[k - 1][i];
            t[k][i] = c >> 8 ^ t[0][(c & 255) as usize];
        }
    }
    t
}

impl Sum<'_> {
    fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        let t = &self.table;
        let (eights, rest) = bytes.as_chunks::<8>();
        for b in eights {
            let v = u64::from_le_bytes(*b) ^ u64::from(self.crc);
            self.crc = (0..8).fold(0, |c, i| c ^ t[7 - i][(v >> (8 * i) & 255) as usize]);
        }
        for &b in rest {
            self.crc = self.crc >> 8 ^ t[0][((self.crc ^ u32::from(b)) & 255) as usize];
        }
        self.size += bytes.len() as u64;
        self.out
            .write_all(bytes)
            .map_err(|e| format!("can't write: {e}"))
    }
}

/// Codes of up to 15 bits, looked up 15 at a time: symbol and length.
struct Codes(Vec<(u16, u8)>);

const LONGEST: usize = 15;

impl Codes {
    fn new(lengths: &[u8]) -> Result<Self, String> {
        let mut count = [0u32; LONGEST + 1];
        lengths.iter().for_each(|&l| count[usize::from(l)] += 1);
        count[0] = 0;
        let mut next = [0u32; LONGEST + 2];
        let mut room = 1i64;
        for l in 1..=LONGEST {
            next[l + 1] = (next[l] + count[l]) << 1;
            room = room * 2 - i64::from(count[l]);
            if room < 0 {
                return Err("damaged code lengths".to_owned());
            }
        }
        let mut table = vec![(0, 0); 1 << LONGEST];
        for (symbol, &l) in lengths.iter().enumerate().filter(|x| *x.1 > 0) {
            let l = usize::from(l);
            let code = next[l];
            next[l] += 1;
            // The stream has codes first bit first
            let first = (code.reverse_bits() >> (32 - l)) as usize;
            for slot in table[first..].iter_mut().step_by(1 << l) {
                *slot = (symbol as u16, l as u8);
            }
        }
        Ok(Self(table))
    }
}

const FAR: usize = 32 * 1024;

struct Inflate<'a> {
    from: &'a Window,
    at: u64,
    buffer: Vec<u8>,
    used: usize,
    bits: u64,
    held: u32,
    /// Everything not yet passed on, after the last 32 KB that was
    out: Vec<u8>,
    passed: usize,
}

impl<'a> Inflate<'a> {
    fn new(from: &'a Window) -> Self {
        Self {
            from,
            at: 0,
            buffer: Vec::new(),
            used: 0,
            bits: 0,
            held: 0,
            out: Vec::new(),
            passed: 0,
        }
    }

    fn fill(&mut self) -> Result<(), String> {
        while self.held <= 56 {
            if self.used == self.buffer.len() {
                let n = (self.from.len() - self.at).min(1 << 20) as usize;
                if n == 0 {
                    // Zeros past the end; `take` notices when they are really used
                    return Ok(());
                }
                self.buffer = self.from.read(self.at, n)?;
                self.at += n as u64;
                self.used = 0;
            }
            self.bits |= u64::from(self.buffer[self.used]) << self.held;
            self.used += 1;
            self.held += 8;
        }
        Ok(())
    }

    fn drop_bits(&mut self, n: u32) -> Result<(), String> {
        if n > self.held {
            return Err("the packed data ends too early".to_owned());
        }
        self.bits >>= n;
        self.held -= n;
        Ok(())
    }

    fn take(&mut self, n: u32) -> Result<usize, String> {
        if self.held < n {
            self.fill()?;
        }
        let v = self.bits & ((1 << n) - 1);
        self.drop_bits(n)?;
        Ok(v as usize)
    }

    fn symbol(&mut self, codes: &Codes) -> Result<usize, String> {
        if self.held < LONGEST as u32 {
            self.fill()?;
        }
        let (symbol, len) = codes.0[self.bits as usize & ((1 << LONGEST) - 1)];
        if len == 0 {
            return Err("damaged packed data".to_owned());
        }
        self.drop_bits(len.into())?;
        Ok(symbol.into())
    }

    fn pass_on(&mut self, sum: &mut Sum<'_>, all: bool) -> Result<(), String> {
        if !all && self.out.len() < 1 << 20 {
            return Ok(());
        }
        sum.write(&self.out[self.passed..])?;
        let keep = self.out.len().min(FAR);
        self.out.drain(..self.out.len() - keep);
        self.passed = self.out.len();
        Ok(())
    }

    fn run(&mut self, sum: &mut Sum<'_>) -> Result<(), String> {
        loop {
            let last = self.take(1)? == 1;
            match self.take(2)? {
                0 => {
                    let odd = self.held % 8;
                    self.drop_bits(odd)?;
                    let (len, not) = (self.take(16)?, self.take(16)?);
                    if len != !not & 0xffff {
                        return Err("damaged packed data".to_owned());
                    }
                    for _ in 0..len {
                        let b = self.take(8)? as u8;
                        self.out.push(b);
                    }
                    self.pass_on(sum, false)?;
                }
                1 => {
                    let lengths: Vec<u8> = (0..288)
                        .map(|i| match i {
                            144..=255 => 9,
                            256..=279 => 7,
                            _ => 8,
                        })
                        .collect();
                    self.block(&Codes::new(&lengths)?, &Codes::new(&[5; 30])?, sum)?;
                }
                2 => {
                    let (literals, distances) = self.tables()?;
                    self.block(&literals, &distances, sum)?;
                }
                _ => return Err("damaged packed data".to_owned()),
            }
            if last {
                return self.pass_on(sum, true);
            }
        }
    }

    fn tables(&mut self) -> Result<(Codes, Codes), String> {
        const ORDER: [usize; 19] = [
            16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
        ];
        let (literals, distances, count) =
            (self.take(5)? + 257, self.take(5)? + 1, self.take(4)? + 4);
        let mut small = [0u8; 19];
        for &i in &ORDER[..count] {
            small[i] = self.take(3)? as u8;
        }
        let small = Codes::new(&small)?;
        let mut lengths = Vec::with_capacity(literals + distances);
        while lengths.len() < literals + distances {
            let (value, times) = match self.symbol(&small)? {
                16 => (
                    *lengths.last().ok_or("damaged code lengths")?,
                    self.take(2)? + 3,
                ),
                17 => (0, self.take(3)? + 3),
                18 => (0, self.take(7)? + 11),
                l => (l as u8, 1),
            };
            lengths.extend(std::iter::repeat_n(value, times));
        }
        if lengths.len() != literals + distances {
            return Err("damaged code lengths".to_owned());
        }
        Ok((
            Codes::new(&lengths[..literals])?,
            Codes::new(&lengths[literals..])?,
        ))
    }

    fn block(
        &mut self,
        literals: &Codes,
        distances: &Codes,
        sum: &mut Sum<'_>,
    ) -> Result<(), String> {
        loop {
            let s = self.symbol(literals)?;
            if s < 256 {
                self.out.push(s as u8);
            } else if s == 256 {
                return self.pass_on(sum, false);
            } else {
                // RFC 1951, 3.2.5: each code covers a range that grows by powers of two
                let len = match s - 257 {
                    c @ 0..=7 => c + 3,
                    c @ 8..=27 => {
                        let extra = (c - 4) / 4;
                        ((4 + c % 4) << extra) + 3 + self.take(extra as u32)?
                    }
                    28 => 258,
                    _ => return Err("damaged packed data".to_owned()),
                };
                let back = match self.symbol(distances)? {
                    c @ 0..=3 => c + 1,
                    c @ 4..=29 => {
                        let extra = c / 2 - 1;
                        ((2 + c % 2) << extra) + 1 + self.take(extra as u32)?
                    }
                    _ => return Err("damaged packed data".to_owned()),
                };
                let from = self
                    .out
                    .len()
                    .checked_sub(back)
                    .ok_or("damaged packed data")?;
                if back >= len {
                    self.out.extend_from_within(from..from + len);
                } else {
                    for i in 0..len {
                        let b = self.out[from + i];
                        self.out.push(b);
                    }
                }
                self.pass_on(sum, false)?;
            }
        }
    }
}
