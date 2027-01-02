//! Android itself, as far as the installer needs it. The real one is the sandbox; tests have a stand-in.

use crate::network::{self, Allowed};
use crate::{problem, Problem, Result};
use std::collections::BTreeSet;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub trait Android: Send + Sync {
    /// Is there an Android system on this phone at all?
    fn there(&self) -> bool;
    fn up(&self) -> bool;
    /// Whether Android is booted and held frozen in RAM (0% CPU, ready for instant thaw).
    fn frozen(&self) -> bool {
        false
    }
    /// Starts it, and waits until it is ready.
    fn start(&self) -> Result<()>;
    /// Freezes the running Android container in RAM.
    fn freeze(&self) -> Result<()> {
        Ok(())
    }
    /// Thaws a frozen Android container so it resumes immediately.
    fn thaw(&self) -> Result<()> {
        Ok(())
    }
    fn stop(&self) -> Result<()>;
    /// Installs packages that belong together. `told` hears how many bytes are across.
    fn install(&self, files: &[PathBuf], told: &mut dyn FnMut(u64)) -> Result<()>;
    fn uninstall(&self, package: &str, keep_data: bool) -> Result<()>;
    /// The user number Android gave it, if it is installed.
    fn user(&self, package: &str) -> Option<u32>;
    fn permit(&self, package: &str, permission: &str, yes: bool);
    /// Who may use the internet from now on, by user number.
    fn internet(&self, _allowed: BTreeSet<u32>) {}
    /// Opens it in a window of its own.
    fn open(&self, package: &str) -> Result<()>;
    fn end(&self, package: &str) -> Result<()>;
    fn clear(&self, package: &str) -> Result<()>;
    /// Done now and then while it is up: keeps our file server on top, should Android start its own anew.
    fn look_after(&self) {}
    /// Whether any of its programs runs.
    fn runs(&self, package: &str) -> bool;
}

const SHELL: u32 = 2000;
const SYSTEM: u32 = 1000;

pub struct Boxed {
    pub tool: PathBuf,
    pub image: PathBuf,
    pub data: PathBuf,
    pub window: PathBuf,
    pub files: PathBuf,
    /// What the first program in it is, with its arguments. It depends on the image.
    pub first: Vec<String>,
    pub running: Mutex<Option<Child>>,
    /// True once `sys.boot_completed=1` has been observed for the current container instance.
    pub booted: AtomicBool,
    pub base: u32,
    pub allowed: Allowed,
}

const NAME: &str = "android";
/// Where the different kinds of Android programs find the storage of the first user.
const STORAGE: [&str; 4] = [
    "/mnt/user/0/emulated",
    "/mnt/installer/0/emulated",
    "/mnt/androidwritable/0/emulated",
    "/mnt/pass_through/0/emulated",
];
/// The very first start makes all its data, which takes minutes on a busy machine.
const LONGEST_START: Duration = Duration::from_secs(900);

fn failed(e: impl std::fmt::Display) -> Problem {
    Problem {
        error: "failed",
        message: e.to_string(),
    }
}

impl Boxed {
    fn alive(&self) -> bool {
        let mut running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        let up = running
            .as_mut()
            .is_some_and(|c| matches!(c.try_wait(), Ok(None)));
        if !up {
            self.booted.store(false, Ordering::Release);
        }
        up
    }

    fn inside(&self, user: u32, args: &[&str]) -> Command {
        let mut c = Command::new(&self.tool);
        c.args(["enter", NAME, &user.to_string(), "--"])
            .args(args)
            .stdin(Stdio::null());
        c
    }

    fn first(&self) -> Result<i32> {
        let o = Command::new(&self.tool)
            .args(["first", NAME])
            .output()
            .map_err(failed)?;
        String::from_utf8_lossy(&o.stdout)
            .trim()
            .parse()
            .map_err(|_| failed("Android is not running"))
    }

    fn now_allowed(&self) -> BTreeSet<u32> {
        self.allowed
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn cover(&self) -> std::result::Result<(), String> {
        let mut c = Command::new(&self.tool);
        let o = c
            .args(["place", NAME])
            .arg(&self.files)
            .args(STORAGE)
            .output()
            .map_err(|e| e.to_string())?;
        if o.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&o.stderr).trim().into())
        }
    }

    /// Puts our file server where Android shows apps their storage. No app is opened before this.
    fn our_files(&self) -> Result<()> {
        let end = Instant::now() + Duration::from_secs(90);
        while let Err(e) = self.cover() {
            if Instant::now() > end {
                let _ = self.stop();
                return problem(
                    "android-not-ready",
                    format!("The storage for apps did not start: {e}"),
                );
            }
            // Android mounts its own a moment after it says that it is ready, and ours has to be on top
            std::thread::sleep(Duration::from_millis(500));
        }
        Ok(())
    }

    /// Runs one of Android's commands and gives back what it said.
    fn ask(&self, user: u32, args: &[&str]) -> Result<String> {
        let o = self.inside(user, args).output().map_err(failed)?;
        let said =
            String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr);
        if o.status.success() {
            Ok(said)
        } else {
            problem("failed", said.trim().to_string())
        }
    }
}

/// Android's answer when it did not install, in our words.
pub fn why(said: &str) -> Problem {
    const KNOWN: &[(&str, &str, &str)] = &[
        (
            "UPDATE_INCOMPATIBLE",
            "other-signer",
            "This is not from the maker of the installed app, so it was not installed.",
        ),
        ("VERSION_DOWNGRADE", "older", "The installed one is newer."),
        (
            "INSUFFICIENT_STORAGE",
            "no-space",
            "There is not enough room on the phone.",
        ),
        (
            "NO_MATCHING_ABIS",
            "not-for-this-phone",
            "It is for another kind of processor.",
        ),
        (
            "OLDER_SDK",
            "not-for-this-phone",
            "It needs a newer Android than this phone has.",
        ),
        (
            "DEPRECATED_SDK",
            "not-for-this-phone",
            "It was made for an Android so old that it is no longer safe to run.",
        ),
        (
            "PARSE_FAILED_NO_CERTIFICATES",
            "bad-apk",
            "Its signature is not right, so somebody may have changed it. It was not installed.",
        ),
        ("PARSE_FAILED", "bad-apk", "This file is damaged."),
        ("INVALID_APK", "bad-apk", "This file is damaged."),
    ];
    let k = KNOWN.iter().find(|k| said.contains(k.0));
    k.map_or_else(
        || failed(format!("Android did not install it: {}", said.trim())),
        |k| Problem {
            error: k.1,
            message: k.2.into(),
        },
    )
}

impl Android for Boxed {
    fn there(&self) -> bool {
        self.image.join("system").is_dir()
    }

    fn up(&self) -> bool {
        if !self.alive() || self.frozen() {
            return false;
        }
        if self.booted.load(Ordering::Acquire) {
            return true;
        }
        let ready = self
            .ask(SHELL, &["/system/bin/getprop", "sys.boot_completed"])
            .is_ok_and(|s| s.trim() == "1");
        if ready {
            self.booted.store(true, Ordering::Release);
        }
        ready
    }

    fn frozen(&self) -> bool {
        self.alive()
            && self.booted.load(Ordering::Acquire)
            && osmund_android_sandbox::cgroup::Group::named(NAME).is_ok_and(|g| g.is_frozen())
    }

    fn freeze(&self) -> Result<()> {
        if !self.alive() {
            return problem("android-not-ready", "Android is not running.");
        }
        osmund_android_sandbox::cgroup::Group::named(NAME)
            .map_err(failed)?
            .freeze(true)
            .map_err(failed)
    }

    fn thaw(&self) -> Result<()> {
        if !self.alive() {
            return problem("android-not-ready", "Android is not running.");
        }
        osmund_android_sandbox::cgroup::Group::named(NAME)
            .map_err(failed)?
            .freeze(false)
            .map_err(failed)
    }

    fn start(&self) -> Result<()> {
        if self.frozen() {
            return self.thaw();
        }
        if self.up() {
            return Ok(());
        }
        {
            let mut running = self.running.lock().unwrap_or_else(|e| e.into_inner());
            if running
                .as_mut()
                .is_none_or(|c| !matches!(c.try_wait(), Ok(None)))
            {
                self.booted.store(false, Ordering::Release);
                let mut c = Command::new(&self.tool);
                c.args(["run", NAME, "--memory", "5000", "--image"])
                    .arg(&self.image)
                    .arg("--data")
                    .arg(&self.data);
                c.arg("--window")
                    .arg(&self.window)
                    .args(["--device", "/dev/fuse:0", "--network", "phone", "--"])
                    .args(&self.first);
                *running = Some(c.stdin(Stdio::null()).spawn().map_err(failed)?);
            }
        }
        let end = Instant::now() + LONGEST_START;
        while !self.up() {
            if Instant::now() > end || !self.alive() {
                return problem("android-not-ready", "Android did not start.");
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        self.our_files()?;
        // An app without internet is better than no app
        if let Err(e) = self
            .first()
            .and_then(|pid| network::connect(pid, self.base, &self.now_allowed()))
        {
            eprintln!("android-apps: {}", e.message);
        }
        Ok(())
    }

    fn stop(&self) -> Result<()> {
        self.booted.store(false, Ordering::Release);
        let _ = Command::new(&self.tool).args(["stop", NAME]).status();
        if let Some(mut c) = self
            .running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            let _ = c.wait();
        }
        Ok(())
    }

    fn install(&self, files: &[PathBuf], told: &mut dyn FnMut(u64)) -> Result<()> {
        let size = |f: &Path| f.metadata().map(|m| m.len()).map_err(failed);
        let all = files.iter().map(|f| size(f)).sum::<Result<u64>>()?;
        // No Google store is pretended: Android is told that this phone's own installer did it
        let made = self.ask(
            SHELL,
            &[
                "/system/bin/cmd",
                "package",
                "install-create",
                "-r",
                "-S",
                &all.to_string(),
            ],
        )?;
        let session = made
            .split(['[', ']'])
            .nth(1)
            .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
            .ok_or_else(|| why(&made))?
            .to_string();
        let r = (|| {
            let mut across = 0;
            for (i, f) in files.iter().enumerate() {
                let (n, name) = (size(f)?.to_string(), format!("{i}.apk"));
                let mut c = self.inside(
                    SHELL,
                    &[
                        "/system/bin/cmd",
                        "package",
                        "install-write",
                        "-S",
                        &n,
                        &session,
                        &name,
                        "-",
                    ],
                );
                let mut c = c
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .map_err(failed)?;
                let (mut from, mut to) = (
                    File::open(f).map_err(failed)?,
                    c.stdin.take().expect("just asked for"),
                );
                let mut b = vec![0; 1 << 20];
                loop {
                    let n = from.read(&mut b).map_err(failed)?;
                    if n == 0 || to.write_all(&b[..n]).is_err() {
                        break;
                    }
                    across += n as u64;
                    told(across);
                }
                drop(to);
                let o = c.wait_with_output().map_err(failed)?;
                let said = String::from_utf8_lossy(&o.stdout).into_owned()
                    + &String::from_utf8_lossy(&o.stderr);
                if !said.contains("Success") {
                    return Err(why(&said));
                }
            }
            let said = self
                .ask(
                    SHELL,
                    &["/system/bin/cmd", "package", "install-commit", &session],
                )
                .map_err(|e| why(&e.message))?;
            if said.contains("Success") {
                Ok(())
            } else {
                Err(why(&said))
            }
        })();
        if r.is_err() {
            let _ = self.ask(
                SHELL,
                &["/system/bin/cmd", "package", "install-abandon", &session],
            );
        }
        r
    }

    fn uninstall(&self, package: &str, keep_data: bool) -> Result<()> {
        let mut a = vec!["/system/bin/cmd", "package", "uninstall"];
        if keep_data {
            a.push("-k");
        }
        a.push(package);
        self.ask(SHELL, &a).map(drop)
    }

    fn user(&self, package: &str) -> Option<u32> {
        let said = self
            .ask(
                SHELL,
                &[
                    "/system/bin/cmd",
                    "package",
                    "list",
                    "packages",
                    "-U",
                    package,
                ],
            )
            .ok()?;
        said.lines().find_map(|l| {
            l.strip_prefix(&format!("package:{package} uid:"))?
                .trim()
                .parse()
                .ok()
        })
    }

    fn permit(&self, package: &str, permission: &str, yes: bool) {
        // Not every one can be changed in every Android, and then nothing is lost: we decide outside too
        let _ = self.ask(
            SHELL,
            &[
                "/system/bin/cmd",
                "package",
                if yes { "grant" } else { "revoke" },
                package,
                permission,
            ],
        );
    }

    fn internet(&self, allowed: BTreeSet<u32>) {
        *self.allowed.lock().unwrap_or_else(|e| e.into_inner()) = allowed.clone();
        if let Err(e) = self
            .first()
            .and_then(|pid| network::rules(pid, self.base, &allowed))
        {
            eprintln!("android-apps: {}", e.message);
        }
    }

    fn open(&self, package: &str) -> Result<()> {
        self.ask(SYSTEM, &["/osmund/osmund-guest", "open", package])
            .map(drop)
    }

    fn end(&self, package: &str) -> Result<()> {
        self.ask(
            SHELL,
            &["/system/bin/cmd", "activity", "force-stop", package],
        )
        .map(drop)
    }

    fn clear(&self, package: &str) -> Result<()> {
        self.ask(SHELL, &["/system/bin/cmd", "package", "clear", package])
            .map(drop)
    }

    fn look_after(&self) {
        if self.up() {
            let _ = self.cover();
        }
    }

    fn runs(&self, package: &str) -> bool {
        self.ask(SHELL, &["/system/bin/pidof", package])
            .is_ok_and(|s| !s.trim().is_empty())
    }
}
