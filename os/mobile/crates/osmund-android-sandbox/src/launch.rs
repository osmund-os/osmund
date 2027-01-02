//! Builds the sandbox and starts the first program in it.
//!
//! The launcher runs as root from a system service, so nothing needs to be setuid. It does the few
//! things that need real root (user range, control group, mounting the image with shifted ids), and
//! the child, which is already nobody on the host, does the rest.

use crate::cgroup::Group;
use crate::policy::{Policy, ID_COUNT};
use crate::{filter, sys};
use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::{chown, symlink, DirBuilderExt, FileTypeExt, MetadataExt};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const RUN: &str = "/run/osmund-android";
const DEVICES: &[&str] = &["null", "zero", "full", "random", "urandom"];
const BINDERS: &[&str] = &["binder", "hwbinder", "vndbinder"];
/// CPU facts are all Android gets of /sys. Serial numbers, batteries and disks are left out.
const CPU: &str = "/sys/devices/system/cpu";
/// Kernel settings Android's first process must set or it gives up. It gets files of its own to
/// write to, so it goes on and the phone's real settings stay as they are.
const STAND_INS: &[&str] = &[
    "kernel/kptr_restrict",
    "vm/mmap_rnd_bits",
    "vm/mmap_rnd_compat_bits",
];
const NAMESPACES: i32 = libc::CLONE_NEWUSER
    | libc::CLONE_NEWNS
    | libc::CLONE_NEWPID
    | libc::CLONE_NEWNET
    | libc::CLONE_NEWIPC
    | libc::CLONE_NEWUTS;

/// linux/capability.h: SYS_MODULE, SYS_RAWIO, SYS_PACCT, MKNOD, MAC_OVERRIDE, MAC_ADMIN, PERFMON, BPF.
/// The rest only count inside the sandbox's own user range, and Android's services stop at once if
/// one they ask for is missing: its log service wants SYSLOG and AUDIT_CONTROL, for example.
const LOST_CAPS: &[u32] = &[16, 17, 20, 27, 32, 33, 38, 39];

/// Ceilings Android's services raise themselves to, which only the phone's own root may lift.
/// Memory stays bound by the control group. NICE at 40 allows every ordinary priority, and no
/// real-time one.
const CEILINGS: [(i32, u64); 3] = [
    (libc::RLIMIT_MEMLOCK as i32, libc::RLIM_INFINITY),
    (libc::RLIMIT_NOFILE as i32, 1 << 20),
    (libc::RLIMIT_NICE as i32, 40),
];

type Done<T = ()> = Result<T, String>;

fn err<T, E: std::fmt::Display>(what: &str, r: Result<T, E>) -> Done<T> {
    r.map_err(|e| format!("{what}: {e}"))
}

/// Removes what the sandbox leaves behind, however it ends.
struct Leftovers {
    group: Group,
    root: PathBuf,
}

impl Drop for Leftovers {
    fn drop(&mut self) {
        let _ = self.group.kill();
        self.group.remove();
        let _ = fs::remove_dir(&self.root);
    }
}

/// Runs `command` as the sandbox's first process and returns its exit code.
pub fn run(p: &Policy, command: &[String]) -> Done<i32> {
    p.check()?;
    if command.is_empty() {
        return Err("nothing to run".into());
    }
    let read = |f| fs::read_to_string(f).unwrap_or_default();
    p.check_ids(&read("/etc/passwd"), &read("/etc/subuid"))?;
    p.check_ids(&read("/etc/group"), &read("/etc/subgid"))?;
    prepare_data(p)?;

    let group = Group::create(&p.name, p.memory_max_mb, p.pids_max)?;
    let root = Path::new(RUN).join(&p.name);
    let left = Leftovers { group, root };
    err("run folder", fs::create_dir_all(&left.root))?;

    let (mut ours, theirs) = err("socket pair", UnixStream::pair())?;
    let mut own = NAMESPACES;
    if p.network {
        // Made before the user range, so it belongs to the phone's root and not to the sandbox's
        err("network", sys::unshare(libc::CLONE_NEWNET))?;
        own &= !libc::CLONE_NEWNET;
    }
    let pid = err("new namespaces", sys::fork_into(own))?;
    if pid == 0 {
        drop(ours);
        let e = inside(p, &left.root, theirs, command).unwrap_err();
        eprintln!("osmund-android-sandbox: {e}");
        // Skips our cleanup, which belongs to the parent
        std::process::exit(125);
    }
    drop(theirs);
    if let Err(e) = outside(p, pid, &left.group, &mut ours) {
        let _ = left.group.kill();
        drop(ours);
        let _ = sys::wait(pid);
        return Err(e);
    }
    err("wait", sys::wait(pid))
}

/// /data belongs to the sandbox's own root. Its files keep high ids on disk, so nothing Android
/// writes, setuid or not, ever belongs to a real user.
fn prepare_data(p: &Policy) -> Done {
    if !p.data.exists() {
        err(
            "data",
            fs::DirBuilder::new()
                .mode(0o771)
                .recursive(true)
                .create(&p.data),
        )?;
        err("data", chown(&p.data, Some(p.id_base), Some(p.id_base)))?;
    }
    // Android gives it to its "system" user on its first start
    let owner = err("data", fs::symlink_metadata(&p.data))?;
    if !owner.is_dir() || !(p.id_base..p.id_base + ID_COUNT).contains(&owner.uid()) {
        return Err(format!(
            "{} does not belong to this sandbox",
            p.data.display()
        ));
    }
    Ok(())
}

fn outside(p: &Policy, pid: i32, group: &Group, child: &mut UnixStream) -> Done {
    group.add(pid)?;
    group.delegate(p.id_base)?;
    for (which, most) in CEILINGS {
        err("limits", sys::raise_ceiling(pid, which, most))?;
    }
    let map = format!("0 {} {ID_COUNT}\n", p.id_base);
    err("gid map", fs::write(format!("/proc/{pid}/gid_map"), &map))?;
    err("uid map", fs::write(format!("/proc/{pid}/uid_map"), &map))?;
    let ids = err(
        "user namespace",
        fs::File::open(format!("/proc/{pid}/ns/user")),
    )?;

    let image = err("image", sys::open_tree(&p.image, false))?;
    err(
        "image",
        sys::restrict(
            &image,
            sys::ATTR_RDONLY | sys::ATTR_NOSUID | sys::ATTR_NODEV,
            Some(&ids),
        ),
    )?;
    let data = err("data", sys::open_tree(&p.data, false))?;
    err(
        "data",
        sys::restrict(&data, sys::ATTR_NOSUID | sys::ATTR_NODEV, None),
    )?;
    let cpu = err("cpu", sys::open_tree(Path::new(CPU), false))?;
    let read_only = sys::ATTR_RDONLY | sys::ATTR_NOSUID | sys::ATTR_NODEV | sys::ATTR_NOEXEC;
    err("cpu", sys::restrict(&cpu, read_only, None))?;
    err("hand over", sys::send_fd(child, &image))?;
    err("start", child.read_exact(&mut [0]))?;
    for tree in [&data, &cpu] {
        err("hand over", sys::send_fd(child, tree))?;
    }
    if !p.devices.is_empty() {
        let folder = err("devices", sys::new_folder())?;
        for d in &p.devices {
            let what = d.path.display().to_string();
            let real = err(&what, fs::symlink_metadata(&d.path))?;
            if !real.file_type().is_char_device() {
                return Err(format!("{what} is not a character device"));
            }
            let made = sys::device_for(&folder, d.check()?, real.rdev(), p.id_base + d.user);
            err(&what, made)?;
        }
        err("hand over", sys::send_fd(child, &folder))?;
    }
    if let Some(s) = &p.window_socket {
        err(
            "hand over",
            sys::send_fd(child, &err("window socket", sys::open_tree(s, false))?),
        )?;
    }
    Ok(())
}

fn folder(path: &Path) -> Done {
    err(&path.display().to_string(), fs::create_dir_all(path))
}

fn inside(
    p: &Policy,
    root: &Path,
    parent: UnixStream,
    command: &[String],
) -> Done<std::convert::Infallible> {
    sys::umask(0o022);
    let next = || err("waiting for the launcher", sys::receive_fd(&parent));
    // Once this arrives, our ids and our control group are set
    let image = next()?;
    err("become root of the sandbox", sys::become_id(0))?;
    // Only now, because changing ids switches it off again. The launcher sends the rest after it
    // hears from us, so if it died in between we stop at the next line.
    err("parent", sys::die_with_parent())?;
    err("parent", (&parent).write_all(b"1"))?;
    let (data, cpu) = (next()?, next()?);
    let given = if p.devices.is_empty() {
        None
    } else {
        Some(next()?)
    };
    let window = p.window_socket.as_ref().map(|_| next()).transpose()?;
    err(
        "control group namespace",
        sys::unshare(libc::CLONE_NEWCGROUP),
    )?;

    let tmpfs = |at: &Path, options: &str| {
        err(
            &at.display().to_string(),
            sys::mount(
                "tmpfs",
                at,
                "tmpfs",
                libc::MS_NOSUID | libc::MS_NODEV,
                options,
            ),
        )
    };
    let none = Path::new("/");
    err(
        "private mounts",
        sys::mount("none", none, "", libc::MS_REC | libc::MS_PRIVATE, ""),
    )?;
    err("attach image", sys::attach(&image, root))?;
    err("attach data", sys::attach(&data, &root.join("data")))?;

    let dev = root.join("dev");
    // Android keeps its system properties in here, each group in its own 128 KB file
    tmpfs(&dev, "mode=0755,size=64m")?;
    for d in DEVICES {
        let at = dev.join(d);
        err("device", fs::File::create(&at))?;
        err(
            d,
            sys::mount(&format!("/dev/{d}"), &at, "", libc::MS_BIND, ""),
        )?;
    }
    // What the first stage of Android's boot would make. We do that stage's work, so Android starts
    // at its second and never mounts a /proc of its own over ours.
    folder(&dev.join("socket"))?;
    let mnt = root.join("mnt");
    if mnt.is_dir() {
        tmpfs(&mnt, "mode=0755,gid=1000,size=16m")?;
    }
    let pts = dev.join("pts");
    folder(&pts)?;
    let quiet = libc::MS_NOSUID | libc::MS_NOEXEC;
    let own = "newinstance,ptmxmode=0666,mode=0620";
    err(
        "terminals",
        sys::mount("devpts", &pts, "devpts", quiet, own),
    )?;
    err("terminals", symlink("pts/ptmx", dev.join("ptmx")))?;
    let binderfs = dev.join("binderfs");
    folder(&binderfs)?;
    err(
        "binder",
        sys::mount("binder", &binderfs, "binder", quiet, "max=16"),
    )?;
    let control = err(
        "binder control",
        fs::File::open(binderfs.join("binder-control")),
    )?;
    for b in BINDERS {
        err(b, sys::add_binder(&control, b))?;
        err(
            b,
            fs::set_permissions(
                binderfs.join(b),
                std::os::unix::fs::PermissionsExt::from_mode(0o666),
            ),
        )?;
        err(b, symlink(format!("/dev/binderfs/{b}"), dev.join(b)))?;
    }
    // Nobody inside may add more
    drop(control);
    err(
        "binder control",
        fs::set_permissions(
            binderfs.join("binder-control"),
            std::os::unix::fs::PermissionsExt::from_mode(0o000),
        ),
    )?;
    if let Some(g) = given {
        let folder = dev.join(".given");
        self::folder(&folder)?;
        err("devices", sys::attach(&g, &folder))?;
        for d in &p.devices {
            let at = dev.join(d.check()?);
            err("device", fs::File::create_new(&at))?;
            let from = folder.join(d.check()?);
            err(
                "device",
                sys::attach(&err("device", sys::open_tree(&from, false))?, &at),
            )?;
        }
    }
    if let Some(w) = window {
        let at = dev.join("osmund-window");
        err("window socket", fs::File::create(&at))?;
        err("window socket", sys::attach(&w, &at))?;
    }

    let quiet = quiet | libc::MS_NODEV;
    err(
        "proc",
        sys::mount(
            "proc",
            &root.join("proc"),
            "proc",
            quiet,
            "hidepid=invisible",
        ),
    )?;
    let aside = dev.join(".settings");
    folder(&aside)?;
    for s in STAND_INS {
        let real = root.join("proc/sys").join(s);
        let own = aside.join(s.replace('/', "-"));
        // A copy, so what Android reads before it writes is true. Not every kernel has them all
        let Ok(value) = fs::read(&real).or_else(|_| fs::metadata(&real).map(|_| Vec::new())) else {
            continue;
        };
        err(s, fs::write(&own, value))?;
        err(s, sys::attach(&err(s, sys::open_tree(&own, false))?, &real))?;
    }
    let sysfs = root.join("sys");
    tmpfs(&sysfs, "mode=0755,size=64k")?;
    let at = sysfs.join("devices/system/cpu");
    folder(&at)?;
    err("cpu", sys::attach(&cpu, &at))?;
    let at = sysfs.join("fs/cgroup");
    folder(&at)?;
    err("cgroup", sys::mount("cgroup2", &at, "cgroup2", quiet, ""))?;
    err(
        "seal /sys",
        sys::mount(
            "",
            &sysfs,
            "",
            libc::MS_REMOUNT | libc::MS_BIND | libc::MS_RDONLY | quiet,
            "",
        ),
    )?;

    err("change root", sys::pivot(root))?;
    err("name", sys::hostname("osmund"))?;
    err("capabilities", sys::drop_caps(LOST_CAPS))?;
    err("session", sys::new_session())?;
    err("no new rights", sys::no_new_rights())?;
    err("close files", sys::close_rest())?;
    err("filter", sys::install_filter(&filter::program()))?;
    let mut c = Command::new(&command[0]);
    let e = environment(c.args(&command[1..])).exec();
    Err(format!("{}: {e}", command[0]))
}

/// The sandbox's first process, as the phone numbers it.
pub fn first(name: &str) -> Done<i32> {
    Group::named(name)?.first()
}

/// What is mounted at a place now, by its source, if anything is.
fn on_top(mounts: &str, at: &str) -> Option<String> {
    let line = mounts.lines().rfind(|l| l.split(' ').nth(4) == Some(at))?;
    line.split(" - ").nth(1)?.split(' ').nth(1).map(Into::into)
}

/// Puts a folder of the phone, such as the file server's, over places in a sandbox that is up. Programs in it
/// see it from then on, also those that run already. Nothing in it can be run or be a device there.
///
/// It only covers what is mounted there: before that, the sandbox would put its own over ours. Where ours is on
/// top already, nothing happens, so this can be asked again at any time.
pub fn place(name: &str, from: &Path, at: &[String]) -> Done {
    let first = Group::named(name)?.first()?;
    let read = |p: &str| err(p, fs::read_to_string(p));
    let here = from.display().to_string();
    let ours = on_top(&read("/proc/self/mountinfo")?, &here)
        .ok_or_else(|| format!("{here} is not mounted"))?;
    let theirs = read(&format!("/proc/{first}/mountinfo"))?;
    let mut todo = vec![];
    for at in at {
        match on_top(&theirs, at) {
            None => return Err(format!("{at} is not mounted yet")),
            Some(s) if s == ours => {}
            Some(_) => {
                let tree = err("folder", sys::open_tree(from, false))?;
                let safe = sys::ATTR_NOSUID | sys::ATTR_NODEV | sys::ATTR_NOEXEC;
                err("folder", sys::restrict(&tree, safe, None))?;
                todo.push((tree, at));
            }
        }
    }
    if todo.is_empty() {
        return Ok(());
    }
    err("enter", sys::join_files(first))?;
    err("become root of the sandbox", sys::become_id(0))?;
    todo.iter()
        .try_for_each(|(tree, at)| err(at, sys::attach(tree, Path::new(at))))
}

/// Runs one more program in a sandbox that is up, as `user` inside, behind the same walls. Its input and
/// output are ours. Returns its exit code.
pub fn enter(name: &str, user: u32, command: &[String]) -> Done<i32> {
    if user >= ID_COUNT || command.is_empty() {
        return Err("no such user, or nothing to run".into());
    }
    let group = Group::named(name)?;
    let first = group.first()?;
    group.add(std::process::id() as i32)?;
    err("enter", sys::join(first))?;
    err("enter", std::env::set_current_dir("/"))?;
    err("become root of the sandbox", sys::become_id(0))?;
    err("capabilities", sys::drop_caps(LOST_CAPS))?;
    err("no new rights", sys::no_new_rights())?;
    err("close files", sys::close_rest())?;
    err("filter", sys::install_filter(&filter::program()))?;
    err("user", sys::become_id(user))?;
    let mut c = Command::new(&command[0]);
    environment(c.args(&command[1..]));
    let end = err(&command[0], c.status())?;
    Ok(end.code().unwrap_or(255))
}

fn environment(c: &mut Command) -> &mut Command {
    c.env_clear()
        .env("PATH", "/system/bin:/system/xbin:/vendor/bin")
        .env("ANDROID_ROOT", "/system")
        .env("ANDROID_DATA", "/data")
        .env("ANDROID_ART_ROOT", "/apex/com.android.art")
        .env("ANDROID_I18N_ROOT", "/apex/com.android.i18n")
        .env("ANDROID_TZDATA_ROOT", "/apex/com.android.tzdata")
}

/// Used by tests and by the shell to see whether a sandbox is up.
pub fn state(name: &str) -> Done<String> {
    let g = Group::named(name)?;
    let on = |k: &str, t: &str| t.lines().any(|l| l == format!("{k} 1"));
    Ok(match g.get("cgroup.events") {
        Err(_) => "stopped",
        Ok(t) if on("frozen", &t) => "frozen",
        Ok(t) if on("populated", &t) => "running",
        Ok(_) => "stopped",
    }
    .into())
}

#[cfg(test)]
mod tests {
    use super::on_top;

    #[test]
    fn the_last_mount_counts() {
        let all = "1 0 0:1 / / rw - ext4 /dev/vda rw\n2 1 0:2 / /mnt/a rw shared:3 - fuse /dev/fuse rw\n3 2 0:3 / /mnt/a rw - fuse osmund rw\n";
        assert_eq!(on_top(all, "/mnt/a").as_deref(), Some("osmund"));
        assert_eq!(on_top(all, "/").as_deref(), Some("/dev/vda"));
        assert_eq!(on_top(all, "/mnt"), None);
    }
}
