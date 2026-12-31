//! Tells systemd that a service is ready.

use std::os::fd::AsFd;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixDatagram};
use std::time::Duration;

use nix::poll::{poll, PollFd, PollFlags, PollTimeout};

pub fn ready() {
    let Some(to) = std::env::var_os("NOTIFY_SOCKET") else {
        return;
    };
    let to = to.to_string_lossy();
    let address = match to.strip_prefix('@') {
        Some(name) => SocketAddr::from_abstract_name(name),
        None => SocketAddr::from_pathname(&*to),
    };
    let sent =
        UnixDatagram::unbound().and_then(|s| address.and_then(|a| s.send_to_addr(b"READY=1", &a)));
    if sent.is_err() {
        println!("systemd could not be told that this is ready");
    }
}

/// Waits until `source` has something to read, at most `wait`.
pub fn readable(source: &impl AsFd, wait: Duration) -> bool {
    let wait = PollTimeout::try_from(wait).unwrap_or(PollTimeout::MAX);
    let mut one = [PollFd::new(source.as_fd(), PollFlags::POLLIN)];
    poll(&mut one, wait).is_ok_and(|n| n > 0)
}
