//! The outer system call filter, as a small program for the kernel's own filter machine.
//!
//! Android filters each app itself, much more tightly. This one also covers Android's own services,
//! so it is a list of what nothing in there may use, not a list of what is allowed.
//! A program for another processor type, 32-bit included, is stopped at its first call.

/// One step, laid out as the kernel's struct sock_filter.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    code: u16,
    yes: u8,
    no: u8,
    value: u32,
}

const LOAD: u16 = 0x20;
const EQUAL: u16 = 0x15;
const AT_LEAST: u16 = 0x35;
const HAS_BIT: u16 = 0x45;
const ANSWER: u16 = 0x06;

const ALLOW: u32 = 0x7fff_0000;
const STOP: u32 = 0x8000_0000;
const REFUSE: u32 = 0x0005_0000 | libc::EPERM as u32;
/// "No such call": libraries then fall back to `clone`, whose flags a filter can read.
const UNKNOWN: u32 = 0x0005_0000 | libc::ENOSYS as u32;

#[cfg(target_arch = "aarch64")]
const MACHINE: u32 = 0xC000_00B7;
#[cfg(target_arch = "x86_64")]
const MACHINE: u32 = 0xC000_003E;

/// Places in the kernel's struct seccomp_data.
const CALL: u32 = 0;
const ARCH: u32 = 4;
const fn argument(n: u32) -> u32 {
    16 + 8 * n // the low half, on the little-endian processors we build for
}

/// Always refused. Left alone on purpose: `reboot`, which only ends the sandbox's own process
/// namespace, and `setns` and `mount`, which Android's init uses inside its own namespaces.
const REFUSED: &[libc::c_long] = &[
    // Kernel, clock and machine
    libc::SYS_init_module,
    libc::SYS_finit_module,
    libc::SYS_delete_module,
    libc::SYS_kexec_load,
    libc::SYS_settimeofday,
    libc::SYS_clock_settime,
    libc::SYS_adjtimex,
    libc::SYS_clock_adjtime,
    libc::SYS_swapon,
    libc::SYS_swapoff,
    libc::SYS_acct,
    libc::SYS_syslog,
    // Large kernel surfaces Android apps have no use for
    libc::SYS_io_uring_setup,
    libc::SYS_io_uring_enter,
    libc::SYS_io_uring_register,
    libc::SYS_perf_event_open,
    libc::SYS_add_key,
    libc::SYS_request_key,
    libc::SYS_keyctl,
    libc::SYS_bpf,
    // A way around folders
    libc::SYS_open_by_handle_at,
];

/// Kinds of socket Android needs. The rest (raw packets, kernel crypto, vsock, ...) are refused.
const SOCKETS: &[i32] = &[
    libc::AF_UNIX,
    libc::AF_INET,
    libc::AF_INET6,
    libc::AF_NETLINK,
];

/// The two ioctls that type into the terminal that started us.
const TYPING: [u32; 2] = [libc::TIOCSTI as u32, libc::TIOCLINUX as u32];

fn step(code: u16, value: u32, yes: u8, no: u8) -> Step {
    Step {
        code,
        yes,
        no,
        value,
    }
}

/// For one call: looks at one argument, and answers `hit` if any test matches, `miss` if none does.
fn by_argument(
    call: libc::c_long,
    arg: u32,
    test: u16,
    values: &[u32],
    hit: u32,
    miss: u32,
) -> Vec<Step> {
    let n = values.len() as u8;
    let mut p = vec![
        step(EQUAL, call as u32, 0, n + 3),
        step(LOAD, argument(arg), 0, 0),
    ];
    for (i, v) in values.iter().enumerate() {
        p.push(step(test, *v, n - i as u8, 0));
    }
    p.extend([step(ANSWER, miss, 0, 0), step(ANSWER, hit, 0, 0)]);
    p
}

pub fn program() -> Vec<Step> {
    let mut p = vec![
        step(LOAD, ARCH, 0, 0),
        step(EQUAL, MACHINE, 1, 0),
        step(ANSWER, STOP, 0, 0),
        step(LOAD, CALL, 0, 0),
        // The x32 calls of 64-bit PCs, which would slip past the numbers below
        step(AT_LEAST, 0x4000_0000, 0, 1),
        step(ANSWER, STOP, 0, 0),
    ];
    let mut whole = |call: libc::c_long, answer| {
        p.extend([step(EQUAL, call as u32, 0, 1), step(ANSWER, answer, 0, 0)]);
    };
    whole(libc::SYS_clone3, UNKNOWN);
    REFUSED.iter().for_each(|c| whole(*c, REFUSE));

    let new_user = [libc::CLONE_NEWUSER as u32];
    for call in [libc::SYS_clone, libc::SYS_unshare] {
        p.extend(by_argument(call, 0, HAS_BIT, &new_user, REFUSE, ALLOW));
    }
    let kinds: Vec<u32> = SOCKETS.iter().map(|s| *s as u32).collect();
    p.extend(by_argument(
        libc::SYS_socket,
        0,
        EQUAL,
        &kinds,
        ALLOW,
        REFUSE,
    ));
    p.extend(by_argument(
        libc::SYS_ioctl,
        1,
        EQUAL,
        &TYPING,
        REFUSE,
        ALLOW,
    ));
    p.push(step(ANSWER, ALLOW, 0, 0));
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs the program the way the kernel does.
    fn answer(machine: u32, call: u32, args: [u64; 2]) -> u32 {
        let p = program();
        let load = |at: u32| match at {
            CALL => call,
            ARCH => machine,
            16 => args[0] as u32,
            24 => args[1] as u32,
            other => panic!("reads {other}"),
        };
        let (mut at, mut held) = (0usize, 0u32);
        loop {
            let s = p[at];
            at += 1;
            let hit = match s.code {
                LOAD => {
                    held = load(s.value);
                    continue;
                }
                ANSWER => return s.value,
                EQUAL => held == s.value,
                AT_LEAST => held >= s.value,
                HAS_BIT => held & s.value != 0,
                other => panic!("step {other:#x}"),
            };
            at += if hit { s.yes } else { s.no } as usize;
        }
    }

    fn here(call: libc::c_long, args: [u64; 2]) -> u32 {
        answer(MACHINE, call as u32, args)
    }

    #[test]
    fn everyday_calls_pass() {
        for c in [
            libc::SYS_read,
            libc::SYS_mmap,
            libc::SYS_mount,
            libc::SYS_setns,
            libc::SYS_exit_group,
        ] {
            assert_eq!(here(c, [0, 0]), ALLOW, "{c}");
        }
    }

    #[test]
    fn refused_calls_are_refused() {
        for c in REFUSED {
            assert_eq!(here(*c, [0, 0]), REFUSE, "{c}");
        }
        assert_eq!(here(libc::SYS_clone3, [0, 0]), UNKNOWN);
    }

    #[test]
    fn only_new_user_namespaces_are_refused() {
        let user = libc::CLONE_NEWUSER as u64;
        for c in [libc::SYS_clone, libc::SYS_unshare] {
            assert_eq!(here(c, [libc::CLONE_NEWNS as u64, 0]), ALLOW);
            assert_eq!(here(c, [user | libc::CLONE_NEWNS as u64, 0]), REFUSE);
            // Rubbish in the high half, which the kernel ignores, does not hide it
            assert_eq!(here(c, [user | 1 << 40, 0]), REFUSE);
        }
    }

    #[test]
    fn sockets_and_terminal() {
        for s in SOCKETS {
            assert_eq!(here(libc::SYS_socket, [*s as u64, 0]), ALLOW);
        }
        for s in [
            libc::AF_PACKET,
            libc::AF_ALG,
            libc::AF_VSOCK,
            libc::AF_BLUETOOTH,
        ] {
            assert_eq!(here(libc::SYS_socket, [s as u64, 0]), REFUSE);
        }
        for t in TYPING {
            assert_eq!(here(libc::SYS_ioctl, [0, t as u64]), REFUSE);
            assert_eq!(here(libc::SYS_ioctl, [0, t as u64 | 1 << 40]), REFUSE);
        }
        assert_eq!(here(libc::SYS_ioctl, [0, 0x5401]), ALLOW);
    }

    #[test]
    fn other_machines_are_stopped() {
        for machine in [0x4000_0028, 0x4000_0003, 0] {
            assert_eq!(answer(machine, 0, [0, 0]), STOP);
        }
        assert_eq!(answer(MACHINE, 0x4000_0001, [0, 0]), STOP);
    }
}
