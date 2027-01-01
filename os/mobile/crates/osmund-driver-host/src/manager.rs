//! The list of services in a box: who is there, by name. On Android this is `servicemanager`.
//!
//! Only names the box's profile expects can be added, and only by the user that runs that service.
//! Whoever asks for another is told at once that it is not there, so nothing waits for services that
//! only a full Android has.

use crate::binder::Binder;
use crate::parcel::{Parcel, Reader};
use crate::Result;
use osmund_android_sandbox::sys::Letter;
use std::collections::BTreeMap;

const INTERFACE: &str = "android.os.IServiceManager";

/// Android's own numbers for these calls.
pub mod calls {
    pub const GET: u32 = 1;
    pub const GET2: u32 = 2;
    pub const CHECK: u32 = 3;
    pub const CHECK2: u32 = 4;
    pub const ADD: u32 = 5;
    pub const DECLARED: u32 = 9;
}

#[derive(Default)]
pub struct Manager {
    /// Name, and the user who may add it.
    pub expected: BTreeMap<String, u32>,
    here: BTreeMap<String, u32>,
}

impl Manager {
    pub fn answer(&mut self, l: &Letter) -> Option<Parcel> {
        let mut r = Reader::new(&l.data);
        if r.interface()? != INTERFACE {
            return None;
        }
        let name = r.text()?;
        let handle = self.here.get(&name).copied();
        let give = |p: Parcel| match handle {
            Some(h) => p.their_object(h),
            None => p.no_object(),
        };
        match l.code {
            calls::GET | calls::CHECK => Some(give(Parcel::fine())),
            // The newer form: a choice, of which this is the kind "a binder and whether it is lazy"
            calls::GET2 | calls::CHECK2 => Some(self.with_kind(give)),
            calls::ADD => {
                let handle = r.their_object()?;
                if self.expected.get(&name) != Some(&l.user) {
                    println!("driver-host: refused {name:?} from user {}", l.user);
                    return Some(
                        Parcel::default()
                            .i32(-1)
                            .text("not in this box's profile")
                            .i32(0),
                    );
                }
                println!("driver-host: {name} is here");
                self.here.insert(name, handle);
                Some(Parcel::fine())
            }
            calls::DECLARED => Some(Parcel::fine().flag(self.expected.contains_key(&name))),
            other => {
                println!("driver-host: call {other} about {name:?} is not known");
                None
            }
        }
    }

    fn with_kind(&self, give: impl Fn(Parcel) -> Parcel) -> Parcel {
        let whole = give(Parcel::default());
        let size = whole.data.len() as i32 + 8;
        // Good; not empty; the first kind; not empty; its size; the binder; not lazy
        give(Parcel::fine().i32(1).i32(0).i32(1).i32(size)).flag(false)
    }
}

pub fn run(expected: BTreeMap<String, u32>) -> Result<()> {
    let b = Binder::open()?;
    b.become_manager()?;
    let mut m = Manager {
        expected,
        ..Default::default()
    };
    b.serve(|l| m.answer(l))
}

/// Finds a service, or None while it is not there.
pub fn find(b: &Binder, name: &str) -> Result<Option<u32>> {
    let a = b.call(0, calls::CHECK, false, &Parcel::call(INTERFACE).text(name))?;
    let mut r = Reader::new(&a);
    r.answered()?;
    Ok(r.their_object())
}

/// Adds one of our own that speaks a published interface, such as a stand-in for a HAL.
pub fn add(b: &Binder, name: &str, object: u64) -> Result<()> {
    put(b, Parcel::call(INTERFACE).text(name).our_object(object))
}

/// Adds one of our own to a full Android.
pub fn add_local(b: &Binder, name: &str, object: u64) -> Result<()> {
    put(
        b,
        Parcel::call(INTERFACE).text(name).our_local_object(object),
    )
}

fn put(b: &Binder, p: Parcel) -> Result<()> {
    let p = p.flag(false).i32(8);
    Reader::new(&b.call(0, calls::ADD, false, &p)?).answered()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_expected_user_may_add_a_name() {
        let mut m = Manager {
            expected: [("a.b/c".to_string(), 1000)].into(),
            ..Default::default()
        };
        let mut ask = |code, user, name: &str| {
            let p = Parcel::call(INTERFACE)
                .text(name)
                .their_object(7)
                .flag(false)
                .i32(8);
            m.answer(&Letter {
                code,
                user,
                data: p.data,
                ..Default::default()
            })
            .unwrap()
        };
        let there = |p: &Parcel| Reader::new(&p.data[4..]).their_object();
        assert!(Reader::new(&ask(calls::ADD, 1001, "a.b/c").data)
            .answered()
            .is_err());
        assert!(Reader::new(&ask(calls::ADD, 1000, "other").data)
            .answered()
            .is_err());
        assert_eq!(there(&ask(calls::CHECK, 5, "a.b/c")), None);
        assert!(Reader::new(&ask(calls::ADD, 1000, "a.b/c").data)
            .answered()
            .is_ok());
        assert_eq!(there(&ask(calls::CHECK, 5, "a.b/c")), Some(7));
        let wrong = Parcel::call("another.Interface").text("a.b/c");
        assert!(m
            .answer(&Letter {
                code: calls::CHECK,
                data: wrong.data,
                ..Default::default()
            })
            .is_none());
    }
}
