//! Starts the modem itself: its drivers, then Google's two programs in a closed-off folder of their own.
//! One of them serves the modem's memory, the other sends it its firmware. They only ever see copies in
//! RAM, and nothing they or the modem write outlives this.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::{chroot, symlink, OpenOptionsExt};
use std::os::unix::net::{UnixDatagram, UnixListener};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use nix::mount::{mount, MsFlags};
use nix::sched::{unshare, CloneFlags};

use crate::firmware::{copy, memory_sound, partition, protected, stored_sum, version, PROTECTED};
use crate::props::Area;
use crate::sys;

pub const BOOT: &str = "/dev/umts_boot0";
const VENDOR: &str = "/usr/lib/osmund/modem-vendor";
const SUMS: &str = "/etc/osmund/modem/memory.sha256";
const BOARD: &str = "/etc/osmund/modem/board.props";
const STATE: &str = "/var/lib/osmund-modem";
const RUN: &str = "/run/osmund-modem";
/// Partitions the two programs get a copy of
const COPIED: [&str; 4] = ["modem_a", "efs", "efs_backup", "modem_userdata"];
const DRIVERS: [&[&str]; 4] = [
    &["pcie-gs201-cp", "allow_hw=1"],
    &["shm_ipc"],
    &["boot_device_spi"],
    &["cpif"],
];
const FIRMWARE: &str = "/mnt/vendor/modem_img/images/default/modem.bin";
const VERSION: &str = "persist.vendor.modem.baseband.version";

/// What Android's own start would have told the two programs, beside the phone's own `board.props`.
/// "none" keeps the file server from clearing the modem's memory.
const PROPERTIES: &str = "
ro.property_service.version=2
ro.boot.hardware.platform=gs101
ro.hardware=raven
ro.build.type=user
ro.vendor.build.type=user
ro.debuggable=0
ro.bootmode=normal
ro.boot.slot_suffix=_a
persist.radio.multisim.config=dsds
vendor.cbd.partition=modem_a
vendor.cbd.modem_bin_type=0
vendor.modem.bin.path=/mnt/vendor/modem_img/images/default/modem.bin
persist.vendor.modem.efs.clear.action=none
persist.vendor.cbd.modem.bootmode=
persist.vendor.modem.recovery.enabled=0
persist.vendor.radio.no_modem_board=0
persist.vendor.sys.modem.logging.enable=false
vendor.sys.modem.logging.enable=false
";

pub const RUNNING: i32 = 4;

fn wrong(what: impl Into<String>) -> io::Error {
    io::Error::other(what.into())
}

pub fn vendor() -> PathBuf {
    PathBuf::from(VENDOR)
}

/// Whether the modem runs, asked through one open file: opening it each time would wake the modem.
pub fn state(boot: &File) -> i32 {
    sys::modem_state(boot).unwrap_or(0)
}

// ---- Notes that outlive a hang ----------------------------------------------------------------------

/// A start that hung is not repeated, and a phone that twice in a row ended in a hang with the modem on
/// starts without it.
struct Notes {
    starting: PathBuf,
    up: PathBuf,
    bad_ends: u32,
}

impl Notes {
    fn read(state: &Path, retry: bool) -> io::Result<Self> {
        fs::create_dir_all(state)?;
        let (starting, up) = (state.join("starting"), state.join("up"));
        if retry {
            let _ = fs::remove_file(&starting);
            let _ = fs::remove_file(&up);
        }
        if starting.exists() {
            return Err(wrong(
                "the last start never came to its end, so the modem stays off. Look at the log of that boot, then run: osmund-modemd forgive",
            ));
        }
        let bad_ends = match fs::read_to_string(&up) {
            Ok(t) => t.trim().parse().unwrap_or(0) + 1,
            Err(_) => 0,
        };
        if bad_ends >= 2 {
            return Err(wrong(
                "the phone hung twice in a row with the modem on, so it stays off. Look at the logs of those boots, then run: osmund-modemd forgive",
            ));
        }
        Ok(Self {
            starting,
            up,
            bad_ends,
        })
    }

    fn write(path: &Path, text: &str) -> io::Result<()> {
        let mut f = File::create(path)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        File::open(path.parent().unwrap_or(path))?.sync_all()
    }

    fn begin(&self) -> io::Result<()> {
        Self::write(&self.starting, "")
    }

    fn running(&self) -> io::Result<()> {
        Self::write(&self.up, &self.bad_ends.to_string())?;
        fs::remove_file(&self.starting)
    }

    /// The phone was alive to the end, whatever the modem did.
    fn end(&self) {
        for path in [&self.starting, &self.up] {
            let _ = fs::remove_file(path);
        }
        let _ = File::open(STATE).and_then(|d| d.sync_all());
    }
}

/// Lets the modem start again after a hang that a person has looked at.
pub fn forgive() -> io::Result<()> {
    Notes::read(Path::new(STATE), true).map(|_| ())
}

// ---- The checks, which can also be run by themselves ------------------------------------------------

/// Where the things are that this phone has to bring.
pub struct Needs {
    pub vendor: PathBuf,
    pub sums: PathBuf,
    pub board: PathBuf,
}

impl Needs {
    pub fn usual() -> Self {
        Self {
            vendor: vendor(),
            sums: SUMS.into(),
            board: BOARD.into(),
        }
    }
}

/// Everything that can be checked without touching the modem. `deep` also reads the partitions.
pub fn check(needs: &Needs, deep: bool) -> io::Result<()> {
    let vendor = &needs.vendor;
    let (sums_at, board_at) = (needs.sums.display(), needs.board.display());
    for file in [
        "vendor/bin/cbd",
        "vendor/bin/rfsd",
        "system/build.prop",
        "vendor/build.prop",
    ] {
        if !vendor.join(file).exists() {
            return Err(wrong(format!(
                "Google's {file} is missing from {}",
                vendor.display()
            )));
        }
    }
    let board =
        fs::read_to_string(&needs.board).map_err(|_| wrong(format!("{board_at} is missing")))?;
    if !board.lines().any(|l| {
        l.strip_prefix("ro.boot.cdt_hwid=")
            .is_some_and(|v| !v.is_empty())
    }) {
        return Err(wrong(format!(
            "{board_at} has no board number: the modem would hang"
        )));
    }
    let sums =
        fs::read_to_string(&needs.sums).map_err(|_| wrong(format!("{sums_at} is missing")))?;
    for name in COPIED {
        let want = stored_sum(&sums, name)
            .ok_or_else(|| wrong(format!("{sums_at} has no line for {name}")))?;
        if deep {
            let kernel = partition(Path::new("/"), name)?;
            if copy(File::open(Path::new("/dev").join(kernel))?, io::sink())? != want {
                return Err(changed(name));
            }
        }
    }
    Ok(())
}

fn changed(name: &str) -> io::Error {
    wrong(format!(
        "the partition {name} is not as it was when its checksum was taken. Android may have run since: make a new backup and new checksums first"
    ))
}

fn write_protect() -> io::Result<()> {
    for name in PROTECTED {
        let device = Path::new("/dev").join(partition(Path::new("/"), name)?);
        sys::write_protect(&File::open(device)?)?;
        protected(Path::new("/"), name)?;
    }
    Ok(())
}

fn load_drivers() -> io::Result<()> {
    let allowed = Path::new("/sys/module/pcie_gs201_cp/parameters/allow_hw");
    if fs::read_to_string(allowed).is_ok_and(|t| t.trim() == "N") {
        return Err(wrong(
            "the modem's link driver is loaded with its hardware off; restart the phone",
        ));
    }
    for driver in DRIVERS {
        if !Command::new("modprobe").args(driver).status()?.success() {
            return Err(wrong(format!("the driver {} did not load", driver[0])));
        }
    }
    // The link's own power saving was never tried with this modem
    let _ = fs::write("/sys/module/pcie_aspm/parameters/policy", "performance");
    let end = Instant::now() + Duration::from_secs(5);
    while !Path::new(BOOT).exists() || !Path::new("/dev/umts_rfs0").exists() {
        if Instant::now() >= end {
            return Err(wrong("the modem's devices did not appear"));
        }
        thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

// ---- The closed-off folder --------------------------------------------------------------------------

struct Room {
    root: PathBuf,
    copies: PathBuf,
}

const NONE: Option<&str> = None;

fn bind(from: &Path, to: &Path, read_only: bool) -> io::Result<()> {
    if from.is_dir() {
        fs::create_dir_all(to)?;
    } else {
        fs::create_dir_all(to.parent().unwrap_or(to))?;
        File::create(to)?;
    }
    mount(Some(from), to, NONE, MsFlags::MS_BIND, NONE)?;
    if read_only {
        let flags =
            MsFlags::MS_BIND | MsFlags::MS_REMOUNT | MsFlags::MS_RDONLY | MsFlags::MS_NOSUID;
        mount(NONE, to, NONE, flags, NONE)?;
    }
    Ok(())
}

fn memory(at: &Path, options: &str, flags: MsFlags) -> io::Result<()> {
    fs::create_dir_all(at)?;
    mount(
        Some("osmund-modem"),
        at,
        Some("tmpfs"),
        flags | MsFlags::MS_NOSUID,
        Some(options),
    )?;
    Ok(())
}

impl Room {
    fn build() -> io::Result<Self> {
        // Mounts from here on are ours alone and go with us
        unshare(CloneFlags::CLONE_NEWNS)?;
        mount(NONE, "/", NONE, MsFlags::MS_REC | MsFlags::MS_PRIVATE, NONE)?;
        let run = Path::new(RUN);
        let room = Self {
            root: run.join("room"),
            copies: run.join("copies"),
        };
        let (root, vendor) = (&room.root, vendor());
        memory(root, "mode=0755,size=32m", MsFlags::empty())?;
        memory(
            &room.copies,
            "mode=0700,size=640m",
            MsFlags::MS_NODEV | MsFlags::MS_NOEXEC,
        )?;
        for d in ["system", "vendor", "apex"] {
            bind(&vendor.join(d), &root.join(d), true)?;
        }
        symlink("/system/bin", root.join("bin"))?;
        symlink("/system/etc", root.join("etc"))?;
        for d in [
            "data/vendor/log/cbd",
            "data/vendor/log/rfsd",
            "data/vendor/radio/image",
            "data/vendor/ssrdump/coredump",
            "dev/block/by-name",
            "dev/socket",
            "tmp",
            "proc",
            "linkerconfig",
        ] {
            fs::create_dir_all(root.join(d))?;
        }
        let closed = MsFlags::MS_NOSUID | MsFlags::MS_NODEV | MsFlags::MS_NOEXEC;
        mount(Some("proc"), &root.join("proc"), Some("proc"), closed, NONE)?;
        for n in [
            "null",
            "zero",
            "full",
            "random",
            "urandom",
            "kmsg",
            "umts_boot0",
            "umts_rfs0",
        ] {
            bind(&Path::new("/dev").join(n), &root.join("dev").join(n), false)?;
        }
        room.system_files()?;
        Ok(room)
    }

    /// The few things of /sys that the boot program looks at, and two switches it wants to press.
    fn system_files(&self) -> io::Result<()> {
        let sys = self.root.join("sys");
        let driver = Path::new("/sys/devices/platform/cpif");
        bind(driver, &sys.join("devices/platform/cpif"), true)?;
        bind(driver, &sys.join("bus/platform/devices/cpif"), true)?;
        for n in ["plat", "config"] {
            let from = Path::new("/sys/firmware/devicetree/base/chosen").join(n);
            if from.exists() {
                bind(
                    &from,
                    &sys.join("firmware/devicetree/base/chosen").join(n),
                    true,
                )?;
            }
        }
        fs::create_dir_all(sys.join("power"))?;
        for n in ["wake_lock", "wake_unlock"] {
            File::create(sys.join("power").join(n))?;
        }
        Ok(())
    }

    /// Copies the modem's partitions into RAM, checks every one, and mounts the copies.
    fn fill(&self, sums: &str) -> io::Result<()> {
        let inside = self.root.join("mnt/vendor");
        for name in COPIED {
            let (from, _) = protected(Path::new("/"), name)?;
            let path = self.copies.join(format!("{name}.img"));
            let sum = copy(from, File::create(&path)?)?;
            if stored_sum(sums, name) != Some(sum) {
                return Err(changed(name));
            }
            if name == "modem_a" {
                let device = mount_image(&path, &inside.join("modem_img"), true)?;
                for n in ["modem_a", "modem"] {
                    bind(&device, &self.root.join("dev/block/by-name").join(n), false)?;
                }
            } else {
                mount_image(&path, &inside.join(name), false)?;
            }
        }
        memory_sound(&inside.join("efs"), &inside.join("efs_backup"))?;
        self.persist(&inside.join("persist"))
    }

    /// One folder of `persist` goes in, as a copy. Other parts of the phone write to that partition, so it
    /// has no checksum to hold.
    fn persist(&self, to: &Path) -> io::Result<()> {
        fs::create_dir_all(to.join("modem"))?;
        let device = Path::new("/dev").join(partition(Path::new("/"), "persist")?);
        let image = self.copies.join("persist.img");
        copy(File::open(device)?, File::create(&image)?)?;
        let at = self.copies.join("persist");
        mount_image(&image, &at, true)?;
        let from = at.join("modem");
        if from.is_dir() {
            for f in fs::read_dir(from)?.flatten() {
                if f.file_type()?.is_file() {
                    fs::copy(f.path(), to.join("modem").join(f.file_name()))?;
                }
            }
        }
        nix::mount::umount(&at)?;
        fs::remove_file(image)
    }

    /// Google's programs read their settings from this file and change them through this socket.
    fn properties(&self) -> io::Result<()> {
        let dev = self.root.join("dev");
        let mut area = Area::create(&dev.join("__properties__"))?;
        for f in ["system/build.prop", "vendor/build.prop"] {
            area.load(&fs::read_to_string(self.root.join(f))?)?;
        }
        area.load(PROPERTIES)?;
        let board = fs::read_to_string(BOARD)?;
        area.load(&board)?;
        let real = version(&mut File::open(self.root.join(&FIRMWARE[1..]))?)?;
        if area
            .get(VERSION)
            .is_some_and(|v| !v.is_empty() && v != real)
        {
            return Err(wrong(format!(
                "{BOARD} names another firmware than {real}: the modem's memory would be cleared"
            )));
        }
        area.set(VERSION, &real)?;
        // Set in Android from the same number
        if let (Some(id), None) = (
            area.get("ro.boot.cdt_hwid"),
            area.get("persist.vendor.modem.cdt_hwid"),
        ) {
            area.set("persist.vendor.modem.cdt_hwid", &id)?;
        }
        println!("modem: firmware {real}");
        let socket = UnixListener::bind(dev.join("socket/property_service"))?;
        thread::spawn(move || {
            for line in socket.incoming().flatten() {
                let _ = area.serve(line);
            }
        });
        Ok(())
    }

    fn run(&self, program: &str, args: &[&str], log: &Log) -> io::Result<Child> {
        let mut child = Command::new(std::env::current_exe()?)
            .arg("inside")
            .arg(&self.root)
            .arg(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        if let Some(out) = child.stdout.take() {
            log.follow(out);
        }
        if let Some(out) = child.stderr.take() {
            log.follow(out);
        }
        Ok(child)
    }
}

fn mount_image(image: &Path, at: &Path, read_only: bool) -> io::Result<PathBuf> {
    fs::create_dir_all(at)?;
    let file = OpenOptions::new()
        .read(true)
        .write(!read_only)
        .open(image)?;
    let (_held, device) = sys::loop_device(&file, read_only)?;
    let flags = MsFlags::MS_NOATIME | MsFlags::MS_NOSUID | MsFlags::MS_NODEV | MsFlags::MS_NOEXEC;
    if read_only {
        // As it is: no journal is played back
        mount(
            Some(&device),
            at,
            Some("ext4"),
            flags | MsFlags::MS_RDONLY,
            Some("noload"),
        )?;
    } else {
        mount(Some(&device), at, Some("ext4"), flags, NONE)?;
    }
    Ok(device)
}

/// Becomes one of Google's programs, with only that folder to see.
pub fn inside(root: &Path, program: &str, args: &[String]) -> io::Error {
    if let Err(e) = chroot(root).and_then(|()| std::env::set_current_dir("/")) {
        return e;
    }
    Command::new(program)
        .args(args)
        .env_clear()
        .env("PATH", "/system/bin:/vendor/bin")
        .env(
            "LD_LIBRARY_PATH",
            "/vendor/lib64:/vendor/lib64/hw:/system/lib64",
        )
        .env("ANDROID_ROOT", "/system")
        .env("ANDROID_DATA", "/data")
        .exec()
}

// ---- What the two programs say ----------------------------------------------------------------------

/// Their words can hold the phone's identity, so long numbers are taken out and the rest goes to a file
/// that only root can read and that is gone after a restart.
struct Log {
    lines: Sender<String>,
}

fn scrub(line: &str) -> String {
    let mut out = String::new();
    let mut run = String::new();
    for c in line.chars().chain(['\n']) {
        if c.is_ascii_hexdigit() {
            run.push(c);
            continue;
        }
        if run.len() >= 5 && run.contains(|c: char| c.is_ascii_digit()) {
            out.push('#');
        } else {
            out.push_str(&run);
        }
        run.clear();
        if !c.is_control() {
            out.push(c);
        }
    }
    out
}

/// The boot program tries again and again by itself, with a new power-on each time. The first sign of
/// failure must stop it.
fn failed(line: &str) -> bool {
    line.contains("start boot fail") || (line.contains("ERR! IOCTL_") && line.contains(" fail"))
}

impl Log {
    /// The receiver gets a message when the boot program has failed.
    fn open(room: &Room) -> io::Result<(Self, Receiver<()>)> {
        let (lines, all) = channel::<String>();
        let (fail, failures) = channel();
        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(Path::new(RUN).join("google.log"))?;
        thread::spawn(move || {
            let mut size = 0;
            for line in all {
                if failed(&line) {
                    let _ = fail.send(());
                }
                if size < 1 << 20 {
                    let line = scrub(&line);
                    size += line.len();
                    let _ = writeln!(file, "{line}");
                }
            }
        });
        // Their log library sends here: 11 bytes of header, then the priority, the name and the words
        let socket = UnixDatagram::bind(room.root.join("dev/socket/logdw"))?;
        let to = lines.clone();
        thread::spawn(move || {
            let mut raw = [0; 8192];
            while let Ok(n) = socket.recv(&mut raw) {
                let words = raw.get(12..n).unwrap_or(&[]);
                let words = String::from_utf8_lossy(words).replace('\0', " ");
                if to.send(words).is_err() {
                    return;
                }
            }
        });
        Ok((Self { lines }, failures))
    }

    fn follow(&self, from: impl Read + Send + 'static) {
        let to = self.lines.clone();
        thread::spawn(move || {
            for line in BufReader::new(from).split(b'\n').map_while(Result::ok) {
                if to
                    .send(String::from_utf8_lossy(&line).into_owned())
                    .is_err()
                {
                    return;
                }
            }
        });
    }
}

// ---- Start, watch, stop -----------------------------------------------------------------------------

/// Starts the modem and serves its memory until `stopping` says so. `ready` is called once it runs.
pub fn run(stopping: &dyn Fn(Duration) -> bool, ready: &dyn Fn()) -> io::Result<()> {
    let run = Path::new(RUN);
    fs::create_dir_all(run)?;
    let once = run.join("started");
    if once.exists() {
        return Err(wrong(
            "the modem starts once; restart the phone to start it again",
        ));
    }
    check(&Needs::usual(), false)?;
    let notes = Notes::read(Path::new(STATE), false)?;
    if notes.bad_ends > 0 {
        println!("modem: the phone ended in a hang with the modem on; starting it all the same, this once");
    }
    write_protect()?;
    notes.begin()?;
    let outcome = (|| {
        load_drivers()?;
        let boot = OpenOptions::new().read(true).write(true).open(BOOT)?;
        if state(&boot) != 0 {
            return Err(wrong(
                "the modem is on already, started by something else; restart the phone",
            ));
        }
        let room = Room::build()?;
        room.fill(&fs::read_to_string(SUMS)?)?;
        room.properties()?;
        println!("modem: its memory and firmware are copied and checked");
        Ok((boot, room))
    })();
    let (boot, room) = outcome.inspect_err(|_| notes.end())?; // nothing had power yet
    let (log, failures) = Log::open(&room)?;
    let mut memory_server = room.run("/vendor/bin/rfsd", &[], &log)?;
    if stopping(Duration::from_secs(2)) || memory_server.try_wait()?.is_some() {
        notes.end();
        return Err(wrong("the modem's file server did not stay up"));
    }
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&once)?;
    let started = power_on(&room, &boot, &log, &failures, stopping);
    if let Err(e) = started {
        power_off(&boot);
        // `starting` stays, so the next boot leaves the modem off, unless we were told to stop
        if stopping(Duration::ZERO) {
            notes.end();
        }
        return Err(e);
    }
    notes.running()?;
    println!("modem: running");
    ready();
    let mut crashed = false;
    while !stopping(Duration::from_millis(500)) {
        if let Some(status) = memory_server.try_wait()? {
            power_off(&boot);
            notes.end();
            return Err(wrong(format!("the modem's file server ended ({status})")));
        }
        if !crashed && state(&boot) != RUNNING {
            crashed = true;
            crash(&boot);
        }
    }
    power_off(&boot);
    notes.end();
    Ok(())
}

fn power_on(
    room: &Room,
    boot: &File,
    log: &Log,
    failures: &Receiver<()>,
    stopping: &dyn Fn(Duration) -> bool,
) -> io::Result<()> {
    let args = [
        "-t",
        "s5100sit",
        "-P",
        "by-name/modem_a",
        "-s",
        "2",
        "-o",
        "r",
    ];
    let mut starter = room.run("/vendor/bin/cbd", &args, log)?;
    let end = Instant::now() + Duration::from_secs(120);
    let mut ended = None;
    loop {
        if state(boot) == RUNNING {
            // It has a last step or two after that
            for _ in 0..50 {
                if !matches!(starter.try_wait(), Ok(None)) {
                    return Ok(());
                }
                thread::sleep(Duration::from_millis(100));
            }
            println!("modem: the boot program stays; leaving it");
            return Ok(());
        }
        if failures.try_recv().is_ok() {
            return stop(&mut starter, "the modem did not take its firmware");
        }
        if ended.is_none() && !matches!(starter.try_wait(), Ok(None)) {
            ended = Some(Instant::now());
        }
        if ended.is_some_and(|t: Instant| t.elapsed() > Duration::from_secs(5))
            || Instant::now() > end
        {
            return stop(&mut starter, "the modem did not come up");
        }
        if stopping(Duration::from_millis(100)) {
            return stop(&mut starter, "told to stop during the start");
        }
    }
}

fn stop(starter: &mut Child, why: &str) -> io::Result<()> {
    let _ = starter.kill();
    let _ = starter.wait();
    Err(wrong(why))
}

/// The modem goes off before its memory server does. Waits a few seconds at most: a phone that restarts
/// must not hang on this, and the restart cuts the power anyway.
fn power_off(boot: &File) {
    const ALLOW: &str = "/sys/module/cpif/parameters/allow_poweroff";
    let _ = fs::write(ALLOW, "Y");
    if let Ok(mine) = boot.try_clone() {
        thread::spawn(move || sys::modem_off(&mine));
    }
    let end = Instant::now() + Duration::from_secs(5);
    while state(boot) != 0 && Instant::now() < end {
        thread::sleep(Duration::from_millis(50));
    }
    let _ = fs::write(ALLOW, "N");
    println!(
        "modem: {}",
        if state(boot) == 0 {
            "off"
        } else {
            "did not go off in time"
        }
    );
}

fn crash(boot: &File) {
    let what = match sys::crash_reason(boot) {
        Ok((kind, words)) => format!("{kind}: {}", scrub(&words)),
        Err(e) => format!("no reason given ({e})"),
    };
    println!("modem: IT HAS CRASHED ({what}). Restart the phone to use it again");
    let _ = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(Path::new(STATE).join("crashes.log"))
        .and_then(|mut f| writeln!(f, "{} {what}", crate::store::now()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hang_is_not_repeated() {
        let dir = tempfile::tempdir().unwrap();
        let read = |retry| Notes::read(dir.path(), retry);
        let n = read(false).unwrap();
        n.begin().unwrap();
        assert!(read(false).is_err());
        let n = read(true).unwrap();
        n.begin().unwrap();
        n.running().unwrap();
        // One bad end is let through, the second in a row is not
        let n = read(false).unwrap();
        assert_eq!(n.bad_ends, 1);
        n.begin().unwrap();
        n.running().unwrap();
        assert!(read(false).is_err());
        let n = read(true).unwrap();
        n.begin().unwrap();
        n.running().unwrap();
        n.end();
        assert_eq!(read(false).unwrap().bad_ends, 0);
    }

    #[test]
    fn identities_are_taken_out_of_the_log() {
        assert_eq!(scrub("cbd imei=356938035643809 ok"), "cbd imei=# ok");
        assert_eq!(scrub("id 0a1b2c3d, size 65360 at 12"), "id #, size # at 12");
        assert_eq!(scrub("Power on CP\0"), "Power on CP");
        assert_eq!(scrub("feedface"), "feedface"); // letters alone name nobody
        assert!(failed("ERR! IOCTL_POWER_ON fail"));
        assert!(failed("start boot fail"));
        assert!(!failed("Boot up process done"));
    }
}
