//! Taps the screen of a test compositor: tap X Y WIDTH HEIGHT

use osmund_android_bridge::wayland::{Display, Request, Words};
use std::io::Result;
use std::time::Duration;

fn main() -> Result<()> {
    let n: Vec<u32> = std::env::args()
        .skip(1)
        .map(|a| a.parse().expect("a number"))
        .collect();
    let mut d = Display::open()?;
    let mut events = d.events()?;
    let (registry, manager, pointer) = (d.new_id(), d.new_id(), d.new_id());
    d.ask(Request::new(1, 1).u32(registry));
    d.flush()?;
    let wanted = "zwlr_virtual_pointer_manager_v1";
    while let Some(e) = events.next_event()? {
        let mut f = Words(&e.body);
        if e.object == registry && e.code == 0 {
            let (name, kind) = (f.u32()?, f.text()?);
            if kind == wanted {
                d.ask(
                    Request::new(registry, 0)
                        .u32(name)
                        .text(wanted)
                        .u32(1)
                        .u32(manager),
                );
                break;
            }
        }
    }
    d.ask(Request::new(manager, 0).u32(0).u32(pointer));
    let step = |d: &mut Display, r: Request| {
        d.ask(r);
        d.ask(Request::new(pointer, 4));
        std::thread::sleep(Duration::from_millis(300));
        d.flush()
    };
    step(
        &mut d,
        Request::new(pointer, 1)
            .u32(0)
            .u32(n[0])
            .u32(n[1])
            .u32(n[2])
            .u32(n[3]),
    )?;
    step(&mut d, Request::new(pointer, 2).u32(1).u32(0x110).u32(1))?;
    step(&mut d, Request::new(pointer, 2).u32(2).u32(0x110).u32(0))?;
    std::thread::sleep(Duration::from_millis(300));
    Ok(())
}
