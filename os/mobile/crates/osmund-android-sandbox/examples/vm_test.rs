//! The first process of a virtual phone: tests the sandbox as real root on the phone's own kernel.
//! Started by os/mobile/tests/test-android-sandbox-vm.sh.
#![allow(unsafe_code)]

use osmund_android_sandbox::sys::mount;
use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{chown, MetadataExt, PermissionsExt};
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const BASE: u32 = osmund_android_sandbox::policy::DEFAULT_ID_BASE;
const TOOL: &str = "/bin/osmund-android-sandbox";
const VAR: &str = "/var/lib/osmund/android";

struct Checks(u32, u32);

impl Checks {
    fn is(&mut self, what: &str, got: impl ToString, want: impl ToString) {
        let (got, want) = (got.to_string(), want.to_string());
        let ok = got == want;
        if ok {
            self.0 += 1
        } else {
            self.1 += 1
        }
        println!(
            "{} {what}: {got}{}",
            if ok { "PASS" } else { "FAIL" },
            if ok {
                String::new()
            } else {
                format!(" (wanted {want})")
            }
        );
    }
}

fn sandbox(name: &str, extra: &[&str], what: &str) -> Command {
    let mut c = Command::new(TOOL);
    c.args([
        "run",
        name,
        "--image",
        &format!("{VAR}/image"),
        "--data",
        &format!("{VAR}/{name}"),
    ]);
    c.args(extra)
        .args(["--", "/system/bin/probe", what])
        .stdin(Stdio::null());
    c
}

fn answers(c: &mut Command) -> BTreeMap<String, String> {
    let o = c.output().unwrap();
    let text = String::from_utf8_lossy(&o.stdout).into_owned();
    if !o.status.success() {
        println!(
            "NOTE exit {:?}: {}",
            o.status.code(),
            String::from_utf8_lossy(&o.stderr).trim()
        );
    }
    text.lines()
        .filter_map(|l| l.split_once('='))
        .map(|(a, b)| (a.into(), b.into()))
        .collect()
}

fn tool(args: &[&str]) -> String {
    let o = Command::new(TOOL).args(args).output().unwrap();
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout).trim(),
        String::from_utf8_lossy(&o.stderr).trim()
    )
}

fn until(what: impl Fn() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(15);
    while !what() {
        if Instant::now() > end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}

fn pause(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

fn stop(name: &str, mut c: Child) -> i32 {
    tool(&["stop", name]);
    c.wait().unwrap().code().unwrap_or(-1)
}

fn copy_all(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap().flatten() {
        let (kind, to) = (e.file_type().unwrap(), to.join(e.file_name()));
        if kind.is_dir() {
            copy_all(&e.path(), &to);
        } else if kind.is_symlink() {
            std::os::unix::fs::symlink(fs::read_link(e.path()).unwrap(), to).unwrap();
        } else {
            fs::copy(e.path(), to).unwrap();
        }
    }
}

fn set_up() {
    // Off the boot archive, which can never be let go of, onto a normal root
    let new = Path::new("/new");
    fs::create_dir_all(new).unwrap();
    mount("tmpfs", new, "tmpfs", 0, "").unwrap();
    for d in [
        "bin",
        "proc",
        "sys",
        "dev",
        "run",
        "etc",
        "home/owner",
        "var/lib/osmund/android/image/system/bin",
    ] {
        fs::create_dir_all(new.join(d)).unwrap();
    }
    for f in ["osmund-android-sandbox", "probe"] {
        fs::copy(format!("/{f}"), new.join("bin").join(f)).unwrap();
    }
    if Path::new("/modules").exists() {
        copy_all(Path::new("/modules"), &new.join("modules"));
    }
    if Path::new("/drivers").exists() {
        fs::copy("/osmund-driver-host", new.join("bin/osmund-driver-host")).unwrap();
        copy_all(Path::new("/drivers"), &new.join("drivers"));
    }
    std::env::set_current_dir(new).unwrap();
    mount(".", Path::new("/"), "", libc::MS_MOVE, "").unwrap();
    std::os::unix::fs::chroot(".").unwrap();
    std::env::set_current_dir("/").unwrap();

    for (kind, at) in [
        ("proc", "/proc"),
        ("sysfs", "/sys"),
        ("devtmpfs", "/dev"),
        ("tmpfs", "/run"),
    ] {
        mount(kind, Path::new(at), kind, 0, "").unwrap();
    }
    mount("cgroup2", Path::new("/sys/fs/cgroup"), "cgroup2", 0, "").unwrap();
    fs::write(
        "/etc/passwd",
        "root:x:0:0::/root:/bin/sh\nowner:x:1000:1000::/home/owner:/bin/sh\n",
    )
    .unwrap();
    fs::write("/etc/subuid", "owner:100000:65536\n").unwrap();
    fs::write("/home/owner/secret", "x").unwrap();
    let image = Path::new(VAR).join("image");
    for d in ["data", "dev", "proc", "sys"] {
        fs::create_dir_all(image.join(d)).unwrap();
    }
    for f in ["probe", "suid-probe"] {
        fs::copy("/bin/probe", image.join("system/bin").join(f)).unwrap();
    }
    fs::set_permissions(
        image.join("system/bin/suid-probe"),
        fs::Permissions::from_mode(0o4755),
    )
    .unwrap();
}

fn main() {
    if std::process::id() != 1 {
        eprintln!("This is the first process of a virtual machine. Use os/mobile/tests/test-android-sandbox-vm.sh");
        std::process::exit(2);
    }
    let r = std::panic::catch_unwind(tests);
    match r {
        Ok((good, 0)) => println!("RESULT ALL PASS {good}"),
        Ok((good, bad)) => println!("RESULT {bad} FAILED, {good} passed"),
        Err(_) => println!("RESULT CRASHED"),
    }
    pause(200);
    // SAFETY: the end of a virtual machine.
    unsafe { libc::reboot(libc::RB_POWER_OFF) };
}

fn tests() -> (u32, u32) {
    set_up();
    let mut t = Checks(0, 0);
    println!(
        "KERNEL {}",
        fs::read_to_string("/proc/version").unwrap().trim()
    );

    fs::write("/dev/wwan0at0", "").unwrap();
    fs::create_dir_all("/run/dbus").unwrap();
    fs::write("/run/dbus/system_bus_socket", "").unwrap();
    if Path::new("/drivers/only").exists() {
        drivers(&mut t);
        return (t.0, t.1);
    }
    load_modules(&mut t);
    println!("-- control: the same probe outside the sandbox");
    fs::create_dir_all("/data").unwrap();
    fs::create_dir_all("/system").unwrap();
    let o = answers(Command::new("/bin/probe").arg("look"));
    let get = |m: &BTreeMap<String, String>, k: &str| m.get(k).cloned().unwrap_or("missing".into());
    for (k, want) in [
        ("host_secret", "true"),
        ("write_image", "true"),
        ("see_disks", "true"),
        ("io_uring", "yes"),
        ("keyctl", "yes"),
        ("new_user_namespace", "yes"),
        ("socket_packet", "yes"),
        ("Seccomp", "0"),
        ("modem_or_system_bus", "true"),
    ] {
        t.is(k, get(&o, k), want);
    }
    let host_mounts: usize = get(&o, "mounts").parse().unwrap();

    println!("-- inside");
    let setting = || fs::read_to_string("/proc/sys/kernel/kptr_restrict").unwrap();
    fs::write("/proc/sys/kernel/kptr_restrict", "1").unwrap();
    let before = setting();
    let began = Instant::now();
    let i = answers(&mut sandbox("one", &[], "look"));
    println!(
        "TIME start to finish {} ms in the emulator",
        began.elapsed().as_millis()
    );
    for (k, want) in [
        ("uid", "0"),
        ("host_secret", "false"),
        ("root_list", "data,dev,proc,sys,system"),
        ("processes", "1"),
        ("interfaces", "lo"),
        ("write_image", "false"),
        ("write_data", "true"),
        ("see_disks", "false"),
        ("see_cpus", "true"),
        ("null", "true"),
        ("open_files", "3"),
        ("NoNewPrivs", "1"),
        ("Seccomp", "2"),
        ("io_uring", "no(1)"),
        ("keyctl", "no(1)"),
        ("clone3", "no(38)"),
        ("socket_inet", "yes"),
        ("socket_unix", "yes"),
        ("socket_netlink", "yes"),
        ("socket_packet", "no(1)"),
        ("setns", "no(9)"),
        ("new_user_namespace", "no(1)"),
        ("own_groups", "true"),
        ("raise_memory", "false"),
        ("setting", "true"),
        ("other_setting", "false"),
        // All of it: no modem, camera, sound, input or graphics device
        (
            "devices",
            ".settings,binder,binderfs,full,hwbinder,null,ptmx,pts,random,socket,urandom,vndbinder,zero",
        ),
        ("modem_or_system_bus", "false"),
        ("set_clock", "no(1)"),
        ("priority", "yes"),
    ] {
        t.is(k, get(&i, k), want);
    }
    println!(
        "NOTE mounts: {host_mounts} outside, {} inside; bounding set {}",
        get(&i, "mounts"),
        get(&i, "CapBnd")
    );
    let caps = u64::from_str_radix(&get(&i, "CapBnd"), 16).unwrap_or(u64::MAX);
    t.is(
        "module, raw io, device and bpf capabilities",
        caps & (1 << 16 | 1 << 17 | 1 << 27 | 1 << 39),
        0,
    );
    t.is(
        "the phone's own setting is untouched",
        setting() == before,
        true,
    );
    let kept = fs::metadata(format!("{VAR}/one/x")).unwrap();
    t.is("file on the host belongs to", kept.uid(), BASE);

    let kept = answers(&mut sandbox("one", &["--network", "phone"], "look"));
    for (k, want) in [("interfaces", "lo"), ("change_network", "no(1)")] {
        t.is(
            &format!("a network of the phone's, {k}"),
            get(&kept, k),
            want,
        );
    }
    t.is(
        "its own network it may change",
        get(&i, "change_network"),
        "yes",
    );

    println!("-- apps inside, from each other");
    let a = answers(&mut sandbox("one", &[], "apps"));
    for (k, want) in [
        ("own_folder", "true"),
        ("other_folder", "false"),
        ("other_processes", "false"),
        ("binder_control", "false"),
        ("suid_file", "euid=10001"),
    ] {
        t.is(k, get(&a, k), want);
    }
    t.is(
        "app file on the host belongs to",
        fs::metadata(format!("{VAR}/one/app-10001/x"))
            .unwrap()
            .uid(),
        BASE + 10001,
    );
    answers(&mut sandbox("one", &[], "setuid-file"));
    let evil = fs::metadata(format!("{VAR}/one/evil")).unwrap();
    t.is(
        "setuid file never belongs to host root",
        format!("{:o} {}", evil.mode() & 0o7777, evil.uid()),
        format!("4755 {BASE}"),
    );

    println!("-- binder");
    let first = sandbox("one", &[], "binder-linger")
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    t.is(
        "first sandbox has its manager",
        until(|| Path::new(&format!("{VAR}/one/ready")).exists()),
        true,
    );
    let b = answers(&mut sandbox("two", &[], "binder"));
    for (k, want) in [
        ("binder_version", "8"),
        ("binder_manager", "yes"),
        ("binder_code", "42"),
        ("binder_sender", "10001"),
        ("binder_reply", "43"),
    ] {
        t.is(&format!("second sandbox, {k}"), get(&b, k), want);
    }
    let twice = tool(&[
        "run",
        "one",
        "--image",
        &format!("{VAR}/image"),
        "--data",
        &format!("{VAR}/one"),
        "--",
        "/x",
    ]);
    t.is(
        "same name twice is refused",
        twice.contains("File exists"),
        true,
    );
    t.is(
        "the first one still runs",
        tool(&["state", "one"]),
        "running",
    );
    t.is("stopped", stop("one", first), 128 + libc::SIGKILL);

    println!("-- freezing");
    let tick = || {
        fs::read_to_string(format!("{VAR}/one/tick"))
            .ok()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0)
    };
    // On the phone's network, because going into such a one needs another right than its other parts
    let c = sandbox("one", &["--network", "phone"], "tick")
        .spawn()
        .unwrap();
    t.is("counting", until(|| tick() > 3), true);
    let began = Instant::now();
    t.is("freeze", tool(&["freeze", "one"]), "");
    println!(
        "TIME freeze {} ms in the emulator",
        began.elapsed().as_millis()
    );
    let held = tick();
    pause(1000);
    t.is("nothing moves while frozen", tick() - held, 0);
    t.is("state", tool(&["state", "one"]), "frozen");
    t.is("thaw", tool(&["thaw", "one"]), "");
    t.is("goes on where it was", until(|| tick() > held), true);
    let again = answers(Command::new(TOOL).args([
        "enter",
        "one",
        "10001",
        "--",
        "/system/bin/probe",
        "look",
    ]));
    for (k, want) in [
        ("uid", "10001"),
        ("host_secret", "false"),
        ("Seccomp", "2"),
        ("NoNewPrivs", "1"),
        ("io_uring", "no(1)"),
        ("interfaces", "lo"),
        ("change_network", "no(1)"),
    ] {
        t.is(&format!("a second program, {k}"), get(&again, k), want);
    }
    tool(&["freeze", "one"]);
    t.is(
        "a frozen one can be stopped",
        stop("one", c),
        128 + libc::SIGKILL,
    );
    t.is("state afterwards", tool(&["state", "one"]), "stopped");
    t.is(
        "control group is gone",
        Path::new("/sys/fs/cgroup/osmund-android/one").exists(),
        false,
    );

    println!("-- limits, windows and refusals");
    let eaten = sandbox("one", &["--memory", "256"], "eat")
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&eaten.stdout).into_owned();
    let held = out
        .lines()
        .last()
        .and_then(|l| l.strip_prefix("held_mb="))
        .and_then(|n| n.parse::<u32>().ok());
    println!("NOTE it held {held:?} MB before it was stopped");
    t.is(
        "256 MB limit stops a 600 MB program",
        eaten.status.code() == Some(128 + libc::SIGKILL)
            && held.is_some_and(|mb| (50..=256).contains(&mb)),
        true,
    );
    let l = UnixListener::bind("/run/bridge").unwrap();
    fs::set_permissions("/run/bridge", fs::Permissions::from_mode(0o600)).unwrap();
    chown("/run/bridge", Some(BASE), Some(BASE)).unwrap();
    let mut c = sandbox("one", &["--window", "/run/bridge"], "window")
        .spawn()
        .unwrap();
    let mut heard = String::new();
    c.wait().unwrap();
    l.set_nonblocking(true).unwrap();
    if let Ok((mut s, _)) = l.accept() {
        let who = osmund_android_sandbox::sys::peer_user(&s).unwrap();
        t.is("and the kernel says who it is", who, BASE);
        s.read_to_string(&mut heard).unwrap();
    }
    t.is("window socket reaches the bridge", heard, "hello");
    let home = tool(&[
        "run",
        "one",
        "--image",
        &format!("{VAR}/image"),
        "--data",
        "/home/owner",
        "--",
        "/x",
    ]);
    t.is(
        "home as data is refused",
        home,
        "data cannot be /home/owner",
    );
    fs::create_dir("/var/foreign").unwrap();
    let other = tool(&[
        "run",
        "one",
        "--image",
        &format!("{VAR}/image"),
        "--data",
        "/var/foreign",
        "--",
        "/x",
    ]);
    t.is(
        "somebody else's folder is refused",
        other,
        "/var/foreign does not belong to this sandbox",
    );
    let c = sandbox("one", &[], "tick").spawn().unwrap();
    until(|| tool(&["state", "one"]) == "running" && tick() > 0);
    // SAFETY: a signal to our own child.
    unsafe { libc::kill(c.id() as i32, libc::SIGKILL) };
    let mut c = c;
    c.wait().unwrap();
    t.is(
        "everything ends when the launcher is killed",
        until(|| tool(&["state", "one"]) == "stopped"),
        true,
    );
    t.is(
        "and it can start again",
        get(&answers(&mut sandbox("one", &[], "id")), "euid"),
        0,
    );
    if Path::new("/drivers").exists() {
        drivers(&mut t);
    }
    (t.0, t.1)
}

/// The box for a phone maker's hardware services: a stand-in for one, and the real one if the owner's
/// files were given.
/// The kernel's own modules, when the test was given some: each must load.
fn load_modules(t: &mut Checks) {
    let Ok(list) = fs::read_to_string("/modules/order") else {
        return;
    };
    println!("-- modules made for this kernel");
    for name in list.lines() {
        let file = fs::File::open(format!("/modules/{name}")).unwrap();
        // SAFETY: an open file and an empty text that ends with a zero; the kernel checks the module.
        let r = unsafe { libc::syscall(libc::SYS_finit_module, file.as_raw_fd(), c"".as_ptr(), 0) };
        let why = std::io::Error::last_os_error();
        let there = r == 0 || why.raw_os_error() == Some(libc::EEXIST);
        let got = if there {
            "loaded".into()
        } else {
            why.to_string()
        };
        t.is(name, got, "loaded");
    }
}

fn drivers(t: &mut Checks) {
    println!("-- a box for a stand-in driver");
    let (text, said) = driver_box("/drivers/fake", "version\ncan launch\ncan idle\nmode launch on\nboost touch 80\nboost touch 9999\nversion\n");
    for (what, line) in [
        ("it says its version", "power: version: 5"),
        ("it knows this", "power: can launch: yes"),
        ("but not that", "power: can idle: no"),
        (
            "it is told of a launch",
            "fake: mode 5 is true for user 90000",
        ),
        ("and of a touch", "fake: boost 0 for 80 ms"),
        (
            "nonsense stops at the bridge",
            "power: boost touch 9999: error: unknown: \"boost touch 9999\"",
        ),
        ("its own device opens", "fake: my device opens: true"),
        ("and no other", "fake: another device opens: false"),
        (
            "it cannot pose as the modem",
            "fake: may add a service that is not in the profile: false",
        ),
    ] {
        t.is(what, said(line), true);
    }
    let real = fs::metadata("/dev/cpu_dma_latency").unwrap();
    t.is("the phone's own device file is unchanged", real.uid(), 0);
    let data = format!("{VAR}/driver");
    let mut memory = vec!["run", "driver", "--image", "/drivers/fake", "--data", &data];
    memory.extend(["--device", "/dev/mem:1000", "--", "/x"]);
    t.is(
        "a box cannot be given all memory",
        tool(&memory),
        "a box may not have /dev/mem",
    );
    if !said("power: version: 5") {
        println!("{text}");
    }
    if Path::new("/drivers/maker").exists() {
        println!("-- the phone maker's own power service");
        let (_, said) = driver_box(
            "/drivers/maker",
            "version\ncan launch\ncan low-power\nmode heavy-drawing on\nversion\n",
        );
        t.is(
            "it is here",
            said("driver-host: android.hardware.power.IPower/default is here"),
            true,
        );
        t.is("it answers our bridge", said("power: version: 7"), true);
        t.is(
            "it acts on what we say",
            said("driver-host: setting vendor.powerhal.rendering=EXPENSIVE_RENDERING"),
            true,
        );
    }
}

fn driver_box(image: &str, lines: &str) -> (String, impl Fn(&str) -> bool) {
    let profile = format!("{image}/osmund/profile");
    let asked = Command::new("/bin/osmund-driver-host")
        .args(["devices", &profile])
        .output()
        .unwrap();
    let devices = String::from_utf8(asked.stdout).unwrap();
    let mut c = Command::new(TOOL);
    c.args([
        "run",
        "driver",
        "--image",
        image,
        "--data",
        &format!("{VAR}/driver"),
    ])
    .args(devices.lines());
    c.args([
        "--",
        "/osmund/driver-host",
        "box",
        "/osmund/profile",
        "power",
    ]);
    let began = Instant::now();
    let mut c = c
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut to = c.stdin.take().unwrap();
    for l in lines.lines() {
        std::io::Write::write_all(&mut to, format!("{l}\n").as_bytes()).unwrap();
    }
    // Its last line answers "version" for the second time. Then a moment to act on what it was told,
    // which nothing answers, before the box ends
    let mut out = std::io::BufReader::new(c.stdout.take().unwrap());
    let (mut text, mut versions) = (String::new(), 0);
    while versions < 2 && std::io::BufRead::read_line(&mut out, &mut text).unwrap() > 0 {
        println!("  | {}", text.lines().last().unwrap());
        versions += text.lines().last().unwrap().starts_with("power: version") as u32;
    }
    pause(2000);
    drop(to);
    out.read_to_string(&mut text).unwrap();
    let o = c.wait_with_output().unwrap();
    println!(
        "TIME driver box: {} ms, ended {:?}",
        began.elapsed().as_millis(),
        o.status.code()
    );
    text += &String::from_utf8_lossy(&o.stderr);
    let all = text.clone();
    (text, move |line: &str| all.lines().any(|l| l == line))
}
