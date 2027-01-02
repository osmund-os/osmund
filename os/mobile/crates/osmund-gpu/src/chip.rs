//! The smallest jobs there are, written by hand: no shader, no picture, no graphics library.

use std::fs::File;
use std::io;

use crate::sys::{panfrost_job, Memory};

/// The job's first word stays this until the chip writes how it went.
const DONE: u32 = 1;
const VALUE: u32 = 0x0531_0d78;

const NULL: u32 = 1;
const WRITE_VALUE: u32 = 2;
const IMMEDIATE_32: u32 = 6;

/// The first eight words of every job (Mesa's src/panfrost/genxml/v9.xml, "Job Header").
pub fn header(kind: u32) -> [u32; 8] {
    let index = 1;
    [0, 0, 0, 0, kind << 1 | index << 16, 0, 0, 0]
}

/// A job that does nothing. It shows that the chip fetches a job, ends it and tells us so.
pub fn nothing(device: &File) -> io::Result<Result<(), String>> {
    let mut m = Memory::new(device, 4096)?;
    for (i, word) in header(NULL).into_iter().enumerate() {
        m.words.set(i, word);
    }
    panfrost_job(device, &m, m.address)?;
    Ok(ended(&m))
}

/// A job that writes one number into memory. It shows that the chip sees our memory where we think it does.
pub fn one_number(device: &File) -> io::Result<Result<(), String>> {
    let mut m = Memory::new(device, 4096)?;
    let to = m.address + 1024;
    let payload = [to as u32, (to >> 32) as u32, IMMEDIATE_32, 0, VALUE, 0];
    for (i, word) in header(WRITE_VALUE).into_iter().chain(payload).enumerate() {
        m.words.set(i, word);
    }
    panfrost_job(device, &m, m.address)?;
    if let Err(e) = ended(&m) {
        return Ok(Err(e));
    }
    let got = m.words.get(256);
    if got != VALUE {
        return Ok(Err(format!(
            "the chip should have written {VALUE:#x}, but there is {got:#x}"
        )));
    }
    if m.words.get(255) != 0 || m.words.get(257) != 0 {
        return Ok(Err("the chip also wrote next to the place".into()));
    }
    Ok(Ok(()))
}

fn ended(m: &Memory) -> Result<(), String> {
    match m.words.get(0) {
        DONE => Ok(()),
        0 => Err("the chip never touched the job".into()),
        other => Err(format!("the job ended with status {other:#x}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_header_has_its_kind_and_number() {
        assert_eq!(header(NULL), [0, 0, 0, 0, 0x1_0002, 0, 0, 0]);
        assert_eq!(header(WRITE_VALUE)[4], 0x1_0004);
    }
}
