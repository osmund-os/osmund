//! A small system-call filter for `bwrap --seccomp`, written out as classic BPF.
//!
//! It refuses (`EPERM`) what no build or editor needs and what sandbox escapes are made of: typing
//! into the terminal outside, loading kernel code, new mounts and namespaces, kernel keyrings, and
//! socket kinds other than Unix, IPv4, IPv6 and netlink. Calls made in another processor's
//! numbering end the program.

const LD_ABS: u16 = 0x20;
const JEQ: u16 = 0x15;
const JGE: u16 = 0x35;
const RET: u16 = 0x06;
const ALLOW: u32 = 0x7fff_0000;
const KILL: u32 = 0x8000_0000;
const REFUSE: u32 = 0x0005_0001; // EPERM
const NO_SUCH_CALL: u32 = 0x0005_0026; // ENOSYS: programs then fall back to the older call

const TIOCSTI: u32 = 0x5412;
const TIOCLINUX: u32 = 0x541c;
/// AF_UNIX, AF_INET, AF_INET6, AF_NETLINK
const FAMILIES: [u32; 4] = [1, 2, 10, 16];

struct Arch {
    audit: u32,
    ioctl: u32,
    socket: u32,
    refused: &'static [u32],
    missing: &'static [u32],
}

/// The calls numbered alike everywhere: io_uring (whose work a filter can't see) and the new mount calls.
const NEW_CALLS: [u32; 13] = [
    425, 426, 427, // io_uring_setup, _enter, _register
    428, 429, 430, 431, 432, 433,
    442, // open_tree, move_mount, fsopen, fsconfig, fsmount, fspick, mount_setattr
    438, 440, 448, // pidfd_getfd, process_madvise, process_mrelease
];

fn arch(name: &str) -> Option<Arch> {
    match name {
        "x86_64" => Some(Arch {
            audit: 0xc000_003e,
            ioctl: 16,
            socket: 41,
            // mount umount2 pivot_root chroot swapon swapoff reboot kexec_load init_module delete_module
            // finit_module kexec_file_load add_key request_key keyctl bpf perf_event_open userfaultfd
            // unshare setns acct settimeofday clock_settime adjtimex clock_adjtime sethostname
            // setdomainname iopl ioperm syslog quotactl name_to_handle_at open_by_handle_at
            // process_vm_readv process_vm_writev
            refused: &[
                165, 166, 155, 161, 167, 168, 169, 246, 175, 176, 313, 320, 248, 249, 250, 321,
                298, 323, 272, 308, 163, 164, 227, 159, 305, 170, 171, 172, 173, 103, 179, 303,
                304, 310, 311,
            ],
            missing: &[435], // clone3 hides its flags from a filter
        }),
        "aarch64" => Some(Arch {
            audit: 0xc000_00b7,
            ioctl: 29,
            socket: 198,
            refused: &[
                40, 39, 41, 51, 224, 225, 142, 104, 105, 106, 273, 294, 217, 218, 219, 280, 241,
                282, 97, 268, 89, 170, 112, 171, 266, 161, 162, 116, 60, 264, 265, 270, 271,
            ],
            missing: &[435],
        }),
        _ => None,
    }
}

fn put(out: &mut Vec<u8>, code: u16, jt: u8, jf: u8, k: u32) {
    out.extend_from_slice(&code.to_ne_bytes());
    out.extend_from_slice(&[jt, jf]);
    out.extend_from_slice(&k.to_ne_bytes());
}

/// The filter for a processor as `std::env::consts::ARCH` names it, or nothing where we have no table.
pub fn filter(name: &str) -> Option<Vec<u8>> {
    let a = arch(name)?;
    let mut p = Vec::with_capacity(1024);
    // struct seccomp_data { int nr; u32 arch; u64 ip; u64 args[6]; }, little endian on both
    put(&mut p, LD_ABS, 0, 0, 4);
    put(&mut p, JEQ, 1, 0, a.audit);
    put(&mut p, RET, 0, 0, KILL);
    put(&mut p, LD_ABS, 0, 0, 0);
    // The x32 numbering of the same processor
    put(&mut p, JGE, 0, 1, 0x4000_0000);
    put(&mut p, RET, 0, 0, KILL);
    for nr in a.refused.iter().chain(&NEW_CALLS) {
        put(&mut p, JEQ, 0, 1, *nr);
        put(&mut p, RET, 0, 0, REFUSE);
    }
    for nr in a.missing {
        put(&mut p, JEQ, 0, 1, *nr);
        put(&mut p, RET, 0, 0, NO_SUCH_CALL);
    }
    put(&mut p, JEQ, 0, 5, a.ioctl);
    put(&mut p, LD_ABS, 0, 0, 24);
    put(&mut p, JEQ, 1, 0, TIOCSTI);
    put(&mut p, JEQ, 0, 1, TIOCLINUX);
    put(&mut p, RET, 0, 0, REFUSE);
    put(&mut p, RET, 0, 0, ALLOW);
    put(&mut p, JEQ, 1, 0, a.socket);
    put(&mut p, RET, 0, 0, ALLOW);
    put(&mut p, LD_ABS, 0, 0, 16);
    for (i, family) in FAMILIES.iter().enumerate() {
        put(&mut p, JEQ, (FAMILIES.len() - i) as u8, 0, *family);
    }
    put(&mut p, RET, 0, 0, REFUSE);
    put(&mut p, RET, 0, 0, ALLOW);
    Some(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs the filter the way the kernel does, for one call.
    fn answer(program: &[u8], audit: u32, nr: u32, args: [u32; 2]) -> u32 {
        let mut data = [0u8; 64];
        data[0..4].copy_from_slice(&nr.to_ne_bytes());
        data[4..8].copy_from_slice(&audit.to_ne_bytes());
        data[16..20].copy_from_slice(&args[0].to_ne_bytes());
        data[24..28].copy_from_slice(&args[1].to_ne_bytes());
        let (mut at, mut acc) = (0usize, 0u32);
        loop {
            let i = &program[at * 8..at * 8 + 8];
            let code = u16::from_ne_bytes([i[0], i[1]]);
            let k = u32::from_ne_bytes([i[4], i[5], i[6], i[7]]);
            at += 1;
            let hit = match code {
                LD_ABS => {
                    let o = k as usize;
                    acc = u32::from_ne_bytes([data[o], data[o + 1], data[o + 2], data[o + 3]]);
                    continue;
                }
                RET => return k,
                JEQ => acc == k,
                JGE => acc >= k,
                other => panic!("unknown instruction {other:#x}"),
            };
            at += usize::from(if hit { i[2] } else { i[3] });
        }
    }

    #[test]
    fn refuses_what_escapes_are_made_of() {
        for (name, audit, read, ioctl, socket, mount) in [
            ("x86_64", 0xc000_003e, 0, 16, 41, 165),
            ("aarch64", 0xc000_00b7, 63, 29, 198, 40),
        ] {
            let p = filter(name).unwrap();
            assert_eq!(p.len() % 8, 0);
            assert_eq!(answer(&p, audit, read, [0, 0]), ALLOW);
            assert_eq!(answer(&p, audit, mount, [0, 0]), REFUSE);
            assert_eq!(answer(&p, audit, 425, [0, 0]), REFUSE);
            assert_eq!(answer(&p, audit, 435, [0, 0]), NO_SUCH_CALL);
            assert_eq!(
                answer(&p, audit, ioctl, [0, 0x5401]),
                ALLOW,
                "ordinary terminal calls"
            );
            assert_eq!(answer(&p, audit, ioctl, [0, TIOCSTI]), REFUSE);
            assert_eq!(answer(&p, audit, ioctl, [0, TIOCLINUX]), REFUSE);
            for f in FAMILIES {
                assert_eq!(answer(&p, audit, socket, [f, 0]), ALLOW);
            }
            for f in [0, 17, 38, 40] {
                assert_eq!(answer(&p, audit, socket, [f, 0]), REFUSE, "socket kind {f}");
            }
            assert_eq!(
                answer(&p, 0x4000_0003, read, [0, 0]),
                KILL,
                "another processor's numbering"
            );
        }
        assert_eq!(
            answer(&filter("x86_64").unwrap(), 0xc000_003e, 0x4000_0000, [0, 0]),
            KILL
        );
        assert!(filter("riscv64").is_none());
    }
}
