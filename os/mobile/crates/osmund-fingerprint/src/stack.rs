//! Google's services, in a root of their own.
use crate::extract::{Side, APP};
use crate::guard::{self, Phone, Record};
use crate::{fail, props, say, Result};
use rustix::mount::{
    mount, mount_bind, mount_change, mount_remount, MountFlags, MountPropagationFlags,
};
use rustix::process::{kill_process, Pid, Signal};
use std::fs::{self, File};
use std::io::Read;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::os::unix::net::{UnixDatagram, UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// "look" runs only Android's two service managers, which write nothing, and asks Trusty who answers.
const STAGES: [&str; 6] = ["look", "storage", "loader", "keys", "hal", "bridge"];
const PHONE: &str = "google,gs101-raven";
/// The address of the RPMB, the UFS storage's protected area
const RPMB: &str = ":49476";
/// Never Trusty's storage port: a visitor there looks like the storage service arriving.
const PORTS: [&str; 4] = [
    "com.android.trusty.apploader",
    "com.android.trusty.keymaster",
    "com.android.trusty.gatekeeper",
    "com.goodix.fingerprint.test",
];
/// On top of the image's own settings. The light and the touches are our reader's work, and there is no
/// Android display, light sensor or touch service to wait for.
const SETTINGS: &str = "\
ro.property_service.version=2
ro.build.type=user
ro.hardware=raven
ro.boot.hardware.platform=gs101
persist.vendor.udfps.lhbm_controlled_in_hal_supported=false
persist.vendor.udfps.als_feed_forward_supported=false
persist.vendor.udfps.fps_touch_handler_supported=false";
const STORAGE_READY: &str = "ro.vendor.trusty.storage.fs_ready";

fn rpmb(p: &Phone) -> Option<PathBuf> {
    fs::read_dir("/sys/class/scsi_generic")
        .ok()?
        .flatten()
        .find_map(|e| {
            let device = fs::canonicalize(e.path().join("device")).ok()?;
            device
                .to_str()?
                .ends_with(RPMB)
                .then(|| p.dev.join(e.file_name()))
        })
}

fn model() -> String {
    let all = fs::read("/proc/device-tree/compatible").unwrap_or_default();
    String::from_utf8_lossy(all.split(|b| *b == 0).next().unwrap_or_default()).into_owned()
}

/// What each stage needs, and whether it is here.
fn parts(p: &Phone) -> [(&'static str, &'static str, bool); 7] {
    [
        ("phone", "look", model() == PHONE),
        (
            "google_files",
            "look",
            p.files.join("root").is_dir()
                && p.files.join("standins.so").is_file()
                && p.files.join("fp-bridge").is_file(),
        ),
        ("trusty", "look", p.dev.join("trusty-ipc-dev0").exists()),
        ("secure_storage", "storage", rpmb(p).is_some()),
        (
            "app_memory",
            "loader",
            p.dev.join("dma_heap/system").exists(),
        ),
        ("sensor", "hal", p.dev.join("goodix_fp").exists()),
        (
            "panel_light",
            "bridge",
            crate::reader::light_file().is_some(),
        ),
    ]
}

pub fn status(p: &Phone) -> String {
    let mut out: Vec<String> = parts(p)
        .iter()
        .map(|(n, _, here)| format!("\"{n}\": {here}"))
        .collect();
    let (record, problem) = match Record::load(p) {
        Ok(r) => (r, "null".into()),
        Err(e) => (Record::default(), format!("{:?}", e.to_string())),
    };
    out.push(format!("\"copied\": {}", record.has("store")));
    out.push(format!("\"agreed\": {}", record.has("agreed")));
    out.push(format!("\"started_this_boot\": {}", p.started().exists()));
    out.push(format!(
        "\"running\": {}",
        UnixStream::connect(p.run.join("bridge/socket")).is_ok()
    ));
    out.push(format!("\"problem\": {problem}"));
    format!("{{{}}}", out.join(", "))
}

fn stage_number(stage: &str) -> Result<usize> {
    match STAGES.iter().position(|s| *s == stage) {
        Some(n) => Ok(n),
        None => fail(format!("the stages are {}", STAGES[1..].join(", "))),
    }
}

pub fn start(p: &Phone, stage: &str) -> Result<ExitCode> {
    let n = stage_number(stage)?;
    // Before even a driver is loaded. before_storage() has the full checks
    if n > 0 && !Record::load(p)?.has("agreed") {
        return fail(
            "the owner has not agreed to write the secure storage: osmund-fingerprint agree",
        );
    }
    if model() != PHONE {
        return fail("this is only for the Pixel 6 Pro");
    }
    for (module, from) in [("sg", "storage"), ("goodix_fp", "hal")] {
        if n >= stage_number(from)? {
            let _ = Command::new("modprobe").arg(module).status();
        }
    }
    let _ = Command::new("udevadm").args(["settle", "-t", "5"]).status();
    let mut missing = Vec::new();
    for (name, from, here) in parts(p) {
        if !here && n >= stage_number(from)? {
            missing.push(name);
        }
    }
    if !missing.is_empty() {
        return fail(format!("missing: {}", missing.join(", ")));
    }
    if n > 0 {
        guard::before_storage(p)?;
    }
    fs::create_dir_all(&p.run)?;
    fs::set_permissions(&p.run, fs::Permissions::from_mode(0o700))?;
    fs::write(p.run.join("go"), stage)?;
    let me = std::env::current_exe()?;
    // A private view of the disk and of processes. The network stays shared: the sensor's driver reports there
    let why = Command::new("unshare")
        .args([
            "--mount",
            "--propagation",
            "private",
            "--pid",
            "--fork",
            "--kill-child",
        ])
        .args([
            me.as_os_str(),
            "inside".as_ref(),
            me.as_os_str(),
            stage.as_ref(),
        ])
        .exec();
    fail(format!("unshare: {why}"))
}

/// Asks the running services to stop, and returns when they have.
pub fn stop(p: &Phone) -> Result<()> {
    if let Ok(mut s) = UnixStream::connect(p.run.join("control")) {
        let mut nothing = Vec::new();
        s.read_to_end(&mut nothing)?;
    }
    Ok(())
}

// --- the private root ----------------------------------------------------------------------------------

fn bind(from: &Path, to: &Path, readonly: bool) -> Result<()> {
    if from.is_dir() {
        fs::create_dir_all(to)?;
    } else {
        fs::create_dir_all(to.parent().unwrap_or(to))?;
        File::create(to)?;
    }
    mount_bind(from, to).map_err(|e| format!("{}: {e}", from.display()))?;
    if readonly {
        mount_remount(to, MountFlags::BIND | MountFlags::RDONLY, c"")?;
    }
    Ok(())
}

fn fresh(kind: &str, to: &Path, flags: MountFlags, options: &std::ffi::CStr) -> Result<()> {
    fs::create_dir_all(to)?;
    mount(kind, to, kind, flags, options).map_err(|e| format!("{kind}: {e}"))?;
    Ok(())
}

/// Google's files, and only the devices the sensor needs.
fn build_root(p: &Phone, writes: bool) -> Result<PathBuf> {
    let safe = MountFlags::NOSUID | MountFlags::NODEV | MountFlags::NOEXEC;
    let root = p.run.join("root");
    fresh("tmpfs", &root, MountFlags::NOSUID, c"mode=0755")?;
    for d in ["system", "vendor", "apex"] {
        bind(&p.files.join("root").join(d), &root.join(d), true)?;
    }
    for d in [
        "data",
        "tmp",
        "linkerconfig",
        "mnt/vendor/persist",
        "dev/socket",
        "dev/block/by-name",
    ] {
        fs::create_dir_all(root.join(d))?;
    }
    symlink("/system/bin", root.join("bin"))?;
    symlink("/system/etc", root.join("etc"))?;
    fresh("proc", &root.join("proc"), safe, c"")?;
    for f in ["standins.so", "fp-bridge"] {
        bind(&p.files.join(f), &root.join("osmund").join(f), true)?;
    }

    let dev = root.join("dev");
    let shared = [
        "null",
        "zero",
        "full",
        "random",
        "urandom",
        "kmsg",
        "trusty-ipc-dev0",
        "trusty-log0",
        "goodix_fp",
        "dma_heap/system",
    ];
    for n in shared.iter().filter(|n| p.dev.join(n).exists()) {
        bind(&p.dev.join(n), &dev.join(n), false)?;
    }
    fresh(
        "binder",
        &dev.join("binderfs"),
        MountFlags::NOSUID | MountFlags::NOEXEC,
        c"",
    )?;
    for n in ["binder", "hwbinder", "vndbinder"] {
        symlink(format!("binderfs/{n}"), dev.join(n))?;
    }

    let sys = root.join("sys");
    for d in ["devices/system/cpu", "firmware/devicetree", "class/thermal"] {
        let real = Path::new("/sys").join(d);
        if real.is_dir() {
            bind(&real, &sys.join(d), true)?;
        }
    }
    for m in ["trusty_core", "trusty_virtio"] {
        let real = Path::new("/sys/module").join(m);
        if real.is_dir() {
            bind(&real, &sys.join("module").join(m), false)?;
        }
    }

    if writes {
        let Some(rpmb) = rpmb(p) else {
            return fail("the secure storage is not here");
        };
        // Its neighbours reach every partition past all protection, so only this one comes in
        bind(&rpmb, &dev.join("sg-rpmb"), false)?;
        // The service opens the calibration for writing: it gets a copy that is thrown away
        let calibration = p.run.join("mfg_data.img");
        fs::copy(p.calibration(), &calibration)?;
        bind(&calibration, &dev.join("block/by-name/mfg_data"), false)?;
        let data = p.state.join("data");
        for d in [
            "vendor/ss/persist",
            "vendor/fingerprint",
            "vendor/goodix",
            "vendor/tombstones/fingerprint",
            "vendor_de/0/fpdata",
            "vendor/osmund",
        ] {
            fs::create_dir_all(data.join(d))?;
        }
        bind(&data, &root.join("data"), false)?;
        bind(
            &p.state.join("store"),
            &root.join("data/vendor/ss/persist"),
            false,
        )?;
        fs::create_dir_all(p.run.join("bridge"))?;
        bind(&p.run.join("bridge"), &dev.join("socket/osmund"), false)?;
    }
    Ok(root)
}

/// Android's settings and log, which on a phone its init and logd look after.
fn serve_android(root: &Path) -> Result<Arc<Mutex<String>>> {
    let mut all = props::Props::default();
    for f in ["system/build.prop", "vendor/build.prop"] {
        all.set_all(&String::from_utf8_lossy(&fs::read(root.join(f))?))?;
    }
    all.set_all(SETTINGS)?;
    all.publish(&root.join("dev/__properties__"))?;
    let storage = Arc::new(Mutex::new(String::new()));

    let (door, seen) = (
        UnixListener::bind(root.join("dev/socket/property_service"))?,
        storage.clone(),
    );
    std::thread::spawn(move || {
        for s in door.incoming().flatten() {
            match props::serve(s) {
                Ok((name, value)) => {
                    if let Err(e) = all.set(&name, &value) {
                        say(e);
                    }
                    if name == STORAGE_READY {
                        if let Ok(mut s) = seen.lock() {
                            *s = value;
                        }
                    }
                }
                Err(e) => say(e),
            }
        }
    });

    let log = UnixDatagram::bind(root.join("dev/socket/logdw"))?;
    std::thread::spawn(move || {
        let mut b = [0; 8192];
        while let Ok(n) = log.recv(&mut b) {
            if let Some(line) = log_line(&b[..n]) {
                eprintln!("{line}");
            }
        }
    });
    Ok(storage)
}

/// Android's log: which log (0 main, 3 system, 4 crash), thread, time (11 bytes in all), then how serious,
/// tag, 0, text, 0.
pub fn log_line(b: &[u8]) -> Option<String> {
    const LEVELS: &[u8; 9] = b"??VDIWEFS";
    let (head, rest) = b.split_at_checked(11)?;
    let (level, rest) = rest.split_first()?;
    if !matches!(head[0], 0 | 3 | 4) || *level < 4 {
        return None;
    }
    let mut words = rest
        .split(|c| *c == 0)
        .map(|w| String::from_utf8_lossy(w).trim_end().to_string());
    Some(format!(
        "{} {}: {}",
        char::from(*LEVELS.get(usize::from(*level))?),
        words.next()?,
        words.next()?
    ))
}

/// Becomes one of Google's programs. A step of its own, as only a new program can change its root.
pub fn enter(root: &str, side: &str, program: &[&str]) -> Result<ExitCode> {
    let side = if side == "system" {
        Side::System
    } else {
        Side::Vendor
    };
    let libraries: Vec<String> = side.libraries().iter().map(|d| format!("/{d}")).collect();
    rustix::process::chroot(root)?;
    std::env::set_current_dir("/")?;
    let why = Command::new(program[0])
        .args(&program[1..])
        .env_clear()
        .env("PATH", "/system/bin:/vendor/bin")
        .env("ANDROID_ROOT", "/system")
        .env("ANDROID_DATA", "/data")
        .env("LD_LIBRARY_PATH", libraries.join(":"))
        .env("LD_PRELOAD", "/osmund/standins.so")
        .exec();
    fail(format!("{}: {why}", program[0]))
}

// --- running them --------------------------------------------------------------------------------------

struct Services<'a> {
    me: &'a Path,
    root: &'a Path,
    running: Vec<(&'static str, Child)>,
}

impl Services<'_> {
    fn command(&self, side: &str, program: &[&str]) -> Command {
        let mut c = Command::new(self.me);
        c.arg("enter")
            .arg(self.root)
            .arg(side)
            .args(program)
            .stdin(Stdio::null());
        c
    }
    fn start(&mut self, name: &'static str, side: &str, program: &[&str]) -> Result<()> {
        say(format!("starting {name}"));
        self.running
            .push((name, self.command(side, program).spawn()?));
        Ok(())
    }
    fn ended(&mut self) -> Option<&'static str> {
        self.running
            .iter_mut()
            .find_map(|(n, c)| c.try_wait().is_ok_and(|s| s.is_some()).then_some(*n))
    }
    /// Fails if a service ends meanwhile.
    fn wait(&mut self, longest: Duration, mut done: impl FnMut() -> bool) -> Result<bool> {
        let end = Instant::now() + longest;
        while Instant::now() < end {
            if let Some(name) = self.ended() {
                return fail(format!("{name} stopped"));
            }
            if done() {
                return Ok(true);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Ok(false)
    }
}

/// Last started, first stopped, each waited for: so nothing in Trusty is still saving when storage goes.
impl Drop for Services<'_> {
    fn drop(&mut self) {
        while let Some((name, mut child)) = self.running.pop() {
            let pid = i32::try_from(child.id()).ok().and_then(Pid::from_raw);
            let _ = pid.map(|p| kill_process(p, Signal::TERM));
            let end = Instant::now() + Duration::from_secs(5);
            while child.try_wait().is_ok_and(|s| s.is_none()) {
                if Instant::now() > end {
                    say(format!("{name} did not stop by itself"));
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

/// The first process of the private view.
pub fn inside(p: &Phone, me: &Path, stage: &str) -> Result<ExitCode> {
    // Written by start(), after its checks, for one use
    if fs::read_to_string(p.run.join("go")).ok().as_deref() != Some(stage) {
        return fail("use: osmund-fingerprint start");
    }
    fs::remove_file(p.run.join("go"))?;
    let n = stage_number(stage)?;
    if n > 0 && !p.started().exists() {
        return fail("use: osmund-fingerprint start");
    }
    mount_change(
        "/",
        MountPropagationFlags::PRIVATE | MountPropagationFlags::REC,
    )?;
    let root = build_root(p, n > 0)?;
    let storage = serve_android(&root)?;
    let mut s = Services {
        me,
        root: &root,
        running: Vec::new(),
    };
    s.start("servicemanager", "system", &["/system/bin/servicemanager"])?;
    s.start(
        "vndservicemanager",
        "vendor",
        &["/vendor/bin/vndservicemanager", "/dev/vndbinder"],
    )?;
    s.wait(Duration::from_secs(1), || false)?;
    if n == 0 {
        let mut ask = vec!["/osmund/fp-bridge", "ports", "/dev/trusty-ipc-dev0"];
        ask.extend(PORTS);
        let answered = s.command("vendor", &ask).status()?;
        return Ok(if answered.success() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        });
    }

    s.start(
        "storage",
        "vendor",
        &[
            "/vendor/bin/storageproxyd",
            "-d",
            "/dev/trusty-ipc-dev0",
            "-r",
            "/dev/sg-rpmb",
            "-p",
            "/data/vendor/ss",
            "-t",
            "ufs",
        ],
    )?;
    if !s.wait(Duration::from_secs(60), || {
        storage.lock().is_ok_and(|v| *v == "1")
    })? {
        return fail("the secure storage was not ready in time");
    }
    say("the secure storage is ready");
    if n >= 2 {
        let app = format!("/{APP}");
        let mut loader = s
            .command("vendor", &["/vendor/bin/trusty_apploader", &app])
            .spawn()?;
        let mut result = None;
        s.wait(Duration::from_secs(60), || {
            result = loader.try_wait().ok().flatten();
            result.is_some()
        })?;
        if !result.is_some_and(|r| r.success()) {
            let _ = loader.kill();
            return fail("Trusty did not take g6.app");
        }
        say("g6.app is loaded");
    }
    let hw = |name: &str| format!("/vendor/bin/hw/android.hardware.{name}");
    let device = ["--dev", "/dev/trusty-ipc-dev0"];
    if n >= 3 {
        s.start(
            "keymint",
            "vendor",
            &[&hw("security.keymint-service.trusty"), device[0], device[1]],
        )?;
        s.start(
            "gatekeeper",
            "vendor",
            &[&hw("gatekeeper-service.trusty"), device[0], device[1]],
        )?;
    }
    if n >= 4 {
        s.start(
            "fingerprint",
            "vendor",
            &[&hw("biometrics.fingerprint-service.goodix")],
        )?;
    }
    if n >= 5 {
        s.start(
            "bridge",
            "vendor",
            &[
                "/osmund/fp-bridge",
                "/dev/socket/osmund/socket",
                "/data/vendor/osmund",
            ],
        )?;
    }
    s.wait(Duration::from_secs(2), || false)?;
    guard::finished(p);
    say(format!("running: {stage}"));

    let control = p.run.join("control");
    let _ = fs::remove_file(&control);
    let door = UnixListener::bind(&control)?;
    door.set_nonblocking(true)?;
    let mut asker = None;
    const TEN_YEARS: Duration = Duration::from_secs(315_360_000);
    s.wait(TEN_YEARS, || {
        asker = door.accept().ok();
        asker.is_some()
    })?;
    say("stopping");
    drop(s);
    let _ = fs::remove_file(&control);
    Ok(ExitCode::SUCCESS) // whoever asked sees its connection close now
}
