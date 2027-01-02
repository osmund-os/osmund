//! Native `extern "win64"` `ws2_32.dll` (Winsock2) backed directly by Linux BSD sockets.

#[obuntu_win_abi_macro::win_abi_mod]
mod __win_abi_impl {
use obuntu_win_runtime::apiset::SymbolRegistry;
use obuntu_win_runtime::vfs::read_cstr;
use std::ffi::{c_int, c_void};

thread_local! {
    static WSA_LAST_ERR: std::cell::Cell<i32> = const { std::cell::Cell::new(0) };
}

extern "C" {
    #[link_name = "socket"]
    fn libc_socket(domain: c_int, ty: c_int, proto: c_int) -> c_int;
    #[link_name = "bind"]
    fn libc_bind(fd: c_int, addr: *const c_void, len: u32) -> c_int;
    #[link_name = "listen"]
    fn libc_listen(fd: c_int, backlog: c_int) -> c_int;
    #[link_name = "accept"]
    fn libc_accept(fd: c_int, addr: *mut c_void, len: *mut u32) -> c_int;
    #[link_name = "connect"]
    fn libc_connect(fd: c_int, addr: *const c_void, len: u32) -> c_int;
    #[link_name = "send"]
    fn libc_send(fd: c_int, buf: *const c_void, len: usize, flags: c_int) -> isize;
    #[link_name = "recv"]
    fn libc_recv(fd: c_int, buf: *mut c_void, len: usize, flags: c_int) -> isize;
    #[link_name = "shutdown"]
    fn libc_shutdown(fd: c_int, how: c_int) -> c_int;
    #[link_name = "close"]
    fn libc_close(fd: c_int) -> c_int;
    #[link_name = "setsockopt"]
    fn libc_setsockopt(fd: c_int, level: c_int, opt: c_int, val: *const c_void, len: u32) -> c_int;
    #[link_name = "getsockname"]
    fn libc_getsockname(fd: c_int, addr: *mut c_void, len: *mut u32) -> c_int;
    #[link_name = "getpeername"]
    fn libc_getpeername(fd: c_int, addr: *mut c_void, len: *mut u32) -> c_int;
    #[link_name = "gethostname"]
    fn libc_gethostname(name: *mut u8, len: usize) -> c_int;
    #[link_name = "fcntl"]
    fn libc_fcntl(fd: c_int, cmd: c_int, ...) -> c_int;
}

pub extern "win64" fn WSAStartup(ver: u16, data: *mut u8) -> i32 {
    if !data.is_null() {
        unsafe {
            std::ptr::write_bytes(data, 0, 408);
            *(data as *mut u16) = ver;
            *(data.add(2) as *mut u16) = 0x0202;
        }
    }
    0
}

pub extern "win64" fn WSACleanup() -> i32 { 0 }
pub extern "win64" fn WSAGetLastError() -> i32 { WSA_LAST_ERR.with(|c| c.get()) }
pub extern "win64" fn WSASetLastError(e: i32) { WSA_LAST_ERR.with(|c| c.set(e)); }

pub extern "win64" fn win_socket(af: i32, ty: i32, proto: i32) -> usize {
    let linux_af = match af { 2 => 2, 23 => 10, other => other }; // AF_INET=2, AF_INET6=23->10
    let fd = unsafe { libc_socket(linux_af, ty, proto) };
    if fd < 0 { usize::MAX } else { fd as usize }
}

pub extern "win64" fn win_bind(s: usize, addr: *const c_void, len: i32) -> i32 {
    unsafe { libc_bind(s as c_int, addr, len as u32) }
}
pub extern "win64" fn win_listen(s: usize, backlog: i32) -> i32 {
    unsafe { libc_listen(s as c_int, backlog) }
}
pub extern "win64" fn win_accept(s: usize, addr: *mut c_void, len: *mut i32) -> usize {
    let mut ulen = if len.is_null() { 0u32 } else { unsafe { *len as u32 } };
    let fd = unsafe { libc_accept(s as c_int, addr, if len.is_null() { std::ptr::null_mut() } else { &mut ulen }) };
    if !len.is_null() { unsafe { *len = ulen as i32 }; }
    if fd < 0 { usize::MAX } else { fd as usize }
}
pub extern "win64" fn win_connect(s: usize, addr: *const c_void, len: i32) -> i32 {
    unsafe { libc_connect(s as c_int, addr, len as u32) }
}
pub extern "win64" fn win_send(s: usize, buf: *const c_void, len: i32, flags: i32) -> i32 {
    obuntu_win_runtime::seh::ensure_lazy_range_resident(buf as usize, len.max(0) as usize);
    unsafe { libc_send(s as c_int, buf, len.max(0) as usize, flags) as i32 }
}
pub extern "win64" fn win_recv(s: usize, buf: *mut c_void, len: i32, flags: i32) -> i32 {
    obuntu_win_runtime::seh::ensure_lazy_range_resident(buf as usize, len.max(0) as usize);
    unsafe { libc_recv(s as c_int, buf, len.max(0) as usize, flags) as i32 }
}
pub extern "win64" fn win_closesocket(s: usize) -> i32 {
    unsafe { libc_close(s as c_int) }
}
pub extern "win64" fn win_shutdown(s: usize, how: i32) -> i32 {
    unsafe { libc_shutdown(s as c_int, how) }
}
pub extern "win64" fn win_setsockopt(s: usize, level: i32, opt: i32, val: *const c_void, len: i32) -> i32 {
    let l = if level == 0xFFFF { 1 } else { level }; // SOL_SOCKET: Win 0xFFFF -> Linux 1
    let o = match (level, opt) {
        (0xFFFF, 0x0004) => 2, // SO_REUSEADDR
        _ => opt,
    };
    unsafe { libc_setsockopt(s as c_int, l, o, val, len as u32) }
}
pub extern "win64" fn win_getsockname(s: usize, addr: *mut c_void, len: *mut i32) -> i32 {
    let mut ulen = if len.is_null() { 0u32 } else { unsafe { *len as u32 } };
    let rc = unsafe { libc_getsockname(s as c_int, addr, if len.is_null() { std::ptr::null_mut() } else { &mut ulen }) };
    if !len.is_null() { unsafe { *len = ulen as i32 }; }
    rc
}
pub extern "win64" fn win_htons(v: u16) -> u16 { v.to_be() }
pub extern "win64" fn win_ntohs(v: u16) -> u16 { u16::from_be(v) }
pub extern "win64" fn win_htonl(v: u32) -> u32 { v.to_be() }
pub extern "win64" fn win_ntohl(v: u32) -> u32 { u32::from_be(v) }

pub extern "win64" fn win_inet_addr(cp: *const u8) -> u32 {
    let s = unsafe { read_cstr(cp) };
    if let Ok(ip) = s.parse::<std::net::Ipv4Addr>() {
        u32::from_ne_bytes(ip.octets())
    } else {
        u32::MAX
    }
}

pub extern "win64" fn win_getpeername(s: usize, addr: *mut c_void, len: *mut i32) -> i32 {
    let mut ulen = if len.is_null() { 0u32 } else { unsafe { *len as u32 } };
    let rc = unsafe { libc_getpeername(s as c_int, addr, if len.is_null() { std::ptr::null_mut() } else { &mut ulen }) };
    if !len.is_null() { unsafe { *len = ulen as i32 }; }
    rc
}

pub extern "win64" fn win_gethostname(name: *mut u8, len: i32) -> i32 {
    if name.is_null() || len <= 0 { return -1; }
    unsafe { libc_gethostname(name, len as usize) }
}

pub extern "win64" fn win_ioctlsocket(s: usize, cmd: u32, argp: *mut u32) -> i32 {
    // FIONBIO = 0x8004667E
    if cmd == 0x8004_667E && !argp.is_null() {
        let nonblock = unsafe { *argp } != 0;
        let flags = unsafe { libc_fcntl(s as c_int, 3 /* F_GETFL */) };
        if flags >= 0 {
            let new_flags = if nonblock { flags | 0x800 } else { flags & !0x800 };
            let _ = unsafe { libc_fcntl(s as c_int, 4 /* F_SETFL */, new_flags) };
        }
    }
    0
}

pub extern "win64" fn win_inet_ntop(af: i32, src: *const u8, dst: *mut u8, sz: usize) -> *const u8 {
    if src.is_null() || dst.is_null() || sz == 0 { return std::ptr::null(); }
    let s = if af == 2 {
        let b = unsafe { std::slice::from_raw_parts(src, 4) };
        format!("{}.{}.{}.{}", b[0], b[1], b[2], b[3])
    } else {
        "::1".to_string()
    };
    unsafe { obuntu_win_runtime::vfs::write_cstr(dst, sz, &s) };
    dst
}

pub extern "win64" fn win_inet_ntoa(in_addr: u32) -> *const u8 {
    static mut BUF: [u8; 32] = [0; 32];
    let b = in_addr.to_ne_bytes();
    let s = format!("{}.{}.{}.{}", b[0], b[1], b[2], b[3]);
    unsafe {
        obuntu_win_runtime::vfs::write_cstr(std::ptr::addr_of_mut!(BUF) as *mut u8, 32, &s);
        std::ptr::addr_of!(BUF) as *const u8
    }
}

pub extern "win64" fn win_wsa_get_overlapped_result(
    _s: usize,
    _ov: *const c_void,
    transfer: *mut u32,
    _wait: i32,
    flags: *mut u32,
) -> i32 {
    if !transfer.is_null() { unsafe { *transfer = 0 }; }
    if !flags.is_null() { unsafe { *flags = 0 }; }
    1
}
pub extern "win64" fn win_wsa_socket_w(af: i32, ty: i32, proto: i32, _pi: usize, _g: u32, _fl: u32) -> usize {
    win_socket(af, ty, proto)
}
pub extern "win64" fn win_wsa_send(
    s: usize,
    bufs: *const [usize; 2],
    cnt: u32,
    sent: *mut u32,
    flags: u32,
    _ov: usize,
    _cb: usize,
) -> i32 {
    let mut total = 0i32;
    if !bufs.is_null() {
        for i in 0..cnt as usize {
            let [len, ptr] = unsafe { *bufs.add(i) };
            let n = win_send(s, ptr as *const c_void, len as i32, flags as i32);
            if n < 0 { return -1; }
            total += n;
        }
    }
    if !sent.is_null() { unsafe { *sent = total as u32 }; }
    0
}
pub extern "win64" fn win_wsa_recv(
    s: usize,
    bufs: *const [usize; 2],
    cnt: u32,
    recvd: *mut u32,
    flags: *mut u32,
    _ov: usize,
    _cb: usize,
) -> i32 {
    let f = if flags.is_null() { 0 } else { unsafe { *flags as i32 } };
    let mut total = 0i32;
    if !bufs.is_null() && cnt > 0 {
        let [len, ptr] = unsafe { *bufs };
        let n = win_recv(s, ptr as *mut c_void, len as i32, f);
        if n < 0 { return -1; }
        total = n;
    }
    if !recvd.is_null() { unsafe { *recvd = total as u32 }; }
    0
}

pub extern "win64" fn win_select(_nfds: i32, _r: *mut c_void, _w: *mut c_void, _e: *mut c_void, _tv: *const c_void) -> i32 { 0 }
pub extern "win64" fn win_wsa_event_select(_s: usize, _ev: usize, _net: i32) -> i32 { 0 }
pub extern "win64" fn win_wsa_async_select(_s: usize, _hwnd: usize, _msg: u32, _ev: i32) -> i32 { 0 }
pub extern "win64" fn win_wsa_enum_net_events(_s: usize, _ev: usize, _out: *mut c_void) -> i32 { 0 }
pub extern "win64" fn win_wsa_ioctl(_s: usize, _c: u32, _ib: usize, _il: u32, _ob: usize, _ol: u32, _br: *mut u32, _ov: usize, _cb: usize) -> i32 { 0 }
pub extern "win64" fn win_getaddrinfo(_node: *const u8, _srv: *const u8, _hints: *const c_void, res: *mut *mut c_void) -> i32 {
    if !res.is_null() { unsafe { *res = std::ptr::null_mut() }; }
    11001 // WSAHOST_NOT_FOUND
}
pub extern "win64" fn win_freeaddrinfo(_res: *mut c_void) {}
pub extern "win64" fn win_getnameinfo(_sa: *const c_void, _sl: i32, _h: *mut u8, _hl: u32, _s: *mut u8, _sl2: u32, _f: i32) -> i32 { 11001 }
pub extern "win64" fn win_gethostbyname(_name: *const u8) -> *mut c_void { std::ptr::null_mut() }
pub extern "win64" fn win_getservbyname(_name: *const u8, _proto: *const u8) -> *mut c_void { std::ptr::null_mut() }
pub extern "win64" fn win_wsa_addr_to_str_a(_sa: *const c_void, _sl: u32, _pi: *const c_void, _str: *mut u8, _len: *mut u32) -> i32 { -1 }

pub fn register_symbols(reg: &SymbolRegistry) {
    reg.register_many(
        "ws2_32.dll",
        &[
            ("WSAStartup", WSAStartup as *const () as usize),
            ("WSACleanup", WSACleanup as *const () as usize),
            ("WSAGetLastError", WSAGetLastError as *const () as usize),
            ("WSASetLastError", WSASetLastError as *const () as usize),
            ("socket", win_socket as *const () as usize),
            ("bind", win_bind as *const () as usize),
            ("listen", win_listen as *const () as usize),
            ("accept", win_accept as *const () as usize),
            ("connect", win_connect as *const () as usize),
            ("send", win_send as *const () as usize),
            ("recv", win_recv as *const () as usize),
            ("closesocket", win_closesocket as *const () as usize),
            ("shutdown", win_shutdown as *const () as usize),
            ("setsockopt", win_setsockopt as *const () as usize),
            ("getsockname", win_getsockname as *const () as usize),
            ("htons", win_htons as *const () as usize),
            ("ntohs", win_ntohs as *const () as usize),
            ("htonl", win_htonl as *const () as usize),
            ("ntohl", win_ntohl as *const () as usize),
            ("inet_addr", win_inet_addr as *const () as usize),
            ("inet_ntop", win_inet_ntop as *const () as usize),
            ("inet_ntoa", win_inet_ntoa as *const () as usize),
            ("getpeername", win_getpeername as *const () as usize),
            ("gethostname", win_gethostname as *const () as usize),
            ("gethostbyname", win_gethostbyname as *const () as usize),
            ("getservbyname", win_getservbyname as *const () as usize),
            ("ioctlsocket", win_ioctlsocket as *const () as usize),
            ("select", win_select as *const () as usize),
            ("getaddrinfo", win_getaddrinfo as *const () as usize),
            ("freeaddrinfo", win_freeaddrinfo as *const () as usize),
            ("getnameinfo", win_getnameinfo as *const () as usize),
            ("WSAEventSelect", win_wsa_event_select as *const () as usize),
            ("WSAAsyncSelect", win_wsa_async_select as *const () as usize),
            ("WSAEnumNetworkEvents", win_wsa_enum_net_events as *const () as usize),
            ("WSAIoctl", win_wsa_ioctl as *const () as usize),
            ("WSAGetOverlappedResult", win_wsa_get_overlapped_result as *const () as usize),
            ("WSASocketW", win_wsa_socket_w as *const () as usize),
            ("WSASocketA", win_wsa_socket_w as *const () as usize),
            ("WSASend", win_wsa_send as *const () as usize),
            ("WSARecv", win_wsa_recv as *const () as usize),
            ("WSAAddressToStringA", win_wsa_addr_to_str_a as *const () as usize),
        ],
    );
    reg.register_many(
        "wship6.dll",
        &[
            ("getaddrinfo", win_getaddrinfo as *const () as usize),
            ("freeaddrinfo", win_freeaddrinfo as *const () as usize),
            ("getnameinfo", win_getnameinfo as *const () as usize),
        ],
    );
}

}
pub use __win_abi_impl::*;
