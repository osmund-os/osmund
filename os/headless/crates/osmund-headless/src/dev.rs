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

use osmund_core::sha256_hex;

use crate::egress::{handle_proxy_client, join_streams, EgressPolicy};
use crate::seccomp;

/// Where a program in the sandbox finds the proxy.
const INSIDE_PORT: u16 = 3128;
const INSIDE_SOCKET: &str = "/run/osmund/proxy.sock";
/// A second way out, for one thing only: what [`ThreadBox::relay`] does with it.
pub const INSIDE_RELAY_PORT: u16 = 3129;
const INSIDE_RELAY: &str = "/run/osmund/relay.sock";
const INSIDE_DESKTOP_MCP_SOCK: &str = "/run/osmund/osmund-desktop-mcp.sock";
const INSIDE_SELF: &str = "/run/osmund/osmund-headless";
const INSIDE_HOME: &str = "/home/dev";
const INSIDE_PATH: &str = "/run/osmund/tools:/usr/local/bin:/usr/bin:/bin:/home/dev/.local/bin";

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
    pub desktop: bool,
    pub memory_mb: u64,
    pub command: Vec<String>,
}

pub const USAGE: &str = "usage: osmund-headless dev <folder> [--allow <site>]... [--only <site>]... [--offline] [--desktop] [--memory-mb <n>] [-- <command>...]
  Opens a shell, or runs the command, with the folder as the only place it can change.
  --allow   one more site (docs.rs or *.example.com) besides the usual code, package and AI sites
  --only    only these sites
  --offline no sites at all
  --desktop isolated headless agent desktop (virtual Wayland + zero-display GPUI, zero host display access)
A folder called share, shared, unshare, join or serve is written ./share.
From another device: dev share, shared, unshare, join";

/// Reads the words after `dev`.
pub fn parse_options(words: &[String]) -> Result<DevOptions, String> {
    let (mut folder, mut allow, mut only, mut offline, mut desktop, mut memory_mb, mut command) =
        (None, Vec::new(), Vec::new(), false, false, 8192, Vec::new());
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
            "--desktop" => desktop = true,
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
        desktop,
        memory_mb,
        command,
    })
}

pub fn site(name: &str) -> Result<String, String> {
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
    crate::runs::check_tree(&real)?;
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

/// Environment variables for git author/committer identity without writing to `kept/home`.
pub fn git_identity_env(name: &str, email: &str) -> Vec<(String, String)> {
    vec![
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ("GIT_CONFIG_COUNT".into(), "2".into()),
        ("GIT_CONFIG_KEY_0".into(), "user.name".into()),
        ("GIT_CONFIG_VALUE_0".into(), name.to_string()),
        ("GIT_CONFIG_KEY_1".into(), "user.email".into()),
        ("GIT_CONFIG_VALUE_1".into(), email.to_string()),
    ]
}

/// Verifies that `kept_home` itself and every existing path component of `rel` under it are not
/// symlinks. Must be called before binding any read-only file or directory inside `kept/home`.
pub fn check_kept_home_path(kept_home: &Path, rel: &Path) -> Result<(), String> {
    let home_meta =
        fs::symlink_metadata(kept_home).map_err(|e| format!("{}: {e}", kept_home.display()))?;
    if home_meta.is_symlink() || !home_meta.is_dir() {
        return Err(format!(
            "{} is a symlink or not a directory, refusing to bind inside it",
            kept_home.display()
        ));
    }
    let mut cur = kept_home.to_path_buf();
    for comp in rel.components() {
        match comp {
            Component::Normal(part) => {
                cur.push(part);
                match fs::symlink_metadata(&cur) {
                    Ok(meta) => {
                        if meta.is_symlink() {
                            return Err(format!(
                                "{} is a symlink inside kept/home, refusing to bind across it",
                                cur.display()
                            ));
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
                    Err(e) => return Err(format!("{}: {e}", cur.display())),
                }
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!(
                    "{} is not a clean relative path under kept/home",
                    rel.display()
                ));
            }
        }
    }
    Ok(())
}

/// Creates `kept/home` if absent; if it already exists, verifies it is a real directory (not a
/// symlink) without writing to it or following symlinks.
fn ensure_kept_home(home: &Path) -> Result<(), String> {
    match fs::symlink_metadata(home) {
        Ok(meta) => {
            if meta.is_symlink() || !meta.is_dir() {
                return Err(format!(
                    "{} is a symlink or not a directory, refusing to use it as kept/home",
                    home.display()
                ));
            }
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(home)
                .map_err(|e| format!("{}: {e}", home.display()))?;
            let meta =
                fs::symlink_metadata(home).map_err(|e| format!("{}: {e}", home.display()))?;
            if meta.is_symlink() || !meta.is_dir() {
                return Err(format!(
                    "{} is a symlink or not a directory, refusing to use it as kept/home",
                    home.display()
                ));
            }
            Ok(())
        }
        Err(e) => Err(format!("{}: {e}", home.display())),
    }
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
    /// Read-only files/dirs bound inside `/home/dev`: `(host_source, relative_dest_under_home)`
    pub home_read: Vec<(PathBuf, PathBuf)>,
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
    if fs::symlink_metadata(&p.home).is_ok_and(|m| m.is_symlink() || !m.is_dir()) {
        return Err(format!(
            "{} is a symlink or not a directory, refusing to mount as home",
            p.home.display()
        ));
    }
    add(&[&"--bind", &p.home, &INSIDE_HOME]);
    for (from, rel) in &p.home_read {
        check_kept_home_path(&p.home, rel)?;
        let dest = Path::new(INSIDE_HOME).join(rel);
        add(&[&"--ro-bind", from, &dest]);
    }
    for t in &p.toolchains {
        add(&[&"--ro-bind", t, t]);
    }
    for (from, name) in &p.tools {
        add(&[&"--ro-bind", from, &format!("/run/osmund/tools/{name}")]);
    }
    add(&[&"--ro-bind", &p.own_program, &INSIDE_SELF]);
    // The project keeps its real place, so paths in build output are right outside too
    for path in &p.read {
        if let Ok(rel) = path.strip_prefix(&p.home) {
            check_kept_home_path(&p.home, rel)?;
        } else if let Ok(rel) = path.strip_prefix(INSIDE_HOME) {
            check_kept_home_path(&p.home, rel)?;
        }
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
        } else if t.ends_with(".local/share/uv/python") {
            set.push(("UV_PYTHON_INSTALL_DIR", t.display().to_string()));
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
        ("OS_TELEMETRY", "0".into()),
        (
            "OSMUND_PQC_TLS_GROUPS",
            format!(
                "{}:SecP256r1MLKEM768:X25519:P-256",
                osmund_core::PqcKemAlgorithm::MlKem768X25519.tls_group_name()
            ),
        ),
        ("OSMUND_PQC_TLS_MIN", "TLSv1.3".into()),
        (
            "OSMUND_PQC_SSH_KEX",
            format!(
                "{},sntrup761x25519-sha512@openssh.com",
                osmund_core::PqcKemAlgorithm::MlKem768X25519.ssh_kex_name()
            ),
        ),
    ]);
    if Path::new("/etc/ssl/osmund-pqc.cnf").exists() {
        set.push(("OPENSSL_CONF", "/etc/ssl/osmund-pqc.cnf".into()));
    }
    if o.desktop {
        set.extend([
            ("OSMUND_AGENT_DESKTOP", "1".into()),
            ("OSMUND_DOCKER_FREE", "1".into()),
            ("WLR_BACKENDS", "headless".into()),
            ("WLR_LIBINPUT_NO_DEVICES", "1".into()),
            ("WAYLAND_DISPLAY", "wayland-osmund-dev".into()),
            ("XDG_RUNTIME_DIR", "/run/osmund".into()),
            ("OSMUND_DESKTOP_MCP_SOCK", INSIDE_DESKTOP_MCP_SOCK.into()),
            ("OSMUND_GPUI_HEADLESS", "1".into()),
            ("OSMUND_GPUI_BACKEND", "zero-display".into()),
        ]);
    }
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
    if o.desktop {
        add(&[&"--desktop"]);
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
    if words[..split].iter().any(|w| w == "--desktop") {
        spawn_desktop_semantic_mcp(Path::new(INSIDE_DESKTOP_MCP_SOCK))?;
    }
    let done = Command::new(first)
        .args(&command[1..])
        .status()
        .map_err(|e| format!("{first}: {e}"))?;
    Ok(code_of(done))
}

/// Spawns a live, zero-vision `osmund-ui` Semantic MCP JSON-RPC 2.0 server inside the
/// Bubblewrap agent desktop at `/run/osmund/osmund-desktop-mcp.sock` (mode `0600`).
/// Binds synchronously before returning so the socket is ready before the child command starts.
fn spawn_desktop_semantic_mcp(socket_path: &Path) -> Result<(), String> {
    use std::io::BufReader;
    use std::os::unix::net::UnixListener;

    if let Some(parent) = socket_path.parent() {
        private_dir(parent)?;
    }
    if socket_path.exists() {
        let _ = fs::remove_file(socket_path);
    }

    let policy = osmund_mcp::SafetyPolicy::default()
        .with_grace_ms(0)
        .with_idle_rearm_secs(3600);
    let provider = crate::semantic::new_system_semantic_provider("dev-desktop", policy)?;
    provider.arm_at(osmund_mcp::semantic::system_unix_secs());
    let server =
        osmund_mcp::McpJsonRpcServer::new(provider).with_server_version(env!("CARGO_PKG_VERSION"));

    let listener = UnixListener::bind(socket_path).map_err(|e| {
        format!(
            "failed to bind desktop MCP socket {}: {e}",
            socket_path.display()
        )
    })?;
    fs::set_permissions(socket_path, fs::Permissions::from_mode(0o600)).map_err(|e| {
        format!(
            "failed to chmod 0600 on desktop MCP socket {}: {e}",
            socket_path.display()
        )
    })?;

    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            if let Ok(reader_stream) = stream.try_clone() {
                let _ = server.serve_stdio(BufReader::new(reader_stream), stream);
            }
        }
    });
    Ok(())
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
    ensure_kept_home(&kept.join("home"))?;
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
    home_read: Vec<(PathBuf, PathBuf)>,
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
    /// Read-only files/dirs bound inside `/home/dev`: `(host_source, relative_dest_under_home)`
    pub home_read: Vec<(PathBuf, PathBuf)>,
    pub read_only: bool,
    /// Programs to lend: (outside, name inside)
    pub tools: Vec<(PathBuf, String)>,
    /// Read-only toolchains at their host paths (never `~/.cargo` or `~/.cargo/registry`)
    pub toolchains: Vec<PathBuf>,
    pub env: Vec<(String, String)>,
    /// Optional `(user.name, user.email)` passed via `GIT_CONFIG_*` env vars (never written to `kept/home`)
    pub git_identity: Option<(String, String)>,
    pub sites: Vec<String>,
    pub offline: bool,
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
    ensure_kept_home(&t.kept.join("home"))?;
    let mut env = t.env;
    if let Some((name, email)) = t.git_identity {
        env.extend(git_identity_env(&name, &email));
    }
    let home_read = t
        .home_read
        .into_iter()
        .map(|(src, rel)| Ok((real(&src)?, rel)))
        .collect::<Result<Vec<_>, String>>()?;
    let extra = Extra {
        read: t.read.iter().map(|p| real(p)).collect::<Result<_, _>>()?,
        home_read,
        read_only: t.read_only,
        start_in: t.start_in.as_deref().map(real).transpose()?,
        env,
        relay: t.relay,
    };
    if extra
        .start_in
        .as_ref()
        .is_some_and(|d| !d.starts_with(&project))
    {
        return Err("the folder to start in lies outside the project".into());
    }
    let toolchains = t
        .toolchains
        .iter()
        .map(|p| {
            let p = real(p)?;
            if !p.is_dir() {
                return Err(format!("{} is not a directory", p.display()));
            }
            Ok(p)
        })
        .collect::<Result<Vec<_>, String>>()?;
    let o = DevOptions {
        folder: project.clone(),
        sites: t.sites,
        offline: t.offline,
        desktop: false,
        memory_mb: 8192,
        command: t.command,
    };
    start(o, project, &t.kept, uid, t.tools, toolchains, extra)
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
        home_read: extra.home_read,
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

/// Tools in your home folder that hold no secrets: single programs, and the Rust, Bun and uv toolchains.
/// Never mounts `~/.cargo` itself or `~/.cargo/registry`.
pub fn lent(home: &Path) -> (Vec<(PathBuf, String)>, Vec<PathBuf>) {
    let mut tools = Vec::new();
    for name in ["claude", "uv", "deno", "gh", "just"] {
        if let Ok(p) = fs::canonicalize(home.join(".local/bin").join(name)) {
            if p.is_file() {
                tools.push((p, name.to_string()));
            }
        }
    }
    let chains = [
        ".rustup",
        ".cargo/bin",
        ".bun/bin",
        ".local/share/uv/python",
    ]
    .iter()
    .map(|d| home.join(d))
    .filter(|p| fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && !m.is_symlink()))
    .collect();
    (tools, chains)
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

    #[test]
    fn inside_path_puts_tools_and_system_bins_ahead_of_writable_home_bin() {
        let dir = scratch("path-order");
        let project = dir.join("proj");
        let home = dir.join("kept-home");
        let run = dir.join("run");
        let tool = dir.join("claude-bin");
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&run).unwrap();
        fs::write(&tool, "#!/bin/sh\n").unwrap();

        let o = DevOptions {
            folder: project.clone(),
            sites: Vec::new(),
            offline: true,
            desktop: false,
            memory_mb: 1024,
            command: vec!["claude".into()],
        };
        let p = Place {
            project,
            home,
            run,
            own_program: PathBuf::from("/usr/bin/true"),
            tools: vec![(tool, "claude".into())],
            toolchains: Vec::new(),
            terminal: false,
            filtered: false,
            read: Vec::new(),
            home_read: Vec::new(),
            read_only: false,
            start_in: None,
            relay: false,
            env: Vec::new(),
        };
        let args = plan(&o, &p).unwrap();
        let path_val = args
            .windows(3)
            .find(|w| w[0] == "--setenv" && w[1] == "PATH")
            .map(|w| w[2].to_string_lossy().into_owned())
            .expect("PATH must be set");
        let tools_pos = path_val
            .find("/run/osmund/tools")
            .expect("tools dir in PATH");
        let usr_bin_pos = path_val.find("/usr/bin").expect("/usr/bin in PATH");
        if let Some(home_bin_pos) = path_val.find("/home/dev/.local/bin") {
            assert!(
                tools_pos < home_bin_pos && usr_bin_pos < home_bin_pos,
                "writable /home/dev/.local/bin must never precede system or lent tools: {path_val}"
            );
        }
        assert!(
            args.iter().any(|a| a == "--offline"),
            "offline option must be forwarded to dev-inside"
        );
        assert!(
            !args.iter().any(|a| a == "HTTP_PROXY"),
            "offline plan must not export HTTP_PROXY"
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn kept_home_symlink_planted_between_runs_is_rejected_and_host_file_untouched() {
        let dir = scratch("kept-home-symlink");
        let project = dir.join("proj");
        let kept = dir.join("kept");
        let kept_home = kept.join("home");
        let run = dir.join("run");
        let victim = dir.join("host-victim.txt");
        let ro_src = dir.join("ro-settings.json");
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(&run).unwrap();
        fs::write(&victim, "HOST_SECRET_UNTOUCHED").unwrap();
        fs::write(&ro_src, "{}").unwrap();

        // Initial creation succeeds and does not write anything inside kept/home.
        ensure_kept_home(&kept_home).unwrap();
        assert_eq!(fs::read_dir(&kept_home).unwrap().count(), 0);

        // Git identity is passed purely via env vars, never written to kept/home/.gitconfig.
        let git_env = git_identity_env("Test User", "test@example.invalid");
        assert!(git_env.contains(&("GIT_CONFIG_NOSYSTEM".into(), "1".into())));
        assert!(git_env.contains(&("GIT_CONFIG_COUNT".into(), "2".into())));
        assert!(git_env.contains(&("GIT_CONFIG_KEY_0".into(), "user.name".into())));
        assert!(git_env.contains(&("GIT_CONFIG_VALUE_0".into(), "Test User".into())));
        assert!(git_env.contains(&("GIT_CONFIG_KEY_1".into(), "user.email".into())));
        assert!(git_env.contains(&("GIT_CONFIG_VALUE_1".into(), "test@example.invalid".into())));
        assert!(!kept_home.join(".gitconfig").exists());

        // Run 1 plants a symlink inside kept/home pointing at a host file and a host directory.
        std::os::unix::fs::symlink(&victim, kept_home.join(".gitconfig")).unwrap();
        std::os::unix::fs::symlink(&dir, kept_home.join(".config")).unwrap();

        // Run 2 checks: ensure_kept_home does not follow symlinks inside kept/home or write to it.
        ensure_kept_home(&kept_home).unwrap();
        assert_eq!(
            fs::read_to_string(&victim).unwrap(),
            "HOST_SECRET_UNTOUCHED"
        );

        // Any read-only bind targeting a path through a symlink in kept/home is rejected.
        assert!(check_kept_home_path(&kept_home, Path::new(".gitconfig")).is_err());
        assert!(check_kept_home_path(&kept_home, Path::new(".config/tool/settings.json")).is_err());
        assert!(check_kept_home_path(&kept_home, Path::new("../host-victim.txt")).is_err());
        assert!(check_kept_home_path(&kept_home, Path::new(".safe/settings.json")).is_ok());

        let o = DevOptions {
            folder: project.clone(),
            sites: Vec::new(),
            offline: true,
            desktop: false,
            memory_mb: 1024,
            command: vec!["true".into()],
        };
        let p = Place {
            project,
            home: kept_home.clone(),
            run,
            own_program: PathBuf::from("/usr/bin/true"),
            tools: Vec::new(),
            toolchains: Vec::new(),
            terminal: false,
            filtered: false,
            read: Vec::new(),
            home_read: vec![(ro_src, PathBuf::from(".config/tool/settings.json"))],
            read_only: false,
            start_in: None,
            relay: false,
            env: git_env,
        };
        assert!(
            plan(&o, &p).is_err(),
            "plan must reject ro-bind through symlinked component in kept/home"
        );

        // Replacing kept/home itself with a symlink is also rejected.
        let symlink_home = dir.join("symlink-home");
        std::os::unix::fs::symlink(&dir, &symlink_home).unwrap();
        assert!(ensure_kept_home(&symlink_home).is_err());
        assert_eq!(
            fs::read_to_string(&victim).unwrap(),
            "HOST_SECRET_UNTOUCHED"
        );

        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn parse_options_supports_desktop_flag_for_agent_desktop() {
        let args: Vec<String> = vec!["./proj", "--desktop", "--offline", "--", "bash"]
            .into_iter()
            .map(String::from)
            .collect();
        let opts = parse_options(&args).unwrap();
        assert!(opts.desktop);
        assert!(opts.offline);
        assert_eq!(opts.command, vec!["bash"]);
    }

    #[test]
    fn lent_and_plan_expose_uv_python_and_toolchains_without_cargo_registry() {
        let dir = scratch("lent-toolchains");
        let home = dir.join("home");
        let project = dir.join("proj");
        let kept_home = dir.join("kept-home");
        let run = dir.join("run");
        for d in [
            ".local/bin",
            ".rustup",
            ".cargo/bin",
            ".cargo/registry",
            ".bun/bin",
            ".local/share/uv/python",
        ] {
            fs::create_dir_all(home.join(d)).unwrap();
        }
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(&kept_home).unwrap();
        fs::create_dir_all(&run).unwrap();
        fs::write(home.join(".cargo/credentials.toml"), "secret = 'no'\n").unwrap();
        fs::write(home.join(".local/bin/uv"), "#!/bin/sh\n").unwrap();
        fs::write(home.join(".local/bin/other"), "#!/bin/sh\n").unwrap();
        fs::create_dir_all(home.join(".local/bin/gh")).unwrap(); // dir, not regular file

        let (tools, toolchains) = lent(&home);
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].1, "uv");
        assert!(toolchains.contains(&home.join(".rustup")));
        assert!(toolchains.contains(&home.join(".cargo/bin")));
        assert!(toolchains.contains(&home.join(".bun/bin")));
        assert!(toolchains.contains(&home.join(".local/share/uv/python")));
        assert!(
            !toolchains.contains(&home.join(".cargo")),
            "~/.cargo itself must never be mounted"
        );
        assert!(
            !toolchains.contains(&home.join(".cargo/registry")),
            "~/.cargo/registry must never be mounted"
        );

        let o = DevOptions {
            folder: project.clone(),
            sites: Vec::new(),
            offline: true,
            desktop: false,
            memory_mb: 1024,
            command: vec!["true".into()],
        };
        let p = Place {
            project,
            home: kept_home,
            run,
            own_program: PathBuf::from("/usr/bin/true"),
            tools,
            toolchains,
            terminal: false,
            filtered: false,
            read: Vec::new(),
            home_read: Vec::new(),
            read_only: false,
            start_in: None,
            relay: false,
            env: Vec::new(),
        };
        let args = plan(&o, &p).unwrap();
        let env_of = |key: &str| {
            args.windows(3)
                .find(|w| w[0] == "--setenv" && w[1] == key)
                .map(|w| w[2].to_string_lossy().into_owned())
        };
        assert_eq!(
            env_of("RUSTUP_HOME").as_deref(),
            Some(home.join(".rustup").to_string_lossy().as_ref())
        );
        assert_eq!(
            env_of("UV_PYTHON_INSTALL_DIR").as_deref(),
            Some(
                home.join(".local/share/uv/python")
                    .to_string_lossy()
                    .as_ref()
            )
        );
        let path_val = env_of("PATH").expect("PATH set");
        assert!(path_val.contains(".cargo/bin"));
        assert!(path_val.contains(".bun/bin"));
        assert!(
            !path_val.contains("uv/python"),
            "uv/python should be UV_PYTHON_INSTALL_DIR, not on PATH: {path_val}"
        );
        let cargo_pos = path_val.find(".cargo/bin").unwrap();
        let home_bin_pos = path_val.find("/home/dev/.local/bin").unwrap();
        assert!(cargo_pos < home_bin_pos);

        fs::remove_dir_all(dir).unwrap();
    }
}
