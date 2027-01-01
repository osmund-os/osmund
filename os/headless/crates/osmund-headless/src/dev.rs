//! `osmund-headless dev`: one project folder, worked on in a sandbox, by you or by an agent.
//!
//! No daemon and no container. Bubblewrap gives the program its own view of the machine:
//! - it can write to the project and to a home folder of its own, and to nothing else
//! - your real home folder, keys and other projects are not there at all
//! - it has no network. Its only way out is a proxy on our side that knows which sites are allowed,
//!   and never reaches this computer, the local network or Tailscale
//! - it can't change the files in the project that your own tools run by themselves later (git hooks,
//!   editor tasks, agent settings); see [`GUARDED`]
//!
//! The design follows what Anthropic published about its sandbox-runtime. The code is ours.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::io::{IsTerminal, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use osmund_core::sha256_hex;

use crate::egress::{handle_proxy_client, join_streams, EgressPolicy};
use crate::seccomp;

/// Where a program in the sandbox finds the proxy.
const INSIDE_PORT: u16 = 3128;
const INSIDE_SOCKET: &str = "/run/osmund/proxy.sock";
/// A second way out, for one thing only: what [`ThreadBox::relay`] does with it.
pub const INSIDE_RELAY_PORT: u16 = 3129;
const INSIDE_RELAY: &str = "/run/osmund/relay.sock";
const INSIDE_SELF: &str = "/run/osmund/osmund-headless";
const INSIDE_HOME: &str = "/home/dev";
const INSIDE_PATH: &str = "/home/dev/.local/bin:/run/osmund/tools:/usr/local/bin:/usr/bin:/bin";

/// Sites a project usually needs: code, packages and the big AI services. Anything else is asked
/// for with `--allow`. GitHub is also a place data could be sent, so `--only` starts from nothing.
pub const USUAL_SITES: [&str; 24] = [
    "github.com",
    "*.github.com",
    "*.githubusercontent.com",
    "gitlab.com",
    "codeload.github.com",
    "registry.npmjs.org",
    "registry.yarnpkg.com",
    "nodejs.org",
    "pypi.org",
    "files.pythonhosted.org",
    "crates.io",
    "*.crates.io",
    "static.rust-lang.org",
    "proxy.golang.org",
    "sum.golang.org",
    "rubygems.org",
    "packagist.org",
    "repo.packagist.org",
    "api.anthropic.com",
    "claude.ai",
    "platform.claude.com",
    "api.openai.com",
    "auth.openai.com",
    "chatgpt.com",
];

pub use crate::runs::GUARDED;

/// Folders of the machine itself that are never a project.
const NEVER: [&str; 14] = [
    "/", "/home", "/root", "/etc", "/usr", "/var", "/boot", "/dev", "/proc", "/sys", "/run",
    "/tmp", "/opt", "/mnt",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DevOptions {
    pub folder: PathBuf,
    pub sites: Vec<String>,
    pub offline: bool,
    pub memory_mb: u64,
    pub command: Vec<String>,
}

pub const USAGE: &str = "usage: osmund-headless dev <folder> [--allow <site>]... [--only <site>]... [--offline] [--memory-mb <n>] [-- <command>...]
  Opens a shell, or runs the command, with the folder as the only place it can change.
  --allow   one more site (docs.rs or *.example.com) besides the usual code, package and AI sites
  --only    only these sites
  --offline no sites at all
A folder called share, shared, unshare, join or serve is written ./share.
From another device: dev share, shared, unshare, join";

/// Reads the words after `dev`.
pub fn parse_options(words: &[String]) -> Result<DevOptions, String> {
    let (mut folder, mut allow, mut only, mut offline, mut memory_mb, mut command) =
        (None, Vec::new(), Vec::new(), false, 8192, Vec::new());
    let mut it = words.iter();
    while let Some(w) = it.next() {
        let mut value = || {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{w} needs a value\n{USAGE}"))
        };
        match w.as_str() {
            "--allow" => allow.push(site(&value()?)?),
            "--only" => only.push(site(&value()?)?),
            "--offline" => offline = true,
            "--memory-mb" => {
                memory_mb = value()?
                    .parse()
                    .ok()
                    .filter(|n| *n >= 256)
                    .ok_or("--memory-mb needs a number, 256 or more")?;
            }
            "--" => {
                command = it.cloned().collect();
                break;
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown option {other}\n{USAGE}"))
            }
            other if folder.is_none() => folder = Some(PathBuf::from(other)),
            other => {
                return Err(format!(
                    "unexpected {other}; put the command after --\n{USAGE}"
                ))
            }
        }
    }
    let sites = if only.is_empty() {
        USUAL_SITES
            .iter()
            .map(|s| (*s).to_string())
            .chain(allow)
            .collect()
    } else {
        only.into_iter().chain(allow).collect()
    };
    if command.is_empty() {
        command = vec!["bash".into(), "-l".into()];
    }
    Ok(DevOptions {
        folder: folder.ok_or(USAGE)?,
        sites,
        offline,
        memory_mb,
        command,
    })
}

fn site(name: &str) -> Result<String, String> {
    let bare = name.strip_prefix("*.").unwrap_or(name);
    let fine = bare.contains('.')
        && bare
            .split('.')
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
    if fine {
        Ok(name.to_ascii_lowercase())
    } else {
        Err(format!(
            "'{name}' is not a site name, like docs.rs or *.example.com"
        ))
    }
}

/// The folder itself, once links are followed, if it may be a project: yours, and not one that
/// holds your home folder or lies in a hidden one.
pub fn check_folder(folder: &Path, home: &Path, uid: u32) -> Result<PathBuf, String> {
    let real = fs::canonicalize(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let home = fs::canonicalize(home).map_err(|e| format!("{}: {e}", home.display()))?;
    let meta = fs::metadata(&real).map_err(|e| e.to_string())?;
    if !meta.is_dir() {
        return Err(format!("{} is not a folder", real.display()));
    }
    if home.starts_with(&real) || NEVER.iter().any(|n| real == Path::new(n)) {
        return Err(format!(
            "{} is too much to hand over. Pick a project folder inside it",
            real.display()
        ));
    }
    if meta.uid() != uid {
        return Err(format!("{} belongs to someone else", real.display()));
    }
    if let Ok(rest) = real.strip_prefix(&home) {
        if let Some(Component::Normal(first)) = rest.components().next() {
            // .t3 holds agents' own working copies
            if first.to_string_lossy().starts_with('.') && !rest.starts_with(".t3/worktrees") {
                return Err(format!(
                    "{} is where programs keep their settings and keys, not a project",
                    real.display()
                ));
            }
        }
    }
    if real.to_str().is_none_or(|p| p.contains(['\n', '\0'])) {
        return Err("the folder's name has letters a sandbox can't pass on".into());
    }
    crate::runs::check_tree(&real, false)?;
    Ok(real)
}

/// What to mount again so that nothing in the sandbox can change it. A folder that holds a guarded file is
/// mounted on itself first: a mounted folder can't be renamed away and replaced.
fn guards(project: &Path) -> Result<Vec<(bool, PathBuf)>, String> {
    let (mut out, mut held) = (Vec::new(), BTreeSet::new());
    for name in GUARDED {
        let path = project.join(name);
        let parent = path.parent().filter(|p| *p != project);
        for step in parent.into_iter().chain([path.as_path()]) {
            // A link could point the mount at a file of yours, and show it
            if fs::symlink_metadata(step).is_ok_and(|m| m.is_symlink()) {
                return Err(format!(
                    "{} is a link, so it can't be kept safe. Replace it with a real one first",
                    step.display()
                ));
            }
        }
        if !path.exists() {
            continue;
        }
        if let Some(p) = parent {
            if held.insert(p.to_path_buf()) {
                out.push((false, p.to_path_buf()));
            }
        }
        out.push((true, path));
    }
    // Outer folders first
    out.sort_by_key(|(read_only, p)| (p.components().count(), *read_only));
    Ok(out)
}

fn present(project: &Path) -> BTreeSet<&'static str> {
    GUARDED
        .into_iter()
        .filter(|n| fs::symlink_metadata(project.join(n)).is_ok())
        .collect()
}

/// Everything about this machine the plan depends on, so the plan itself can be tested.
#[derive(Debug, Clone)]
pub struct Place {
    pub project: PathBuf,
    /// The project's own home folder, kept between runs
    pub home: PathBuf,
    /// This run's folder: the proxy's socket and a few small files
    pub run: PathBuf,
    pub own_program: PathBuf,
    /// Programs from your home folder that are lent to the sandbox: (outside, name inside)
    pub tools: Vec<(PathBuf, String)>,
    /// Whole toolchains, read-only at their own place
    pub toolchains: Vec<PathBuf>,
    pub terminal: bool,
    pub filtered: bool,
    /// More to see and not change, at its own place
    pub read: Vec<PathBuf>,
    /// The project can be read and not changed
    pub read_only: bool,
    /// Where to start, if not at the top of the project
    pub start_in: Option<PathBuf>,
    pub relay: bool,
    pub env: Vec<(String, String)>,
}

/// The words for `bwrap`.
pub fn plan(o: &DevOptions, p: &Place) -> Result<Vec<OsString>, String> {
    let mut a: Vec<OsString> = Vec::with_capacity(160);
    let mut add = |words: &[&dyn AsRef<std::ffi::OsStr>]| {
        a.extend(words.iter().map(|w| w.as_ref().to_os_string()))
    };
    add(&[
        &"--unshare-all",
        &"--unshare-user",
        &"--disable-userns",
        &"--die-with-parent",
        &"--clearenv",
        &"--hostname",
        &"osmund-dev",
    ]);
    // Without our filter a program could type into the terminal outside, so then it gets none
    if !p.terminal || !p.filtered {
        add(&[&"--new-session"]);
    }
    add(&[&"--ro-bind", &"/usr", &"/usr"]);
    for (to, at) in [
        ("usr/bin", "/bin"),
        ("usr/sbin", "/sbin"),
        ("usr/lib", "/lib"),
        ("usr/lib64", "/lib64"),
    ] {
        add(&[&"--symlink", &to, &at]);
    }
    for f in [
        "/etc/ssl",
        "/etc/ca-certificates",
        "/etc/alternatives",
        "/etc/ld.so.cache",
        "/etc/ld.so.conf",
        "/etc/ld.so.conf.d",
        "/etc/localtime",
        "/etc/mime.types",
    ] {
        add(&[&"--ro-bind-try", &f, &f]);
    }
    for f in ["passwd", "group", "hosts", "nsswitch.conf"] {
        add(&[&"--ro-bind", &p.run.join(f), &format!("/etc/{f}")]);
    }
    add(&[
        &"--proc",
        &"/proc",
        &"--dev",
        &"/dev",
        &"--tmpfs",
        &"/tmp",
        &"--tmpfs",
        &"/run",
        &"--dir",
        &"/run/osmund/tools",
    ]);
    add(&[&"--bind", &p.home, &INSIDE_HOME]);
    for t in &p.toolchains {
        add(&[&"--ro-bind", t, t]);
    }
    for (from, name) in &p.tools {
        add(&[&"--ro-bind", from, &format!("/run/osmund/tools/{name}")]);
    }
    add(&[&"--ro-bind", &p.own_program, &INSIDE_SELF]);
    // The project keeps its real place, so paths in build output are right outside too
    for path in &p.read {
        add(&[&"--ro-bind", path, path]);
    }
    let how = if p.read_only { "--ro-bind" } else { "--bind" };
    add(&[&how, &p.project, &p.project]);
    for (read_only, path) in guards(&p.project)? {
        let read_only = read_only || p.read_only;
        add(&[
            if read_only { &"--ro-bind" } else { &"--bind" },
            &path,
            &path,
        ]);
    }
    // Everywhere else a write fails, rather than going to a place that is thrown away
    add(&[&"--remount-ro", &"/"]);
    add(&[&"--chdir", p.start_in.as_ref().unwrap_or(&p.project)]);

    let mut path = String::from(INSIDE_PATH);
    let mut set: Vec<(&str, String)> = Vec::new();
    for t in &p.toolchains {
        if t.ends_with(".rustup") {
            set.push(("RUSTUP_HOME", t.display().to_string()));
        } else {
            path = format!("{}:{path}", t.display());
        }
    }
    set.extend([
        ("PATH", path),
        ("HOME", INSIDE_HOME.into()),
        ("USER", "dev".into()),
        ("LOGNAME", "dev".into()),
        ("SHELL", "/bin/bash".into()),
        ("LANG", "C.UTF-8".into()),
        ("TERM", "xterm-256color".into()),
        ("OSMUND_SANDBOX", "dev".into()),
    ]);
    if !o.offline {
        add(&[&"--ro-bind", &p.run.join("proxy.sock"), &INSIDE_SOCKET]);
        let proxy = format!("http://127.0.0.1:{INSIDE_PORT}");
        for k in [
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "http_proxy",
            "https_proxy",
            "ALL_PROXY",
        ] {
            set.push((k, proxy.clone()));
        }
        for k in ["NO_PROXY", "no_proxy"] {
            set.push((k, "localhost,127.0.0.1,::1".into()));
        }
        set.push(("NODE_USE_ENV_PROXY", "1".into()));
    }
    if p.relay {
        add(&[&"--ro-bind", &p.run.join("relay.sock"), &INSIDE_RELAY]);
    }
    set.extend(p.env.iter().map(|(k, v)| (k.as_str(), v.clone())));
    for (k, v) in &set {
        add(&[&"--setenv", k, v]);
    }
    add(&[&"--", &INSIDE_SELF, &"dev-inside"]);
    if o.offline {
        add(&[&"--offline"]);
    }
    add(&[&"--"]);
    a.extend(o.command.iter().map(OsString::from));
    Ok(a)
}

/// Carries a port in the sandbox to a socket of ours.
fn carry(port: u16, socket: &'static str) -> Result<(), String> {
    let port = TcpListener::bind(("127.0.0.1", port)).map_err(|e| format!("the way out: {e}"))?;
    thread::spawn(move || {
        for c in port.incoming().flatten() {
            thread::spawn(move || {
                if let (Ok(out), Ok(from)) = (UnixStream::connect(socket), c.try_clone()) {
                    let _ = join_streams::<TcpStream, UnixStream>(from, &c, &out);
                }
            });
        }
    });
    Ok(())
}

/// `dev-inside`: the first program in the sandbox. Carries the proxy's port to its socket, then runs the command.
pub fn run_inside(words: &[String]) -> Result<ExitCode, String> {
    let split = words
        .iter()
        .position(|w| w == "--")
        .ok_or("dev-inside is started by dev")?;
    let command = &words[split + 1..];
    let first = command.first().ok_or("no command")?;
    if !words[..split].iter().any(|w| w == "--offline") {
        carry(INSIDE_PORT, INSIDE_SOCKET)?;
    }
    if Path::new(INSIDE_RELAY).exists() {
        carry(INSIDE_RELAY_PORT, INSIDE_RELAY)?;
    }
    let done = Command::new(first)
        .args(&command[1..])
        .status()
        .map_err(|e| format!("{first}: {e}"))?;
    Ok(code_of(done))
}

fn code_of(s: std::process::ExitStatus) -> ExitCode {
    use std::os::unix::process::ExitStatusExt;
    let n = s.code().unwrap_or_else(|| 128 + s.signal().unwrap_or(0));
    ExitCode::from(n.clamp(0, 255) as u8)
}

fn private_dir(p: &Path) -> Result<(), String> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(p)
        .map_err(|e| format!("{}: {e}", p.display()))?;
    fs::set_permissions(p, fs::Permissions::from_mode(0o700))
        .map_err(|e| format!("{}: {e}", p.display()))
}

/// This run's folder, gone when the run is over.
struct RunFolder(PathBuf);
impl Drop for RunFolder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `dev`: the outside half.
pub fn run(words: &[String]) -> Result<ExitCode, String> {
    match words.first().map(String::as_str) {
        Some("share") => return crate::link::share(&words[1..]),
        Some("shared") => return crate::link::shared(),
        Some("unshare") => return crate::link::unshare(&words[1..]),
        Some("projects") => return crate::link::projects(&words[1..]),
        Some("join") => return crate::link::join(&words[1..]),
        Some("serve") => return crate::link::serve(),
        _ => {}
    }
    let o = parse_options(words)?;
    let home = PathBuf::from(std::env::var_os("HOME").ok_or("HOME is not set")?);
    let uid = fs::metadata("/proc/self").map_err(|e| e.to_string())?.uid();
    if uid == 0 {
        return Err("not as root: the sandbox is for your own account".into());
    }
    let project = check_folder(&o.folder, &home, uid)?;

    let name = sha256_hex(project.to_string_lossy().as_bytes());
    let kept = home.join(".local/share/osmund/dev").join(&name[..16]);
    private_dir(&kept.join("home"))?;
    fs::write(kept.join("project"), format!("{}\n", project.display()))
        .map_err(|e| e.to_string())?;
    let (tools, toolchains) = lent(&home);
    start(o, project, &kept, uid, tools, toolchains, Extra::default())
}

type Relay = Arc<dyn Fn(UnixStream) + Send + Sync>;

/// What only [`run_thread`] asks for.
#[derive(Default)]
struct Extra {
    read: Vec<PathBuf>,
    read_only: bool,
    start_in: Option<PathBuf>,
    env: Vec<(String, String)>,
    relay: Option<Relay>,
}

/// One run of an AI thread on its own copy of a project: the same sandbox, started by a program of ours
/// (`osmund-hub-link`) instead of by you at a terminal.
pub struct ThreadBox {
    /// The thread's copy. Unlike a folder you name yourself, it may lie in a hidden folder
    pub folder: PathBuf,
    pub start_in: Option<PathBuf>,
    /// Kept between the thread's runs, and holds its home folder
    pub kept: PathBuf,
    pub read: Vec<PathBuf>,
    pub read_only: bool,
    /// Programs to lend: (outside, name inside)
    pub tools: Vec<(PathBuf, String)>,
    pub env: Vec<(String, String)>,
    pub sites: Vec<String>,
    /// Gets every connection made to [`INSIDE_RELAY_PORT`]
    pub relay: Option<Relay>,
    pub command: Vec<String>,
}

/// The caller's own program has to hand `dev-inside` on to [`run_inside`].
pub fn run_thread(t: ThreadBox) -> Result<ExitCode, String> {
    let home = PathBuf::from(std::env::var_os("HOME").ok_or("HOME is not set")?);
    let home = fs::canonicalize(home).map_err(|e| e.to_string())?;
    let uid = fs::metadata("/proc/self").map_err(|e| e.to_string())?.uid();
    let real = |p: &Path| fs::canonicalize(p).map_err(|e| format!("{}: {e}", p.display()));
    let project = real(&t.folder)?;
    if uid == 0
        || !project.is_dir()
        || home.starts_with(&project)
        || NEVER.iter().any(|n| project == Path::new(n))
        || fs::metadata(&project).map_err(|e| e.to_string())?.uid() != uid
    {
        return Err(format!("{} can't be a thread's folder", project.display()));
    }
    private_dir(&t.kept.join("home"))?;
    let extra = Extra {
        read: t.read.iter().map(|p| real(p)).collect::<Result<_, _>>()?,
        read_only: t.read_only,
        start_in: t.start_in.as_deref().map(real).transpose()?,
        env: t.env,
        relay: t.relay,
    };
    if extra
        .start_in
        .as_ref()
        .is_some_and(|d| !d.starts_with(&project))
    {
        return Err("the folder to start in lies outside the project".into());
    }
    let o = DevOptions {
        folder: project.clone(),
        sites: t.sites,
        offline: false,
        memory_mb: 8192,
        command: t.command,
    };
    start(o, project, &t.kept, uid, t.tools, Vec::new(), extra)
}

fn start(
    o: DevOptions,
    project: PathBuf,
    kept: &Path,
    uid: u32,
    tools: Vec<(PathBuf, String)>,
    toolchains: Vec<PathBuf>,
    extra: Extra,
) -> Result<ExitCode, String> {
    // One at a time: a sandbox still running could swap a guarded file between our look and the mount
    let lock = fs::File::create(kept.join("lock")).map_err(|e| e.to_string())?;
    lock.try_lock()
        .map_err(|_| format!("{} is already open in a sandbox", project.display()))?;

    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_dir());
    let runtime = runtime.ok_or("XDG_RUNTIME_DIR is not set; sign in as yourself first")?;
    let run = RunFolder(runtime.join(format!("osmund-dev-{}", std::process::id())));
    private_dir(&run.0)?;
    for (f, text) in [
        ("passwd", format!("root:x:0:0:root:/root:/usr/sbin/nologin\ndev:x:{uid}:{uid}:dev:{INSIDE_HOME}:/bin/bash\nnobody:x:65534:65534:nobody:/nonexistent:/usr/sbin/nologin\n")),
        ("group", format!("root:x:0:\ndev:x:{uid}:\nnogroup:x:65534:\n")),
        ("hosts", "127.0.0.1 localhost osmund-dev\n::1 localhost\n".to_string()),
        ("nsswitch.conf", "passwd: files\ngroup: files\nhosts: files\n".to_string()),
    ] {
        fs::write(run.0.join(f), text).map_err(|e| e.to_string())?;
    }

    let refused = Arc::new(Mutex::new(BTreeSet::new()));
    if !o.offline {
        let door =
            UnixListener::bind(run.0.join("proxy.sock")).map_err(|e| format!("the proxy: {e}"))?;
        let policy = Arc::new(EgressPolicy {
            allowed_domains: o.sites.clone(),
            ..EgressPolicy::default()
        });
        let refused = Arc::clone(&refused);
        thread::spawn(move || {
            for mut c in door.incoming().flatten() {
                let (policy, refused) = (Arc::clone(&policy), Arc::clone(&refused));
                thread::spawn(move || {
                    if let Ok(Some(host)) = handle_proxy_client(&mut c, &policy) {
                        if let Ok(mut r) = refused.lock() {
                            if r.len() < 50 {
                                r.insert(host);
                            }
                        }
                    }
                });
            }
        });
    }

    if let Some(relay) = &extra.relay {
        let door =
            UnixListener::bind(run.0.join("relay.sock")).map_err(|e| format!("the relay: {e}"))?;
        let relay = Arc::clone(relay);
        thread::spawn(move || {
            for c in door.incoming().flatten() {
                let relay = Arc::clone(&relay);
                thread::spawn(move || relay(c));
            }
        });
    }

    let filter = seccomp::filter(std::env::consts::ARCH);
    let filter_file = run.0.join("calls.bpf");
    if let Some(f) = &filter {
        fs::write(&filter_file, f).map_err(|e| e.to_string())?;
    }
    let place = Place {
        project: project.clone(),
        home: kept.join("home"),
        run: run.0.clone(),
        own_program: std::env::current_exe().map_err(|e| e.to_string())?,
        tools,
        toolchains,
        terminal: std::io::stdin().is_terminal(),
        filtered: filter.is_some(),
        read: extra.read,
        read_only: extra.read_only,
        start_in: extra.start_in,
        relay: extra.relay.is_some(),
        env: extra.env,
    };
    let before = present(&project);
    let args = plan(&o, &place)?;

    // The shell only opens the filter as file 9. bwrap starts with an empty environment, because it stays
    // in the sandbox as process 1, where /proc/1/environ would show ours.
    let script = if filter.is_some() {
        "exec 9<\"$1\"; shift; exec env -i PATH=/usr/bin:/bin bwrap --seccomp 9 \"$@\""
    } else {
        "shift; exec env -i PATH=/usr/bin:/bin bwrap \"$@\""
    };
    let limited = Command::new("systemd-run")
        .args(["--user", "--scope", "--quiet", "--", "true"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    let mut c = if limited {
        let mut c = Command::new("systemd-run");
        c.args(["--user", "--scope", "--quiet", "--collect"])
            .arg(format!("--property=MemoryMax={}M", o.memory_mb))
            .args([
                "--property=MemorySwapMax=1G",
                "--property=TasksMax=4096",
                "--property=CPUWeight=50",
                "--",
                "sh",
            ]);
        c
    } else {
        eprintln!("osmund dev: no memory limit, because systemd isn't running for you");
        Command::new("sh")
    };
    c.args(["-c", script, "osmund-dev"])
        .arg(&filter_file)
        .args(&args);
    if place.terminal {
        let sites = if o.offline {
            "no internet".to_string()
        } else {
            format!("{} allowed sites", o.sites.len())
        };
        eprintln!(
            "osmund dev: {} in a sandbox, {sites}. Leave with exit.",
            project.display()
        );
    }
    let status = c
        .status()
        .map_err(|e| format!("could not start the sandbox: {e}"))?;

    let mut say = std::io::stderr().lock();
    if let Ok(r) = refused.lock() {
        if !r.is_empty() {
            let _ = writeln!(
                say,
                "osmund dev: refused {}. Add --allow <site> for one you trust.",
                r.iter().cloned().collect::<Vec<_>>().join(", ")
            );
        }
    }
    let new: Vec<_> = present(&project).difference(&before).copied().collect();
    if !new.is_empty() {
        let _ = writeln!(say, "osmund dev: look at these before you use the project outside, because your own tools run them: {}", new.join(", "));
    }
    Ok(code_of(status))
}

/// Tools in your home folder that hold no secrets: single programs, and the Rust and Bun toolchains.
fn lent(home: &Path) -> (Vec<(PathBuf, String)>, Vec<PathBuf>) {
    let mut tools = Vec::new();
    for name in ["claude", "uv", "deno", "gh", "just"] {
        if let Ok(p) = fs::canonicalize(home.join(".local/bin").join(name)) {
            if p.is_file() {
                tools.push((p, name.to_string()));
            }
        }
    }
    let chains = [".rustup", ".cargo/bin", ".bun/bin"]
        .iter()
        .map(|d| home.join(d))
        .filter(|p| p.is_dir())
        .collect();
    (tools, chains)
}

/// One short job on files we don't trust, such as git on what an AI wrote: no network at all, no home folder, and
/// only what is named here. What it prints is all that comes out.
pub struct SmallBox<'a> {
    pub read: &'a [&'a Path],
    pub write: &'a [&'a Path],
    /// Folders in those that are empty inside
    pub hide: &'a [&'a Path],
    pub env: &'a [(&'a str, String)],
    /// For `sh`
    pub script: &'a str,
    /// A private folder of the caller's, for the filter file
    pub scratch: &'a Path,
}

/// Longest answer of a [`SmallBox`]
pub const MOST_ANSWER: u64 = 96 * 1024 * 1024;

pub fn small_box(b: &SmallBox) -> Result<Vec<u8>, String> {
    const LONGEST: Duration = Duration::from_secs(600);
    let mut a: Vec<OsString> = Vec::new();
    let mut add = |words: &[&dyn AsRef<std::ffi::OsStr>]| {
        a.extend(words.iter().map(|w| w.as_ref().to_os_string()))
    };
    add(&[
        &"--unshare-all",
        &"--unshare-user",
        &"--disable-userns",
        &"--die-with-parent",
        &"--new-session",
        &"--clearenv",
        &"--ro-bind",
        &"/usr",
        &"/usr",
    ]);
    for (to, at) in [
        ("usr/bin", "/bin"),
        ("usr/sbin", "/sbin"),
        ("usr/lib", "/lib"),
        ("usr/lib64", "/lib64"),
    ] {
        add(&[&"--symlink", &to, &at]);
    }
    for f in ["/etc/ld.so.cache", "/etc/alternatives"] {
        add(&[&"--ro-bind-try", &f, &f]);
    }
    add(&[&"--proc", &"/proc", &"--dev", &"/dev", &"--tmpfs", &"/tmp"]);
    for p in b.read {
        add(&[&"--ro-bind", p, p]);
    }
    for p in b.write {
        add(&[&"--bind", p, p]);
    }
    for p in b.hide {
        add(&[&"--tmpfs", p]);
    }
    add(&[&"--remount-ro", &"/", &"--chdir", &"/"]);
    for (k, v) in [
        ("PATH", "/usr/bin:/bin"),
        ("HOME", "/nonexistent"),
        ("LC_ALL", "C"),
    ] {
        add(&[&"--setenv", &k, &v]);
    }
    for (k, v) in b.env {
        add(&[&"--setenv", k, v]);
    }
    add(&[&"--", &"sh", &"-euc", &b.script]);

    let filter = seccomp::filter(std::env::consts::ARCH);
    let filter_file = b.scratch.join("calls.bpf");
    let script = if let Some(f) = &filter {
        fs::write(&filter_file, f).map_err(|e| e.to_string())?;
        "exec 9<\"$1\"; shift; exec env -i PATH=/usr/bin:/bin bwrap --seccomp 9 \"$@\""
    } else {
        "shift; exec env -i PATH=/usr/bin:/bin bwrap \"$@\""
    };
    let mut c = Command::new("sh")
        .args(["-c", script, "osmund-box"])
        .arg(&filter_file)
        .args(&a)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("could not start the sandbox: {e}"))?;
    let read = |from: Option<Box<dyn std::io::Read + Send>>, most: u64| {
        thread::spawn(move || {
            let mut v = Vec::new();
            if let Some(f) = from {
                let _ = std::io::Read::read_to_end(&mut std::io::Read::take(f, most + 1), &mut v);
            }
            v
        })
    };
    let out = read(c.stdout.take().map(|o| Box::new(o) as _), MOST_ANSWER);
    let err = read(c.stderr.take().map(|o| Box::new(o) as _), 64 * 1024);
    let until = Instant::now() + LONGEST;
    let status = loop {
        match c.try_wait().map_err(|e| e.to_string())? {
            Some(s) => break s,
            // A reader that stopped at its limit leaves the job waiting to write
            None if Instant::now() < until && !out.is_finished() => {
                thread::sleep(Duration::from_millis(5))
            }
            None if Instant::now() < until => {
                thread::sleep(Duration::from_millis(200));
                if let Some(s) = c.try_wait().map_err(|e| e.to_string())? {
                    break s;
                }
                let _ = c.kill();
                let _ = c.wait();
                return Err("there is too much to handle".into());
            }
            None => {
                let _ = c.kill();
                let _ = c.wait();
                return Err("it took too long".into());
            }
        }
    };
    let out = out.join().unwrap_or_default();
    let err = err.join().unwrap_or_default();
    if out.len() as u64 > MOST_ANSWER {
        return Err("there is too much to handle".into());
    }
    if !status.success() {
        let words = String::from_utf8_lossy(&err);
        let last = words
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("no reason given");
        return Err(last.chars().filter(|c| !c.is_control()).take(300).collect());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_string).collect()
    }
    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("osmund-dev-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        fs::canonicalize(d).unwrap()
    }

    #[test]
    fn options() {
        let o = parse_options(&words("shop --allow docs.rs -- npm test --watch")).unwrap();
        assert_eq!(o.command, words("npm test --watch"));
        assert!(
            o.sites.contains(&"docs.rs".to_string()) && o.sites.contains(&"crates.io".to_string())
        );
        assert_eq!(
            parse_options(&words("shop --only docs.rs")).unwrap().sites,
            ["docs.rs"]
        );
        for bad in [
            "",
            "a b",
            "a --allow *",
            "a --allow http://x.com",
            "a --allow x..com",
            "a --memory-mb 5",
            "a --open",
            "a --allow",
        ] {
            assert!(parse_options(&words(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn folders_that_are_not_projects() {
        let home = scratch("folders");
        let uid = fs::metadata(&home).unwrap().uid();
        for d in ["code/shop", ".ssh", ".config/app", ".t3/worktrees/x"] {
            fs::create_dir_all(home.join(d)).unwrap();
        }
        std::os::unix::fs::symlink(home.join(".ssh"), home.join("code/keys")).unwrap();
        let ok = |d: &str| check_folder(&home.join(d), &home, uid).is_ok();
        assert!(ok("code/shop") && ok(".t3/worktrees/x"));
        assert!(!ok("") && !ok(".ssh") && !ok(".config/app"));
        assert!(!ok("code/keys"), "a link to a hidden folder is that folder");
        assert!(!ok("code/shop/../../.ssh") && !ok("nowhere"));
        assert!(check_folder(home.parent().unwrap(), &home, uid).is_err());
        assert!(check_folder(&home.join("code/shop"), &home, uid + 1).is_err());
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn guarded_files_and_the_folders_that_hold_them() {
        let p = scratch("guards");
        fs::create_dir_all(p.join(".git/hooks")).unwrap();
        fs::write(p.join(".git/config"), "").unwrap();
        fs::write(p.join(".mcp.json"), "").unwrap();
        let g: Vec<_> = guards(&p)
            .unwrap()
            .into_iter()
            .map(|(ro, f)| (ro, f.strip_prefix(&p).unwrap().display().to_string()))
            .collect();
        assert_eq!(
            g[0],
            (false, ".git".into()),
            "the folder is mounted before what is in it"
        );
        for f in [".git/hooks", ".git/config", ".mcp.json"] {
            assert!(g.contains(&(true, f.into())), "{f}");
        }
        fs::remove_file(p.join(".mcp.json")).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", p.join(".mcp.json")).unwrap();
        assert!(guards(&p).is_err(), "a link could show a file of yours");
        fs::remove_dir_all(p).unwrap();
    }
}
