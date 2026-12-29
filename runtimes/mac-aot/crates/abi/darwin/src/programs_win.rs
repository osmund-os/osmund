//! Cross-platform (non-Unix / Windows) process launch & Mach-O re-routing helpers.

use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CStr, OsStr, OsString};
use std::path::Path;
use std::process::Command;

const NOT_FOUND: c_int = 2;

fn is_mac_program(path: &Path) -> bool {
    let mut head = [0u8; 4];
    let read = std::fs::File::open(path).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut head));
    read.is_ok() && matches!(u32::from_le_bytes(head), 0xfeed_facf | 0xfeed_face | 0xbeba_feca)
}

pub fn engine_command(path: &str) -> Option<Vec<String>> {
    let engine = std::env::current_exe().ok().filter(|_| is_mac_program(Path::new(path)))?;
    Some([&engine.to_string_lossy(), "exec", path, "--arch", "auto", "--"].map(str::to_owned).into())
}

pub fn for_a_shell(_program: &str, _preloaded: Option<&OsStr>) -> Option<[(&'static str, OsString); 2]> {
    None
}

pub fn command_for(path: &str, args: &[String]) -> (String, Vec<String>) {
    if let Some(mut cmd) = engine_command(path) {
        let exe = cmd.remove(0);
        cmd.extend(args.iter().cloned());
        (exe, cmd)
    } else {
        (path.to_owned(), args.to_vec())
    }
}

unsafe fn collect_argv(argv: *const *const c_char) -> Vec<String> {
    let mut out = Vec::new();
    if argv.is_null() {
        return out;
    }
    let mut p = argv;
    while !unsafe { *p }.is_null() {
        out.push(unsafe { CStr::from_ptr(*p) }.to_string_lossy().into_owned());
        p = unsafe { p.add(1) };
    }
    out
}

pub extern "C" fn posix_spawn(
    pid: *mut c_int,
    path: *const c_char,
    _files: *const c_void,
    _how: *const c_void,
    argv: *const *const c_char,
    _env: *const *const c_char,
) -> c_int {
    if path.is_null() {
        return NOT_FOUND;
    }
    let p = unsafe { CStr::from_ptr(path) }.to_string_lossy().into_owned();
    let args = unsafe { collect_argv(argv) };
    let rest: Vec<String> = args.into_iter().skip(1).collect();
    let (exe, final_args) = command_for(&p, &rest);
    match Command::new(&exe).args(&final_args).spawn() {
        Ok(child) => {
            if !pid.is_null() {
                unsafe { *pid = child.id() as c_int };
            }
            0
        }
        Err(e) => e.raw_os_error().unwrap_or(NOT_FOUND),
    }
}

pub extern "C" fn posix_spawnp(
    pid: *mut c_int,
    file: *const c_char,
    files: *const c_void,
    how: *const c_void,
    argv: *const *const c_char,
    env: *const *const c_char,
) -> c_int {
    posix_spawn(pid, file, files, how, argv, env)
}

extern "C" fn execve(path: *const c_char, argv: *const *const c_char, env: *const *const c_char) -> c_int {
    let mut pid = 0;
    let rc = posix_spawn(&mut pid, path, std::ptr::null(), std::ptr::null(), argv, env);
    if rc == 0 { 0 } else { -1 }
}

extern "C" fn execv(path: *const c_char, argv: *const *const c_char) -> c_int {
    execve(path, argv, std::ptr::null())
}

extern "C" fn execvp(file: *const c_char, argv: *const *const c_char) -> c_int {
    execve(file, argv, std::ptr::null())
}

pub fn register(syms: &mut HashMap<&'static str, usize>) {
    type P = *const c_void;
    let all: [(&'static str, P); 5] = [
        ("_execve", execve as P),
        ("_execv", execv as P),
        ("_execvp", execvp as P),
        ("_posix_spawn", posix_spawn as P),
        ("_posix_spawnp", posix_spawnp as P),
    ];
    syms.extend(all.map(|(n, f)| (n, f as usize)));
}
