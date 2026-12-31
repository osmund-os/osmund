//! The camera receiver's settings: what the phone's own software writes to it for each speed of
//! the wires, in the file layout the kernel's gs201-mipi-dcphy-rx driver documents at its top.

use super::a64::{Call, Machine, Outside, TRAP};
use super::library::{move_number, Library};

/// A word of the shared bias block in Google's published driver: where this function shows itself
const BIAS_WORD: u16 = 0x3223;
const BIAS: u64 = 0x1000;
/// The first link's registers: its clock lane, then its data lanes, 0x100 apart
const LANES: u64 = 0x1300;
/// Where the function keeps its register writer, and that writer's two methods
const WRITER: u64 = 0x2b8;
const WRITE: u64 = 0x60;
const UPDATE: u64 = 0x70;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Block {
    Bias,
    Lane(u64),
    Clock,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Write {
    block: Block,
    offset: u16,
    value: u32,
    /// Only these bits, or the whole word
    mask: Option<u32>,
}

struct Recorder {
    three_wire: bool,
    writes: Vec<Write>,
}

impl Outside for Recorder {
    fn call(&mut self, m: &mut Machine, what: &Call<'_>) -> Result<u64, String> {
        let Call::Trap(n) = what else { return Ok(0) };
        let mask = match n {
            0 => None,
            1 => Some(m.x[4] as u32),
            _ => return Err("the receiver is asked something unexpected".to_owned()),
        };
        let (at, value) = (m.x[2], m.x[3] as u32);
        let block = match at & !0xff {
            BIAS => Block::Bias,
            b if (LANES + 0x100..LANES + 0x500).contains(&b) => {
                Block::Lane((b - LANES) / 0x100 - 1)
            }
            LANES if !self.three_wire => Block::Clock,
            _ => return Err(format!("the receiver has no register {at:#x}")),
        };
        self.writes.push(Write {
            block,
            offset: (at & 0xff) as u16,
            value,
            mask,
        });
        // "It worked": an empty status where the caller wants it
        m.store(m.x[8], 8, 0)?;
        Ok(0)
    }
}

/// One lane's worth of what is written at this speed: bias block, clock lane, then a data lane.
fn writes(
    library: &Library,
    m: &mut Machine,
    start: u64,
    three_wire: bool,
    speed: u32,
) -> Result<Vec<Write>, String> {
    let lanes = if three_wire { 3 } else { 4 };
    m.forget_rooms();
    let (this, writer, methods, status) =
        (m.room(0x4000)?, m.room(16)?, m.room(0x100)?, m.room(16)?);
    m.store(this + WRITER, 8, writer.into())?;
    m.store(writer, 8, methods.into())?;
    for i in (0..0x100).step_by(8) {
        let trap = match i {
            WRITE => 0,
            UPDATE => 1,
            _ => 2,
        };
        m.store(methods + i, 8, (TRAP + 16 * trap).into())?;
    }
    m.x = [0; 31];
    let given = [
        this,
        lanes,
        u64::from(speed) * 1_000_000,
        u64::from(three_wire),
        LANES,
    ];
    m.x[..5].copy_from_slice(&given);
    m.x[8] = status;
    let mut r = Recorder {
        three_wire,
        writes: Vec::new(),
    };
    m.run(library, start, &mut r)?;

    // First it turns the lanes off; the kernel's driver does that itself
    let bias = r
        .writes
        .iter()
        .position(|w| w.block == Block::Bias)
        .ok_or("no bias settings")?;
    if r.writes[..bias]
        .iter()
        .any(|w| (w.offset, w.value, w.mask) != (0, 0, None))
    {
        return Err("the receiver starts in an unexpected way".to_owned());
    }
    let r = &r.writes[bias..];
    let lane = |n: u64| -> Vec<Write> {
        r.iter()
            .filter(|w| w.block == Block::Lane(n))
            .map(|w| Write {
                block: Block::Lane(0),
                ..*w
            })
            .collect()
    };
    let first = lane(0);
    if first.is_empty() || (1..lanes).any(|n| lane(n) != first) || !lane(lanes).is_empty() {
        return Err("the receiver's lanes differ".to_owned());
    }
    let mut out: Vec<Write> = r
        .iter()
        .filter(|w| w.block == Block::Bias)
        .copied()
        .collect();
    out.extend(r.iter().filter(|w| w.block == Block::Clock));
    out.extend(first);
    Ok(out)
}

fn section(
    library: &Library,
    m: &mut Machine,
    start: u64,
    three_wire: bool,
) -> Result<Vec<u8>, String> {
    // The slowest a two-wire link may be, and the fastest this function can be asked for: it takes
    // the speed in Hz as a signed 32-bit number
    let speeds = if three_wire { 1 } else { 80 }..=2147;
    let all: Vec<Vec<Write>> = speeds
        .clone()
        .map(|s| writes(library, m, start, three_wire, s))
        .collect::<Result<_, _>>()?;
    let first = &all[0];
    let same = |a: &Write, b: &Write| (a.block, a.offset, a.mask) == (b.block, b.offset, b.mask);
    if all
        .iter()
        .any(|w| w.len() != first.len() || !w.iter().zip(first).all(|(a, b)| same(a, b)))
    {
        return Err("the receiver's settings change shape with speed".to_owned());
    }
    // What changes with speed becomes a table
    let moving: Vec<usize> = (0..first.len())
        .filter(|&i| all.iter().any(|w| w[i].value != first[i].value))
        .collect();
    if moving.iter().any(|&i| first[i].mask.is_none()) {
        return Err("a whole register changes with speed".to_owned());
    }
    let mut rows: Vec<(u32, Vec<u32>)> = Vec::new();
    for (speed, w) in speeds.clone().zip(&all) {
        let row: Vec<u32> = moving.iter().map(|&i| w[i].value).collect();
        if rows.last().is_none_or(|r| r.1 != row) {
            rows.push((speed, row));
        }
    }

    let mut out = vec![u8::from(three_wire), moving.len() as u8];
    for v in [first.len() as u16, rows.len() as u16, 0] {
        out.extend(v.to_le_bytes());
    }
    out.extend(speeds.start().to_le_bytes());
    out.extend(speeds.end().to_le_bytes());
    for (i, w) in first.iter().enumerate() {
        let block = match w.block {
            Block::Bias => 0,
            Block::Lane(_) => 1,
            Block::Clock => 2,
        };
        let (how, value) = match (moving.iter().position(|&m| m == i), w.mask) {
            (Some(column), _) => (2, column as u32),
            (None, Some(_)) => (1, w.value),
            (None, None) => (0, w.value),
        };
        out.extend([block, how]);
        out.extend(w.offset.to_le_bytes());
        out.extend(value.to_le_bytes());
        out.extend(w.mask.unwrap_or(0).to_le_bytes());
    }
    for (speed, row) in rows {
        out.extend(speed.to_le_bytes());
        row.iter().for_each(|v| out.extend(v.to_le_bytes()));
    }
    Ok(out)
}

pub fn make(library: &Library) -> Result<Vec<u8>, String> {
    let unknown = "this camera library is one this program doesn't know: no single receiver set-up";
    let places = library.places(&[move_number(3, BIAS_WORD)]);
    let &[place] = places.as_slice() else {
        return Err(unknown.to_owned());
    };
    let start = library.function(place).ok_or(unknown)?;
    let mut m = Machine::new(library);
    let mut out = b"ODPH\x01\x00\x02\x00\0\0\0\0".to_vec();
    out.extend(section(library, &mut m, start, false)?);
    out.extend(section(library, &mut m, start, true)?);
    Ok(out)
}
