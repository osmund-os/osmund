//! The way Android writes down a call: numbers in 4-byte steps, text in UTF-16, and objects.

const OURS: u32 = 0x7362_2a85;
const THEIRS: u32 = 0x7368_2a85;
/// Marks a call from Android's system side, which phone makers' services expect.
const SYSTEM: i32 = 0x5359_5354;
/// "Part of this Android system": the promise of its own services to each other.
const LOCAL: i32 = 0b1100;
/// "Will stay the same between versions": what services across that line must promise.
const STABLE: i32 = 0b11_1111;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Parcel {
    pub data: Vec<u8>,
    pub objects: Vec<u64>,
}

impl Parcel {
    /// The start of every call: which interface it is for.
    pub fn call(interface: &str) -> Self {
        Self::default().i32(0).i32(-1).i32(SYSTEM).text(interface)
    }
    /// The start of every good answer.
    pub fn fine() -> Self {
        Self::default().i32(0)
    }
    pub fn i32(mut self, n: i32) -> Self {
        self.data.extend(n.to_le_bytes());
        self
    }
    pub fn i64(mut self, n: i64) -> Self {
        self.data.extend(n.to_le_bytes());
        self
    }
    /// Several fields that belong together, with their size in front.
    pub fn group(self, fields: impl FnOnce(Self) -> Self) -> Self {
        let mut p = self.i32(1);
        let at = p.data.len();
        p = fields(p.i32(0));
        let size = (p.data.len() - at) as i32;
        p.data[at..at + 4].copy_from_slice(&size.to_le_bytes());
        p
    }
    pub fn flag(self, b: bool) -> Self {
        self.i32(b as i32)
    }
    pub fn text(self, s: &str) -> Self {
        let units: Vec<u16> = s.encode_utf16().collect();
        let mut p = self.i32(units.len() as i32);
        units
            .iter()
            .chain(&[0])
            .for_each(|u| p.data.extend(u.to_le_bytes()));
        p.data.resize(p.data.len().next_multiple_of(4), 0);
        p
    }
    fn object(mut self, kind: u32, value: u64) -> Self {
        self.objects.push(self.data.len() as u64);
        self.data.extend(kind.to_le_bytes());
        self.data.extend(0x100u32.to_le_bytes());
        self.data.extend(value.to_le_bytes());
        self.data.extend(value.to_le_bytes());
        self.i32(STABLE)
    }
    /// One of our own objects, by the number we know it by.
    pub fn our_object(self, id: u64) -> Self {
        self.object(OURS, id)
    }
    /// The same, for a service that is part of this Android and of no published interface.
    pub fn our_local_object(self, id: u64) -> Self {
        let mut p = self.object(OURS, id);
        let at = p.data.len() - 4;
        p.data[at..].copy_from_slice(&LOCAL.to_le_bytes());
        p
    }
    /// Somebody else's, by the handle we hold.
    pub fn their_object(self, handle: u32) -> Self {
        self.object(THEIRS, handle as u64)
    }
    pub fn no_object(self) -> Self {
        // An empty one is written in full, but does not count as an object
        let mut p = self.object(OURS, 0);
        p.objects.pop();
        let at = p.data.len() - 4;
        p.data[at..].copy_from_slice(&0i32.to_le_bytes());
        p
    }
}

/// Reads one, in the same order. None at anything unexpected.
pub struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let b = self.data.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(b)
    }
    pub fn i32(&mut self) -> Option<i32> {
        Some(i32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    pub fn flag(&mut self) -> Option<bool> {
        self.i32().map(|n| n != 0)
    }
    pub fn text(&mut self) -> Option<String> {
        let n = usize::try_from(self.i32()?).ok()?;
        let b = self.take(
            n.checked_add(1)?
                .checked_mul(2)?
                .checked_next_multiple_of(4)?,
        )?;
        let units: Vec<u16> = b.as_chunks::<2>().0[..n]
            .iter()
            .map(|u| u16::from_le_bytes(*u))
            .collect();
        String::from_utf16(&units).ok()
    }
    /// The interface a call is for.
    pub fn interface(&mut self) -> Option<String> {
        for _ in 0..3 {
            self.i32()?;
        }
        self.text()
    }
    /// The handle of somebody else's object.
    pub fn their_object(&mut self) -> Option<u32> {
        let b = self.take(28)?;
        let handle = u32::from_le_bytes(b[8..12].try_into().ok()?);
        (b[..4] == THEIRS.to_le_bytes()).then_some(handle)
    }
    /// Whether an answer is a good one, or what went wrong.
    pub fn answered(&mut self) -> crate::Result<()> {
        match self.i32() {
            Some(0) => Ok(()),
            Some(n) => Err(format!(
                "refused ({n}): {}",
                self.text().unwrap_or_default()
            )),
            None => Err("an empty answer".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_back_what_was_written() {
        for s in ["", "a", "ab", "android.hardware.power.IPower", "π"] {
            let p = Parcel::call(s).flag(true).their_object(7).i32(-3);
            assert_eq!(p.data.len() % 4, 0);
            let mut r = Reader::new(&p.data);
            assert_eq!(r.interface().as_deref(), Some(s));
            assert_eq!(
                (r.flag(), r.their_object(), r.i32(), r.i32()),
                (Some(true), Some(7), Some(-3), None)
            );
            assert_eq!(p.data[p.objects[0] as usize..][..4], THEIRS.to_le_bytes());
        }
    }

    #[test]
    fn nonsense_is_noticed() {
        for n in [-1, i32::MAX, 5] {
            assert_eq!(
                Reader::new(&Parcel::default().i32(n).data).text(),
                None,
                "{n}"
            );
        }
        assert_eq!(
            Reader::new(&Parcel::default().our_object(1).data).their_object(),
            None
        );
        assert!(Parcel::default().no_object().objects.is_empty());
        assert!(Reader::new(&[]).answered().is_err());
    }
}
