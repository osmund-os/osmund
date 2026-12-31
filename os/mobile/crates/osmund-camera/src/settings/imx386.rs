//! The IMX386's settings: its start-up list and one list for each picture size, in the file layout
//! the kernel's imx386 driver documents at its top.

use super::a64::{Call, Machine, Outside};
use super::library::{move_number, Library, LANDING, RETURN, SIGN_RETURN};
use std::collections::HashMap;

const SENSOR: u16 = 0x0386;
/// The clock the phone feeds it, in Hz
const CLOCK: u64 = 24_576_000;
/// How far from the sensor's own functions its lists are built
const NEAR: u64 = 128 << 10;

// Registers every camera of this kind has (MIPI CCS)
const STREAMING: u16 = 0x0100;
const CLOCK_IN: u16 = 0x0136;
const WIDTH: u16 = 0x034c;

type List = Vec<(u16, u8)>;

/// Gives the builders memory and notes how much each piece is. Every other call is left out: the
/// lists are finished before the code starts handing them round.
#[derive(Default)]
struct Notes {
    rooms: Vec<(u64, usize)>,
}

impl Outside for Notes {
    fn call(&mut self, m: &mut Machine, what: &Call<'_>) -> Result<u64, String> {
        match what {
            Call::Import("_Znwm") => {
                let len = m.x[0] as usize;
                let at = m.room(len)?;
                self.rooms.push((at, len));
                Ok(at)
            }
            // "Has this been built yet?" No: build it now
            Call::Import("__cxa_guard_acquire") => Ok(1),
            _ => Ok(0),
        }
    }
}

/// The register lists a builder makes: memory full of pairs of a register and a value, 8 bytes each.
fn lists(library: &Library, m: &mut Machine, builder: u64) -> Result<Vec<List>, String> {
    m.forget_rooms();
    let mut notes = Notes::default();
    m.run(library, builder, &mut notes)?;
    let mut out = Vec::new();
    for (at, len) in notes.rooms {
        if len < 16 * 16 || len % 16 != 0 {
            continue;
        }
        let mut list = List::new();
        for i in (0..len as u64).step_by(16) {
            let pair = m.load(at + i, 16)?;
            let (register, value) = (pair as u64, (pair >> 64) as u64);
            let (Ok(register), Ok(value)) = (u16::try_from(register), u8::try_from(value)) else {
                break;
            };
            list.push((register, value));
        }
        if list.len() == len / 16 {
            out.push(list);
        }
    }
    Ok(out)
}

struct Mode {
    width: u16,
    height: u16,
    line: u16,
    frame: u16,
    pixels: u32,
    link: u32,
    binned: u8,
    list: List,
}

fn mode(list: List) -> Option<Mode> {
    let values: HashMap<u16, u8> = list.iter().copied().collect();
    let one = |r: u16| values.get(&r).map(|&v| u64::from(v)).filter(|&v| v > 0);
    let two = |r: u16| {
        let v = u16::from(*values.get(&r)?) << 8 | u16::from(*values.get(&(r + 1))?);
        Some(v).filter(|&v| v > 0)
    };
    // The two clock makers inside: one paces the pixels, four at a time, the other the wires
    let pixels = CLOCK * u64::from(two(0x0306)?) / one(0x0305)? / (one(0x0301)? * one(0x0303)?) * 4;
    let wire = CLOCK * u64::from(two(0x030e)?) / one(0x030d)? / one(0x030b).unwrap_or(1);
    Some(Mode {
        width: two(WIDTH)?,
        height: two(0x034e)?,
        line: two(0x0342)?,
        frame: two(0x0340)?,
        pixels: pixels.try_into().ok()?,
        link: (wire / 2).try_into().ok()?,
        binned: values.get(&0x0900).copied().unwrap_or(0),
        list,
    })
}

/// The start-up list and the default sizes.
fn find(library: &Library) -> Result<(List, Vec<Mode>), String> {
    let unknown =
        |what: &str| format!("this camera library is one this program doesn't know: {what}");
    let id = library.places(&[LANDING, move_number(0, SENSOR), RETURN]);
    let &[id] = id.as_slice() else {
        return Err(unknown("no single IMX386"));
    };

    // Just before the sensor's name function is a short one that picks a set of sizes:
    // "if w0 is 0, go there", and there a jump to that set's builder
    let target = |at: u64, len: u32, from: u32| {
        let v = i64::from(library.word(at) >> from & ((1 << len) - 1));
        at.wrapping_add_signed((v << (64 - len) >> (64 - len)) * 4)
    };
    let sizes = (1..=16)
        .map(|i| id - 4 * i)
        .find(|&at| library.word(at) & 0xff00_001f == 0x3400_0000)
        .map(|at| target(at, 19, 5))
        .filter(|&at| library.word(at) & 0xfc00_0000 == 0x1400_0000)
        .map(|at| target(at, 26, 0))
        .ok_or_else(|| unknown("no sizes"))?;

    let mut m = Machine::new(library);
    let modes: Vec<Mode> = lists(library, &mut m, sizes)?
        .into_iter()
        .filter_map(mode)
        .collect();
    if modes.is_empty() {
        return Err(unknown("empty sizes"));
    }

    // The start-up lists: built nearby, they name the clock but no picture size. There are two;
    // the longer also turns on focus pixels, which this sensor sends on a channel we don't read
    let mut starts = Vec::new();
    let nearby = id.saturating_sub(NEAR).max(library.code.start)..(id + NEAR).min(library.code.end);
    for at in nearby
        .step_by(4)
        .filter(|&at| library.word(at) == SIGN_RETURN)
    {
        for list in lists(library, &mut m, at).unwrap_or_default() {
            let has = |r: u16| list.iter().any(|x| x.0 == r);
            if has(CLOCK_IN) && !has(WIDTH) && !starts.contains(&list) {
                starts.push(list);
            }
        }
    }
    starts.sort_by_key(Vec::len);
    if starts.len() != 2 {
        return Err(unknown(&format!("{} start-up lists", starts.len())));
    }
    Ok((starts.swap_remove(0), modes))
}

pub fn make(library: &Library) -> Result<Vec<u8>, String> {
    let (start, modes) = find(library)?;
    const HEAD: usize = 28;
    const MODE: usize = 28;
    // The driver starts and stops the pictures itself
    let records = |list: &List| -> Vec<u8> {
        let list = list.iter().filter(|x| x.0 != STREAMING);
        list.flat_map(|&(r, v)| [r as u8, (r >> 8) as u8, v, 0])
            .collect()
    };
    let mut lists = records(&start);
    let (at, count) = (HEAD + MODE * modes.len(), lists.len() / 4);

    let mut out = Vec::new();
    let word = |out: &mut Vec<u8>, v: usize| out.extend((v as u32).to_le_bytes());
    out.extend(b"OSCS");
    // version, sizes, sensor, red first, gain code 0 to 480, 10 lines kept free, nothing
    for v in [1, modes.len() as u16, SENSOR, 0, 0, 480, 10, 0] {
        out.extend(v.to_le_bytes());
    }
    word(&mut out, at);
    word(&mut out, count);
    for m in &modes {
        for v in [m.width, m.height, m.line, m.frame] {
            out.extend(v.to_le_bytes());
        }
        out.extend(m.pixels.to_le_bytes());
        out.extend(m.link.to_le_bytes());
        out.extend([10, m.binned, 0, 0]);
        let more = records(&m.list);
        word(&mut out, at + lists.len());
        word(&mut out, more.len() / 4);
        lists.extend(more);
    }
    out.extend(lists);
    Ok(out)
}
