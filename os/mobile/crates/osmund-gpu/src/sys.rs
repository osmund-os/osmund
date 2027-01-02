//! Calls into the kernel and the graphics libraries: the only file in this crate that may use unsafe.
//!
//! EGL, OpenGL ES and GBM are opened while running, so the same program works with the system's libraries and
//! with our own folder of them, and builds without either.
#![allow(unsafe_code)]

use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::fs::File;
use std::io;
use std::marker::PhantomData;
use std::mem::{size_of, transmute_copy};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::ptr::{null, null_mut};

use nix::libc;

// ---- The kernel ----

const fn request(direction: u32, number: u32, size: usize) -> u32 {
    (direction << 30) | ((size as u32) << 16) | ((b'd' as u32) << 8) | number
}
const WRITE: u32 = 1;
const BOTH: u32 = 3;

/// `T` has to be the struct that the kernel's header names for `number`.
unsafe fn ioctl<T>(device: &File, direction: u32, number: u32, data: &mut T) -> io::Result<()> {
    loop {
        // SAFETY: the request carries the size of `T`, and the caller vouches for its layout and pointers.
        let code = unsafe {
            libc::ioctl(
                device.as_raw_fd(),
                request(direction, number, size_of::<T>()) as _,
                &mut *data,
            )
        };
        if code >= 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if !matches!(error.raw_os_error(), Some(libc::EINTR | libc::EAGAIN)) {
            return Err(error);
        }
    }
}

#[repr(C)]
struct Version {
    numbers: [c_int; 3],
    name_len: usize,
    name: *mut u8,
    date_len: usize,
    date: *mut u8,
    desc_len: usize,
    desc: *mut u8,
}

/// The name and the version of the driver behind a device file.
pub fn driver(device: &File) -> io::Result<(String, [i32; 3])> {
    let mut name = [0u8; 64];
    let mut v = Version {
        numbers: [0; 3],
        name_len: name.len(),
        name: name.as_mut_ptr(),
        date_len: 0,
        date: null_mut(),
        desc_len: 0,
        desc: null_mut(),
    };
    // SAFETY: struct drm_version. The kernel writes at most `name_len` bytes to `name`, which outlives the call.
    unsafe { ioctl(device, BOTH, 0x00, &mut v)? };
    let n = v.name_len.min(name.len());
    Ok((String::from_utf8_lossy(&name[..n]).into_owned(), v.numbers))
}

/// Gives up being the one who decides what is on the screen, if opening the device made us that.
pub fn leave_screen_alone(device: &File) {
    // SAFETY: DROP_MASTER takes no argument. It fails if we were not it, and that is fine.
    unsafe { libc::ioctl(device.as_raw_fd(), ((b'd' as u32) << 8 | 0x1f) as _) };
}

pub fn panfrost_param(device: &File, param: u32) -> io::Result<u64> {
    #[repr(C)]
    struct GetParam {
        param: u32,
        pad: u32,
        value: u64,
    }
    let mut p = GetParam {
        param,
        pad: 0,
        value: 0,
    };
    // SAFETY: struct drm_panfrost_get_param, without pointers.
    unsafe { ioctl(device, BOTH, 0x44, &mut p)? };
    Ok(p.value)
}

/// Shared memory, seen from here as 32-bit words.
pub struct Words<'a> {
    at: *mut u32,
    bytes: usize,
    device: PhantomData<&'a File>,
}

impl<'a> Words<'a> {
    fn map(fd: c_int, bytes: usize, offset: u64) -> io::Result<Self> {
        // SAFETY: a fresh mapping at a place the kernel chooses.
        let at = unsafe {
            libc::mmap(
                null_mut(),
                bytes,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd,
                offset as _,
            )
        };
        if at == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            at: at.cast(),
            bytes,
            device: PhantomData,
        })
    }
    pub fn len(&self) -> usize {
        self.bytes / 4
    }
    pub fn get(&self, i: usize) -> u32 {
        assert!(i < self.len());
        // SAFETY: inside the mapping. Volatile, as the chip writes here too.
        unsafe { self.at.add(i).read_volatile() }
    }
    pub fn set(&mut self, i: usize, value: u32) {
        assert!(i < self.len());
        // SAFETY: as above.
        unsafe { self.at.add(i).write_volatile(value) };
    }
}

impl Drop for Words<'_> {
    fn drop(&mut self) {
        // SAFETY: mapped in `map` with this size.
        unsafe { libc::munmap(self.at.cast(), self.bytes) };
    }
}

/// Memory of the graphics chip: its handle, where the chip sees it, and where we do.
pub struct Memory<'a> {
    handle: u32,
    pub address: u64,
    pub words: Words<'a>,
}

impl<'a> Memory<'a> {
    pub fn new(device: &'a File, bytes: u32) -> io::Result<Self> {
        #[repr(C)]
        struct Create {
            size: u32,
            flags: u32,
            handle: u32,
            pad: u32,
            offset: u64,
        }
        #[repr(C)]
        struct Map {
            handle: u32,
            flags: u32,
            offset: u64,
        }
        const NOEXEC: u32 = 1;
        let mut c = Create {
            size: bytes,
            flags: NOEXEC,
            handle: 0,
            pad: 0,
            offset: 0,
        };
        // SAFETY: struct drm_panfrost_create_bo, without pointers.
        unsafe { ioctl(device, BOTH, 0x42, &mut c)? };
        let mut m = Map {
            handle: c.handle,
            flags: 0,
            offset: 0,
        };
        // SAFETY: struct drm_panfrost_mmap_bo, without pointers.
        unsafe { ioctl(device, BOTH, 0x43, &mut m)? };
        Ok(Self {
            handle: c.handle,
            address: c.offset,
            words: Words::map(device.as_raw_fd(), bytes as usize, m.offset)?,
        })
    }
}

/// Sends one job that only uses `memory` and waits until it is over, for a second at most.
pub fn panfrost_job(device: &File, memory: &Memory, at: u64) -> io::Result<()> {
    #[repr(C)]
    #[derive(Default)]
    struct Submit {
        jc: u64,
        in_syncs: u64,
        in_sync_count: u32,
        out_sync: u32,
        bo_handles: u64,
        bo_handle_count: u32,
        requirements: u32,
        jm_ctx_handle: u32,
        pad: u32,
    }
    #[repr(C)]
    struct Wait {
        handle: u32,
        pad: u32,
        timeout_ns: i64,
    }
    let handles = [memory.handle];
    let mut s = Submit {
        jc: at,
        bo_handles: handles.as_ptr() as u64,
        bo_handle_count: 1,
        ..Default::default()
    };
    // SAFETY: struct drm_panfrost_submit. `handles` has as many entries as it says and outlives the call.
    unsafe { ioctl(device, WRITE, 0x40, &mut s)? };
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: writes one timespec.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    #[allow(clippy::unnecessary_cast)] // not i64 everywhere
    let until = (now.tv_sec as i64 + 1) * 1_000_000_000 + now.tv_nsec as i64;
    let mut w = Wait {
        handle: memory.handle,
        pad: 0,
        timeout_ns: until,
    };
    // SAFETY: struct drm_panfrost_wait_bo, without pointers.
    unsafe { ioctl(device, WRITE, 0x41, &mut w) }
}

/// A picture in memory that the display can show. Nothing here shows it.
pub struct Scanout<'a> {
    device: &'a File,
    handle: u32,
    pub pitch: u32,
    bytes: u64,
}

impl<'a> Scanout<'a> {
    pub fn new(device: &'a File, width: u32, height: u32) -> io::Result<Self> {
        #[repr(C)]
        struct Create {
            height: u32,
            width: u32,
            bpp: u32,
            flags: u32,
            handle: u32,
            pitch: u32,
            size: u64,
        }
        let mut c = Create {
            height,
            width,
            bpp: 32,
            flags: 0,
            handle: 0,
            pitch: 0,
            size: 0,
        };
        // SAFETY: struct drm_mode_create_dumb, without pointers.
        unsafe { ioctl(device, BOTH, 0xb2, &mut c)? };
        Ok(Self {
            device,
            handle: c.handle,
            pitch: c.pitch,
            bytes: c.size,
        })
    }
    pub fn words(&self) -> io::Result<Words<'a>> {
        #[repr(C)]
        struct Map {
            handle: u32,
            pad: u32,
            offset: u64,
        }
        let mut m = Map {
            handle: self.handle,
            pad: 0,
            offset: 0,
        };
        // SAFETY: struct drm_mode_map_dumb, without pointers.
        unsafe { ioctl(self.device, BOTH, 0xb3, &mut m)? };
        Words::map(self.device.as_raw_fd(), self.bytes as usize, m.offset)
    }
    pub fn share(&self) -> io::Result<OwnedFd> {
        #[repr(C)]
        struct Prime {
            handle: u32,
            flags: u32,
            fd: i32,
        }
        let mut p = Prime {
            handle: self.handle,
            flags: (libc::O_CLOEXEC | libc::O_RDWR) as u32,
            fd: -1,
        };
        // SAFETY: struct drm_prime_handle, without pointers.
        unsafe { ioctl(self.device, BOTH, 0x2d, &mut p)? };
        // SAFETY: the kernel just made this descriptor for us.
        Ok(unsafe { OwnedFd::from_raw_fd(p.fd) })
    }
}

impl Drop for Scanout<'_> {
    fn drop(&mut self) {
        let mut handle = self.handle;
        // SAFETY: struct drm_mode_destroy_dumb is one u32.
        let _ = unsafe { ioctl(self.device, BOTH, 0xb4, &mut handle) };
    }
}

// ---- The libraries ----

struct Library(*mut c_void);

impl Library {
    fn open(name: &str) -> Result<Self, String> {
        let c = CString::new(name).expect("no zero in it");
        // SAFETY: a plain library name. The library stays open until the program ends.
        let handle = unsafe { libc::dlopen(c.as_ptr(), libc::RTLD_NOW | libc::RTLD_GLOBAL) };
        if handle.is_null() {
            return Err(format!("{name} does not open"));
        }
        Ok(Self(handle))
    }
    /// `F` has to be the C type of the function called `name`.
    unsafe fn get<F: Copy>(&self, name: &str) -> Result<F, String> {
        assert_eq!(size_of::<F>(), size_of::<*mut c_void>());
        let c = CString::new(name).expect("no zero in it");
        // SAFETY: an open library and a name with a zero at its end.
        let f = unsafe { libc::dlsym(self.0, c.as_ptr()) };
        if f.is_null() {
            return Err(format!("the library has no {name}"));
        }
        // SAFETY: of the same size, and the caller vouches for the type.
        Ok(unsafe { transmute_copy(&f) })
    }
}

macro_rules! table {
    ($name:ident { $($field:ident = $symbol:literal: fn($($arg:ty),*) $(-> $ret:ty)?;)* }) => {
        #[derive(Clone, Copy)]
        struct $name { $($field: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)* }
        impl $name {
            fn load(library: &Library) -> Result<Self, String> {
                // SAFETY: the types are those of the EGL, OpenGL ES and GBM headers.
                Ok(unsafe { Self { $($field: library.get($symbol)?,)* } })
            }
        }
    };
}

type Ptr = *mut c_void;

table!(Egl {
    proc_address = "eglGetProcAddress": fn(*const c_char) -> Ptr;
    initialize = "eglInitialize": fn(Ptr, *mut c_int, *mut c_int) -> c_uint;
    terminate = "eglTerminate": fn(Ptr) -> c_uint;
    query = "eglQueryString": fn(Ptr, c_int) -> *const c_char;
    bind_api = "eglBindAPI": fn(c_uint) -> c_uint;
    create_context = "eglCreateContext": fn(Ptr, Ptr, Ptr, *const c_int) -> Ptr;
    make_current = "eglMakeCurrent": fn(Ptr, Ptr, Ptr, Ptr) -> c_uint;
    error = "eglGetError": fn() -> c_int;
});

table!(Gles {
    get_string = "glGetString": fn(c_uint) -> *const c_char;
    get_error = "glGetError": fn() -> c_uint;
    finish = "glFinish": fn();
    viewport = "glViewport": fn(c_int, c_int, c_int, c_int);
    scissor = "glScissor": fn(c_int, c_int, c_int, c_int);
    enable = "glEnable": fn(c_uint);
    disable = "glDisable": fn(c_uint);
    clear_color = "glClearColor": fn(f32, f32, f32, f32);
    clear = "glClear": fn(c_uint);
    read_pixels = "glReadPixels": fn(c_int, c_int, c_int, c_int, c_uint, c_uint, Ptr);
    gen_textures = "glGenTextures": fn(c_int, *mut c_uint);
    bind_texture = "glBindTexture": fn(c_uint, c_uint);
    tex_image = "glTexImage2D": fn(c_uint, c_int, c_int, c_int, c_int, c_int, c_uint, c_uint, *const c_void);
    tex_parameter = "glTexParameteri": fn(c_uint, c_uint, c_int);
    generate_mipmap = "glGenerateMipmap": fn(c_uint);
    gen_framebuffers = "glGenFramebuffers": fn(c_int, *mut c_uint);
    bind_framebuffer = "glBindFramebuffer": fn(c_uint, c_uint);
    framebuffer_texture = "glFramebufferTexture2D": fn(c_uint, c_uint, c_uint, c_uint, c_int);
    gen_renderbuffers = "glGenRenderbuffers": fn(c_int, *mut c_uint);
    bind_renderbuffer = "glBindRenderbuffer": fn(c_uint, c_uint);
    renderbuffer_storage = "glRenderbufferStorage": fn(c_uint, c_uint, c_int, c_int);
    framebuffer_renderbuffer = "glFramebufferRenderbuffer": fn(c_uint, c_uint, c_uint, c_uint);
    framebuffer_status = "glCheckFramebufferStatus": fn(c_uint) -> c_uint;
    create_shader = "glCreateShader": fn(c_uint) -> c_uint;
    shader_source = "glShaderSource": fn(c_uint, c_int, *const *const c_char, *const c_int);
    compile_shader = "glCompileShader": fn(c_uint);
    shader_iv = "glGetShaderiv": fn(c_uint, c_uint, *mut c_int);
    shader_log = "glGetShaderInfoLog": fn(c_uint, c_int, *mut c_int, *mut u8);
    create_program = "glCreateProgram": fn() -> c_uint;
    attach_shader = "glAttachShader": fn(c_uint, c_uint);
    link_program = "glLinkProgram": fn(c_uint);
    program_iv = "glGetProgramiv": fn(c_uint, c_uint, *mut c_int);
    use_program = "glUseProgram": fn(c_uint);
    uniform_location = "glGetUniformLocation": fn(c_uint, *const c_char) -> c_int;
    uniform4f = "glUniform4f": fn(c_int, f32, f32, f32, f32);
    uniform1ui = "glUniform1ui": fn(c_int, c_uint);
    gen_buffers = "glGenBuffers": fn(c_int, *mut c_uint);
    bind_buffer = "glBindBuffer": fn(c_uint, c_uint);
    buffer_data = "glBufferData": fn(c_uint, isize, *const c_void, c_uint);
    vertex_attrib = "glVertexAttribPointer": fn(c_uint, c_int, c_uint, u8, c_int, *const c_void);
    enable_attrib = "glEnableVertexAttribArray": fn(c_uint);
    draw_arrays = "glDrawArrays": fn(c_uint, c_int, c_int);
    blend_func = "glBlendFunc": fn(c_uint, c_uint);
    depth_func = "glDepthFunc": fn(c_uint);
});

table!(Gbm {
    create_device = "gbm_create_device": fn(c_int) -> Ptr;
    bo_create = "gbm_bo_create": fn(Ptr, u32, u32, u32, u32) -> Ptr;
    bo_fd = "gbm_bo_get_fd": fn(Ptr) -> c_int;
    bo_stride = "gbm_bo_get_stride": fn(Ptr) -> u32;
});

/// Which device draws.
pub enum On<'a> {
    /// The render device with this path
    Chip(&'a str),
    /// The processor
    Software,
    /// The display's device, as a compositor does it: the library finds the chip that belongs to it
    Display(&'a File),
}

pub const COLOR: c_uint = 0x4000;
pub const DEPTH: c_uint = 0x100;
pub const BLEND: c_uint = 0x0be2;
pub const DEPTH_TEST: c_uint = 0x0b71;
pub const SCISSOR: c_uint = 0x0c11;
pub const LINEAR: c_int = 0x2601;
pub const NEAREST_MIPMAP_NEAREST: c_int = 0x2700;
pub const LINEAR_MIPMAP_NEAREST: c_int = 0x2701;

const TEXTURE_2D: c_uint = 0x0de1;
const RGBA: c_uint = 0x1908;
const UNSIGNED_BYTE: c_uint = 0x1401;
const FRAMEBUFFER: c_uint = 0x8d40;
const RENDERBUFFER: c_uint = 0x8d41;
const ARRAY_BUFFER: c_uint = 0x8892;
const XRGB8888: u32 = 0x3432_5258;
const NONE: c_int = 0x3038;

/// An OpenGL ES 3 context without a window. One at a time, on the thread that made it.
pub struct Gl {
    egl: Egl,
    gl: Gles,
    display: Ptr,
    gbm: Option<(Gbm, Ptr)>,
    pub vendor: String,
}

fn text(s: *const c_char) -> String {
    if s.is_null() {
        return String::new();
    }
    // SAFETY: the libraries give strings that end in zero and live as long as they do.
    unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned()
}

impl Gl {
    pub fn new(on: On) -> Result<Self, String> {
        let egl = Egl::load(&Library::open("libEGL.so.1")?)?;
        let gl = Gles::load(&Library::open("libGLESv2.so.2")?)?;
        let fail = |what: &str| {
            // SAFETY: no arguments.
            format!("{what} failed, EGL error {:#x}", unsafe { (egl.error)() })
        };
        type GetPlatformDisplay = unsafe extern "C" fn(c_uint, Ptr, *const c_int) -> Ptr;
        // SAFETY: the types are those of EGL_EXT_platform_base.
        let get_display: GetPlatformDisplay =
            unsafe { extension(&egl, "eglGetPlatformDisplayEXT")? };
        let mut gbm = None;
        let (platform, native) = match on {
            On::Display(card) => {
                let g = Gbm::load(&Library::open("libgbm.so.1")?)?;
                // SAFETY: an open device, which the caller keeps open for as long as the program runs.
                let device = unsafe { (g.create_device)(card.as_raw_fd()) };
                if device.is_null() {
                    return Err("GBM does not accept the display's device".into());
                }
                gbm = Some((g, device));
                (0x31d7, device)
            }
            On::Chip(path) => (0x313f, device(&egl, Some(path))?),
            On::Software => (0x313f, device(&egl, None)?),
        };
        // SAFETY: a device of the kind the platform number says, and no attributes.
        let display = unsafe { get_display(platform, native, null()) };
        // SAFETY: EGL takes null for the version's numbers.
        if display.is_null() || unsafe { (egl.initialize)(display, null_mut(), null_mut()) } == 0 {
            return Err(fail("eglInitialize"));
        }
        // SAFETY: an initialized display. 0x3053 is EGL_VENDOR, 0x3055 is EGL_EXTENSIONS.
        let (vendor, extensions) = unsafe {
            (
                text((egl.query)(display, 0x3053)),
                text((egl.query)(display, 0x3055)),
            )
        };
        for need in ["EGL_KHR_no_config_context", "EGL_KHR_surfaceless_context"] {
            if !extensions.contains(need) {
                return Err(format!("EGL has no {need}"));
            }
        }
        // SAFETY: the attributes end in EGL_NONE; no config and no surface are allowed by the two extensions.
        unsafe {
            (egl.bind_api)(0x30a0);
            let context =
                (egl.create_context)(display, null_mut(), null_mut(), [0x3098, 3, NONE].as_ptr());
            if context.is_null()
                || (egl.make_current)(display, null_mut(), null_mut(), context) == 0
            {
                return Err(fail("the OpenGL ES context"));
            }
        }
        Ok(Self {
            egl,
            gl,
            display,
            gbm,
            vendor,
        })
    }

    pub fn renderer(&self) -> String {
        // SAFETY: a context is current for as long as `self` lives. The same holds for every call below.
        text(unsafe { (self.gl.get_string)(0x1f01) })
    }
    pub fn version(&self) -> String {
        // SAFETY: see `renderer`.
        text(unsafe { (self.gl.get_string)(0x1f02) })
    }
    pub fn check(&self, what: &str) -> Result<(), String> {
        // SAFETY: see `renderer`.
        match unsafe { (self.gl.get_error)() } {
            0 => Ok(()),
            e => Err(format!("{what}: OpenGL error {e:#x}")),
        }
    }
    pub fn finish(&self) {
        // SAFETY: see `renderer`.
        unsafe { (self.gl.finish)() }
    }
    pub fn on(&self, what: c_uint, yes: bool) {
        // SAFETY: see `renderer`.
        unsafe {
            if yes {
                (self.gl.enable)(what)
            } else {
                (self.gl.disable)(what)
            }
        }
    }
    pub fn scissor(&self, x: i32, y: i32, w: i32, h: i32) {
        // SAFETY: see `renderer`.
        unsafe { (self.gl.scissor)(x, y, w, h) }
    }
    pub fn clear(&self, color: [f32; 4], what: c_uint) {
        // SAFETY: see `renderer`.
        unsafe {
            (self.gl.clear_color)(color[0], color[1], color[2], color[3]);
            (self.gl.clear)(what);
        }
    }
    pub fn blend_over(&self) {
        // SAFETY: see `renderer`. Source alpha, one minus source alpha.
        unsafe { (self.gl.blend_func)(0x0302, 0x0303) }
    }
    pub fn nearer_wins(&self) {
        // SAFETY: see `renderer`.
        unsafe { (self.gl.depth_func)(0x0201) }
    }

    /// A new texture from RGBA bytes, or empty.
    pub fn texture(&self, w: i32, h: i32, pixels: Option<&[u8]>, min: c_int, mag: c_int) -> c_uint {
        if let Some(p) = pixels {
            assert_eq!(p.len(), (w * h * 4) as usize);
        }
        let mut name = 0;
        // SAFETY: see `renderer`. GL reads w * h * 4 bytes, which is checked above, or nothing for null.
        unsafe {
            (self.gl.gen_textures)(1, &mut name);
            (self.gl.bind_texture)(TEXTURE_2D, name);
            let data = pixels.map_or(null(), |p| p.as_ptr().cast());
            (self.gl.tex_image)(TEXTURE_2D, 0, 0x8058, w, h, 0, RGBA, UNSIGNED_BYTE, data);
            for (what, value) in [
                (0x2801, min),
                (0x2800, mag),
                (0x2802, 0x812f),
                (0x2803, 0x812f),
            ] {
                (self.gl.tex_parameter)(TEXTURE_2D, what, value);
            }
        }
        name
    }
    pub fn smaller_copies(&self) {
        // SAFETY: see `renderer`.
        unsafe { (self.gl.generate_mipmap)(TEXTURE_2D) }
    }

    /// From here on everything is drawn into `texture`.
    pub fn draw_into(&self, texture: c_uint, w: i32, h: i32, depth: bool) -> Result<(), String> {
        // SAFETY: see `renderer`. Each call writes one name.
        unsafe {
            let (mut fb, mut rb) = (0, 0);
            (self.gl.gen_framebuffers)(1, &mut fb);
            (self.gl.bind_framebuffer)(FRAMEBUFFER, fb);
            (self.gl.framebuffer_texture)(FRAMEBUFFER, 0x8ce0, TEXTURE_2D, texture, 0);
            if depth {
                (self.gl.gen_renderbuffers)(1, &mut rb);
                (self.gl.bind_renderbuffer)(RENDERBUFFER, rb);
                (self.gl.renderbuffer_storage)(RENDERBUFFER, 0x81a6, w, h);
                (self.gl.framebuffer_renderbuffer)(FRAMEBUFFER, 0x8d00, RENDERBUFFER, rb);
            }
            (self.gl.viewport)(0, 0, w, h);
            match (self.gl.framebuffer_status)(FRAMEBUFFER) {
                0x8cd5 => self.check("framebuffer"),
                s => Err(format!("the framebuffer is not complete: {s:#x}")),
            }
        }
    }
    pub fn read(&self, w: i32, h: i32) -> Vec<u8> {
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        // SAFETY: see `renderer`. Rows of four-byte pixels need no padding, so GL writes just this much.
        unsafe {
            (self.gl.read_pixels)(0, 0, w, h, RGBA, UNSIGNED_BYTE, pixels.as_mut_ptr().cast())
        };
        pixels
    }

    pub fn program(&self, vertex: &str, fragment: &str) -> Result<c_uint, String> {
        // SAFETY: see `renderer`. The sources carry their lengths, and the log never gets more than its room.
        unsafe {
            let program = (self.gl.create_program)();
            for (kind, source) in [(0x8b31, vertex), (0x8b30, fragment)] {
                let shader = (self.gl.create_shader)(kind);
                (self.gl.shader_source)(
                    shader,
                    1,
                    &source.as_ptr().cast(),
                    &(source.len() as c_int),
                );
                (self.gl.compile_shader)(shader);
                let mut ok = 0;
                (self.gl.shader_iv)(shader, 0x8b81, &mut ok);
                if ok == 0 {
                    let (mut log, mut n) = ([0u8; 1024], 0);
                    (self.gl.shader_log)(shader, 1024, &mut n, log.as_mut_ptr());
                    let n = (n.max(0) as usize).min(log.len());
                    return Err(format!(
                        "a shader does not compile: {}",
                        String::from_utf8_lossy(&log[..n])
                    ));
                }
                (self.gl.attach_shader)(program, shader);
            }
            (self.gl.link_program)(program);
            let mut ok = 0;
            (self.gl.program_iv)(program, 0x8b82, &mut ok);
            if ok == 0 {
                return Err("a program does not link".into());
            }
            (self.gl.use_program)(program);
            Ok(program)
        }
    }
    pub fn set4(&self, program: c_uint, name: &CStr, v: [f32; 4]) {
        // SAFETY: see `renderer`. The place is asked for right here.
        unsafe {
            (self.gl.uniform4f)(
                (self.gl.uniform_location)(program, name.as_ptr()),
                v[0],
                v[1],
                v[2],
                v[3],
            )
        }
    }
    pub fn set_count(&self, program: c_uint, name: &CStr, v: u32) {
        // SAFETY: as above.
        unsafe { (self.gl.uniform1ui)((self.gl.uniform_location)(program, name.as_ptr()), v) }
    }
    /// Corners of triangles, `per_corner` numbers each, for the shader's input 0. `None`: the shader makes its own.
    pub fn triangles(&self, corners: Option<(&[f32], i32)>, count: i32) {
        // SAFETY: see `renderer`. GL copies the slice, and `count` corners fit in it.
        unsafe {
            if let Some((data, per_corner)) = corners {
                assert!(data.len() >= (count * per_corner) as usize);
                let mut buffer = 0;
                (self.gl.gen_buffers)(1, &mut buffer);
                (self.gl.bind_buffer)(ARRAY_BUFFER, buffer);
                (self.gl.buffer_data)(
                    ARRAY_BUFFER,
                    size_of_val(data) as isize,
                    data.as_ptr().cast(),
                    0x88e4,
                );
                (self.gl.vertex_attrib)(0, per_corner, 0x1406, 0, 0, null());
                (self.gl.enable_attrib)(0);
            }
            (self.gl.draw_arrays)(4, 0, count);
        }
    }

    /// A texture that is somebody else's memory: 32-bit pixels without tiles.
    pub fn import(&self, fd: &OwnedFd, w: i32, h: i32, pitch: u32) -> Result<c_uint, String> {
        type CreateImage = unsafe extern "C" fn(Ptr, Ptr, c_uint, Ptr, *const c_int) -> Ptr;
        type ImageTarget = unsafe extern "C" fn(c_uint, Ptr);
        let attributes = [
            0x3057,
            w,
            0x3056,
            h,
            0x3271,
            XRGB8888 as c_int,
            0x3272,
            fd.as_raw_fd(),
            0x3273,
            0,
            0x3274,
            pitch as c_int,
            NONE,
        ];
        let mut name = 0;
        // SAFETY: the types are those of EGL_KHR_image_base and GL_OES_EGL_image; the attributes end in EGL_NONE.
        unsafe {
            let create: CreateImage = extension(&self.egl, "eglCreateImageKHR")?;
            let target: ImageTarget = extension(&self.egl, "glEGLImageTargetTexture2DOES")?;
            let image = create(
                self.display,
                null_mut(),
                0x3270,
                null_mut(),
                attributes.as_ptr(),
            );
            if image.is_null() {
                return Err(format!(
                    "the chip does not take the display's memory, EGL error {:#x}",
                    (self.egl.error)()
                ));
            }
            (self.gl.gen_textures)(1, &mut name);
            (self.gl.bind_texture)(TEXTURE_2D, name);
            target(TEXTURE_2D, image);
        }
        self.check("import").map(|()| name)
    }

    /// A picture for the screen, made the way a compositor asks for it. Only with `On::Display`.
    pub fn screen_picture(&self, w: u32, h: u32) -> Result<(OwnedFd, u32), String> {
        let (g, device) = self.gbm.as_ref().ok_or("not on the display's device")?;
        // SAFETY: a live GBM device. 1 | 4 is "for the screen, drawn by the chip".
        unsafe {
            let bo = (g.bo_create)(*device, w, h, XRGB8888, 1 | 4);
            if bo.is_null() {
                return Err(format!(
                    "no picture for the screen: {}",
                    io::Error::last_os_error()
                ));
            }
            let fd = (g.bo_fd)(bo);
            if fd < 0 {
                return Err("the picture can't be shared".into());
            }
            Ok((OwnedFd::from_raw_fd(fd), (g.bo_stride)(bo)))
        }
    }
}

impl Drop for Gl {
    fn drop(&mut self) {
        // SAFETY: our own display. Nothing uses it afterwards.
        unsafe {
            (self.egl.make_current)(self.display, null_mut(), null_mut(), null_mut());
            (self.egl.terminate)(self.display);
        }
    }
}

/// The pixels behind a shared picture, as the processor sees them.
pub fn look_at(fd: &OwnedFd, bytes: usize) -> io::Result<Vec<u32>> {
    let words: Words = Words::map(fd.as_raw_fd(), bytes, 0)?;
    // struct dma_buf_sync { u64 flags }: 1 is reading, 4 is the end
    let sync = |mut flags: u64| {
        let number = (WRITE << 30) | (8 << 16) | ((b'b' as u32) << 8);
        // SAFETY: one u64, as the kernel's header says.
        if unsafe { libc::ioctl(fd.as_raw_fd(), number as _, &mut flags) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    };
    sync(1)?;
    let pixels = (0..words.len()).map(|i| words.get(i)).collect();
    sync(1 | 4)?;
    Ok(pixels)
}

/// `F` has to be the C type of the function called `name`.
unsafe fn extension<F: Copy>(egl: &Egl, name: &str) -> Result<F, String> {
    assert_eq!(size_of::<F>(), size_of::<Ptr>());
    let c = CString::new(name).expect("no zero in it");
    // SAFETY: a name with a zero at its end.
    let f = unsafe { (egl.proc_address)(c.as_ptr()) };
    if f.is_null() {
        return Err(format!("EGL has no {name}"));
    }
    // SAFETY: of the same size, and the caller vouches for the type.
    Ok(unsafe { transmute_copy(&f) })
}

/// EGL's own name for the render device at `path`, or for the processor.
fn device(egl: &Egl, path: Option<&str>) -> Result<Ptr, String> {
    type QueryDevices = unsafe extern "C" fn(c_int, *mut Ptr, *mut c_int) -> c_uint;
    type QueryString = unsafe extern "C" fn(Ptr, c_int) -> *const c_char;
    let (mut list, mut n) = ([null_mut(); 16], 0);
    // SAFETY: the types are those of EGL_EXT_device_enumeration and EGL_EXT_device_query. The list has 16 places.
    // 0x3377 is the render device's path.
    unsafe {
        let devices: QueryDevices = extension(egl, "eglQueryDevicesEXT")?;
        let string: QueryString = extension(egl, "eglQueryDeviceStringEXT")?;
        if devices(16, list.as_mut_ptr(), &mut n) == 0 {
            return Err("EGL lists no devices".into());
        }
        let found = list[..n.clamp(0, 16) as usize]
            .iter()
            .copied()
            .find(|&d| match path {
                None => text(string(d, 0x3055)).contains("EGL_MESA_device_software"),
                Some(p) => {
                    let extensions = text(string(d, 0x3055));
                    !extensions.contains("EGL_MESA_device_software")
                        && extensions.contains("EGL_EXT_device_drm_render_node")
                        && text(string(d, 0x3377)) == p
                }
            });
        // So that no later check trips over an extension that one device lacks
        (egl.error)();
        found.ok_or_else(|| format!("EGL has no device for {}", path.unwrap_or("the processor")))
    }
}
