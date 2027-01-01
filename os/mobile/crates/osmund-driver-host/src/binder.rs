//! Calls to and from Android's programs, over the kernel's binder.

use crate::parcel::Parcel;
use crate::{doing, Result};
use osmund_android_sandbox::sys::{self, Heard, Letter};
use std::path::Path;

pub const PING: u32 = 0x5f50_4e47;
/// "Which interface are you?", answered with its name and nothing else.
pub const WHAT: u32 = 0x5f4e_5446;
/// Every stable interface answers these, whatever else it does.
pub const VERSION: u32 = 0x00ff_ffff;
const NO_SUCH_CALL: i32 = -74;

pub struct Binder(sys::Binder);

impl Binder {
    pub fn open() -> Result<Self> {
        doing("binder", sys::Binder::open(Path::new("/dev/binder"))).map(Self)
    }

    pub fn become_manager(&self) -> Result<()> {
        doing("become the service manager", self.0.become_manager())
    }

    /// Calls, and waits until the call is taken, or for the answer if there is one.
    pub fn call(&self, handle: u32, code: u32, one_way: bool, p: &Parcel) -> Result<Vec<u8>> {
        doing(
            "call",
            self.0.call(handle, code, one_way, &p.data, &p.objects),
        )?;
        loop {
            for h in doing("answer", self.0.listen())? {
                match h {
                    Heard::Answer(a) if a.failed => {
                        let n = a.data.first_chunk().map_or(0, |b| i32::from_ne_bytes(*b));
                        return Err(format!("the service answered with error {n}"));
                    }
                    Heard::Answer(a) => return Ok(a.data),
                    Heard::Taken if one_way => return Ok(vec![]),
                    Heard::Gone => return Err("the service is gone".into()),
                    // We only ask. Somebody who calls us meanwhile is told there is nothing here
                    Heard::Call(l) if !l.one_way => {
                        doing("answer", self.0.answer_error(NO_SUCH_CALL))?
                    }
                    _ => {}
                }
            }
        }
    }

    /// Answers calls for ever. None means there is no such call.
    pub fn serve(&self, mut answer: impl FnMut(&Letter) -> Option<Parcel>) -> Result<()> {
        loop {
            for h in doing("wait for calls", self.0.listen())? {
                let Heard::Call(l) = h else { continue };
                let p = if l.code == PING {
                    Some(Parcel::default())
                } else {
                    answer(&l)
                };
                let sent = match (l.one_way, p) {
                    (true, _) => Ok(()),
                    (false, Some(p)) => self.0.answer(&p.data, &p.objects),
                    (false, None) => self.0.answer_error(NO_SUCH_CALL),
                };
                doing("answer", sent)?;
            }
        }
    }
}
