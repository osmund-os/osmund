//! Settings for the Pixel 6 Pro's Sony CCS sensors (IMX386 ultrawide, IMX663 front selfie, and
//! IMX586 4x telephoto): each sensor's start-up list and one list for each picture size, in the
//! `OSCS` v1 file layout the kernel's `imx386` driver documents at its top.

use super::a64::{Call, Machine, Outside};
use super::library::{move_number, Library, LANDING, RETURN, SIGN_RETURN};
use std::collections::HashMap;

const IMX386_ID: u16 = 0x0386;
const IMX663_ID: u16 = 0x0663;
const IMX586_ID: u16 = 0x0586;

/// The clock the phone feeds each sensor, in Hz
const CLOCK: u64 = 24_576_000;
/// How far from the IMX386's own functions its lists are built
const NEAR: u64 = 128 << 10;

// Registers every Sony CCS sensor has (MIPI CCS)
const STREAMING: u16 = 0x0100;
const CLOCK_IN: u16 = 0x0136;
const WIDTH: u16 = 0x034c;

/// Maximum register entries the kernel driver accepts per list (`IMX386_MAX_REGS`)
const MAX_REGS: usize = 4096;

type List = Vec<(u16, u8)>;

/// Per-sensor parameters that vary across the Pixel 6 Pro's three Sony CCS cameras.
struct Spec {
    name: &'static str,
    chip_id: u16,
    /// Pixels read out per video-timing clock (4 for IMX386/IMX663, 8 for dual-pipe IMX586)
    pixels_per_clock: u64,
    /// Exposure margin in lines below frame length
    exposure_margin: u16,
    /// Full-frame output width used to disambiguate sensors shared across Pixel models
    expected_width: u16,
}

const IMX386_SPEC: Spec = Spec {
    name: "IMX386",
    chip_id: IMX386_ID,
    pixels_per_clock: 4,
    exposure_margin: 10,
    expected_width: 4032,
};

const IMX663_SPEC: Spec = Spec {
    name: "IMX663",
    chip_id: IMX663_ID,
    pixels_per_clock: 4,
    exposure_margin: 18,
    expected_width: 3840,
};

const IMX586_SPEC: Spec = Spec {
    name: "IMX586",
    chip_id: IMX586_ID,
    pixels_per_clock: 8,
    exposure_margin: 48,
    expected_width: 4000,
};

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

/// Reads `count` 16-byte `(u64 register, u64 value)` pairs from `at` in machine memory.
fn read_pairs(m: &mut Machine, at: u64, count: usize) -> Result<Option<List>, String> {
    if count == 0 || count > MAX_REGS {
        return Ok(None);
    }
    let mut list = List::with_capacity(count);
    for i in 0..count {
        let pair = m.load(at + (i as u64) * 16, 16)?;
        let (register, value) = (pair as u64, (pair >> 64) as u64);
        let (Ok(register), Ok(value)) = (u16::try_from(register), u8::try_from(value)) else {
            return Ok(None);
        };
        list.push((register, value));
    }
    Ok(Some(list))
}

/// The register lists a builder makes: memory full of pairs of a register and a value, 8 bytes each.
fn lists(library: &Library, m: &mut Machine, builder: u64) -> Result<Vec<List>, String> {
    m.forget_rooms();
    m.x = [0; 31];
    let mut notes = Notes::default();
    m.run(library, builder, &mut notes)?;
    let mut out = Vec::new();
    for (at, len) in notes.rooms {
        if len < 16 * 16 || !len.is_multiple_of(16) {
            continue;
        }
        if let Some(list) = read_pairs(m, at, len / 16)? {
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

fn mode(list: List, pixels_per_clock: u64) -> Option<Mode> {
    let values: HashMap<u16, u8> = list.iter().copied().collect();
    let one = |r: u16| values.get(&r).map(|&v| u64::from(v)).filter(|&v| v > 0);
    let two = |r: u16| {
        let v = u16::from(*values.get(&r)?) << 8 | u16::from(*values.get(&(r + 1))?);
        Some(v).filter(|&v| v > 0)
    };
    // The two clock makers inside: one paces the pixels, the other the wires.
    // IMX663 leaves vt_pix_clk_div (0x0301) at its 10-bit reset default of 5.
    let vt_pix_div = one(0x0301).unwrap_or(5);
    let pixels = CLOCK * u64::from(two(0x0306)?) / one(0x0305)? / (vt_pix_div * one(0x0303)?)
        * pixels_per_clock;
    let wire = CLOCK * u64::from(two(0x030e)?) / one(0x030d)? / one(0x030b).unwrap_or(1);
    let width = two(WIDTH)?;
    let height = two(0x034e)?;
    let line = two(0x0342)?;
    let frame = two(0x0340)?;
    if line < width || frame < height {
        return None;
    }
    Some(Mode {
        width,
        height,
        line,
        frame,
        pixels: pixels.try_into().ok()?,
        link: (wire / 2).try_into().ok()?,
        binned: values.get(&0x0900).copied().unwrap_or(0),
        list,
    })
}

/// The IMX386's start-up list and default sizes.
fn find_imx386(library: &Library) -> Result<(List, Vec<Mode>), String> {
    let unknown =
        |what: &str| format!("this camera library is one this program doesn't know: {what}");
    let id = library.places(&[LANDING, move_number(0, IMX386_ID), RETURN]);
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
        .filter_map(|l| mode(l, IMX386_SPEC.pixels_per_clock))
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

/// Locates a Sony CCS sensor's start-up list and mode tables via its vtable:
/// - slot `0` is the chip-ID getter (`bti c; mov w0, #<chip_id>; ret`),
/// - slot `-2` returns `(ptr, count)` for the static start-up register table,
/// - slot `-5` builds the mode register lists in heap-allocated vectors.
fn find_vtable_sensor(library: &Library, spec: &Spec) -> Result<(List, Vec<Mode>), String> {
    let unknown = |what: &str| {
        format!(
            "this camera library is one this program doesn't know: {}: {what}",
            spec.name
        )
    };
    let ids = library.places(&[LANDING, move_number(0, spec.chip_id), RETURN]);
    let &[id] = ids.as_slice() else {
        return Err(unknown("no single chip ID getter"));
    };

    let slots = library.pointers_to(id);
    if slots.is_empty() {
        return Err(unknown("no vtable"));
    }

    let mut m = Machine::new(library);
    let mut matched = Vec::new();
    for slot in slots {
        let Some(init_fn) = slot.checked_sub(16).and_then(|s| library.pointer_at(s)) else {
            continue;
        };
        let Some(mode_fn) = slot.checked_sub(40).and_then(|s| library.pointer_at(s)) else {
            continue;
        };
        if !library.code.contains(&init_fn) || !library.code.contains(&mode_fn) {
            continue;
        }

        // Run the start-up list getter: returns `(ptr, count)` in `(x0, x1)`
        m.forget_rooms();
        m.x = [0; 31];
        let mut notes = Notes::default();
        if m.run(library, init_fn, &mut notes).is_err() {
            continue;
        }
        let start_at = m.x[0];
        let Ok(count) = usize::try_from(m.x[1]) else {
            continue;
        };
        let Ok(Some(start)) = read_pairs(&mut m, start_at, count) else {
            continue;
        };
        let has = |r: u16| start.iter().any(|x| x.0 == r);
        if !has(CLOCK_IN) || has(WIDTH) {
            continue;
        }

        let Ok(raw_modes) = lists(library, &mut m, mode_fn) else {
            continue;
        };
        let modes: Vec<Mode> = raw_modes
            .into_iter()
            .filter_map(|l| mode(l, spec.pixels_per_clock))
            .collect();
        if modes.iter().any(|m| m.width == spec.expected_width) {
            matched.push((start, modes));
        }
    }

    if matched.len() != 1 {
        return Err(unknown(&format!(
            "expected 1 matching sensor table, found {}",
            matched.len()
        )));
    }
    Ok(matched.swap_remove(0))
}

fn pack(spec: &Spec, start: &List, modes: &[Mode]) -> Vec<u8> {
    const HEAD: usize = 28;
    const MODE: usize = 28;
    // The driver starts and stops the pictures itself
    let records = |list: &List| -> Vec<u8> {
        let list = list.iter().filter(|x| x.0 != STREAMING);
        list.flat_map(|&(r, v)| [r as u8, (r >> 8) as u8, v, 0])
            .collect()
    };
    let mut lists = records(start);
    let (at, count) = (HEAD + MODE * modes.len(), lists.len() / 4);

    let mut out = Vec::new();
    let word = |out: &mut Vec<u8>, v: usize| out.extend((v as u32).to_le_bytes());
    out.extend(b"OSCS");
    // version, sizes, sensor, red first (RGGB), gain code 0 to 480, exposure margin, reserved
    for v in [
        1,
        modes.len() as u16,
        spec.chip_id,
        0,
        0,
        480,
        spec.exposure_margin,
        0,
    ] {
        out.extend(v.to_le_bytes());
    }
    word(&mut out, at);
    word(&mut out, count);
    for m in modes {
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
    out
}

/// Extracts `imx386-uw.bin` (`0x0386`, rear 0.7x ultrawide) in `OSCS` v1 format.
pub fn make(library: &Library) -> Result<Vec<u8>, String> {
    let (start, modes) = find_imx386(library)?;
    Ok(pack(&IMX386_SPEC, &start, &modes))
}

/// Extracts `imx663-front.bin` (`0x0663`, front 11.1 MP selfie) in `OSCS` v1 format.
pub fn make_imx663(library: &Library) -> Result<Vec<u8>, String> {
    let (start, modes) = find_vtable_sensor(library, &IMX663_SPEC)?;
    Ok(pack(&IMX663_SPEC, &start, &modes))
}

/// Extracts `imx586-tele.bin` (`0x0586`, rear 4x telephoto) in `OSCS` v1 format.
pub fn make_imx586(library: &Library) -> Result<Vec<u8>, String> {
    let (start, modes) = find_vtable_sensor(library, &IMX586_SPEC)?;
    Ok(pack(&IMX586_SPEC, &start, &modes))
}
