//! Stands in for a phone maker's IPower service, so the bridge can be tested without one.
//! It knows "launch" and "low-power" only, and says what it was told.

use osmund_driver_host::binder::{Binder, VERSION};
use osmund_driver_host::parcel::{Parcel, Reader};
use osmund_driver_host::power::{calls, INTERFACE, NAME};
use osmund_driver_host::{manager, Result};

fn main() -> Result<()> {
    let b = Binder::open()?;
    while manager::add(&b, NAME, 1).is_err() {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let refused = manager::add(&b, "android.hardware.radio.IRadio/slot1", 1).is_err();
    println!(
        "fake: may add a service that is not in the profile: {}",
        !refused
    );
    let opens = |p: &str| std::fs::File::open(p).is_ok();
    println!("fake: my device opens: {}", opens("/dev/cpu_dma_latency"));
    let others = [
        "/dev/kmsg",
        "/dev/mem",
        "/dev/wwan0at0",
        "/dev/.given/hwrng",
        "/dev/hwrng",
    ];
    println!(
        "fake: another device opens: {}",
        others.iter().any(|p| opens(p))
    );
    b.serve(|l| {
        let mut r = Reader::new(&l.data);
        if r.interface()? != INTERFACE {
            return None;
        }
        match l.code {
            VERSION => Some(Parcel::fine().i32(5)),
            calls::CAN_MODE => Some(Parcel::fine().flag([1, 5].contains(&r.i32()?))),
            calls::CAN_BOOST => Some(Parcel::fine().flag(false)),
            calls::SET_MODE => {
                println!(
                    "fake: mode {} is {} for user {}",
                    r.i32()?,
                    r.flag()?,
                    l.user
                );
                None
            }
            calls::SET_BOOST => {
                println!("fake: boost {} for {} ms", r.i32()?, r.i32()?);
                None
            }
            _ => None,
        }
    })
}
