//! Non-Unix (Windows) `NSConnection` / `NSDistantObject` registration.

use crate::support::*;

#[derive(Default)]
struct Connection {
    root: Held,
    valid: bool,
}

extern "C-unwind" fn init(this: Id, _: Sel) -> Id {
    with::<Connection, _>(this, |s| s.valid = true);
    this
}
extern "C-unwind" fn root_obj(this: Id, _: Sel) -> Id {
    with::<Connection, _>(this, |s| s.root.get())
}
extern "C-unwind" fn set_root(this: Id, _: Sel, r: Id) {
    with::<Connection, _>(this, |s| s.root = Held::new(r));
}
extern "C-unwind" fn is_valid(this: Id, _: Sel) -> bool {
    with::<Connection, _>(this, |s| s.valid)
}
extern "C-unwind" fn invalidate(this: Id, _: Sel) {
    with::<Connection, _>(this, |s| s.valid = false);
}

pub fn register() {
    let c = define::<Connection>("NSConnection", "NSObject");
    methods(
        c,
        &[
            ("init", init as P),
            ("rootObject", root_obj as P),
            ("setRootObject:", set_root as P),
            ("isValid", is_valid as P),
            ("invalidate", invalidate as P),
        ],
    );
    let _ = define::<Connection>("NSDistantObject", "NSProxy");
}
