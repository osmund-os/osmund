//! Answers for `netd`, the service through which Android sets up addresses, routes and its firewall. In
//! our container the phone does that from outside, so everything here is accepted and nothing is done.

use osmund_driver_host::binder::{Binder, VERSION, WHAT};
use osmund_driver_host::parcel::Parcel;
use osmund_driver_host::{manager, Result};

const SERVICES: [(&str, &str); 3] = [
    ("netd", "android.net.INetd"),
    ("dnsresolver", "android.net.IDnsResolver"),
    ("mdns", "android.net.mdns.aidl.IMDns"),
];
const ALIVE: u32 = 1;

pub fn serve() -> Result<()> {
    let b = Binder::open()?;
    for (i, (name, _)) in SERVICES.iter().enumerate() {
        while manager::add_local(&b, name, i as u64 + 1).is_err() {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
    b.serve(|l| {
        let (_, interface) = SERVICES.get((l.target as usize).wrapping_sub(1))?;
        Some(match l.code {
            WHAT => Parcel::default().text(interface),
            VERSION => Parcel::fine().i32(15),
            n if n == VERSION - 1 => Parcel::fine().text("ours"),
            ALIVE => Parcel::fine().flag(true),
            // "Good", and then nothing: no, 0, an empty list or an empty text, whichever is read
            _ => (0..16).fold(Parcel::fine(), |p, _| p.i32(0)),
        })
    })
}
