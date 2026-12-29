//! Native FreeType 2 + HarfBuzz + Fontconfig text discovery, shaping & glyph rasterization
//! for CoreText / CoreGraphics / AppKit ABI.

use obuntu_platform::{try_platform, LibHandle};
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_long, c_uint, c_void, CStr, CString};
use std::sync::{Mutex, OnceLock};

const FT_LOAD_RENDER: i32 = 4;
const FT_PIXEL_MODE_MONO: u8 = 1;

// Exact x86_64/aarch64 Linux libfreetype.so.6 struct offsets (verified against freetype.h)
const FT_FACE_GLYPH_OFFSET: usize = 152;
const FT_SLOT_ADVANCE_OFFSET: usize = 128;
const FT_SLOT_BITMAP_OFFSET: usize = 152;
const FT_SLOT_BITMAP_LEFT_OFFSET: usize = 192;
const FT_SLOT_BITMAP_TOP_OFFSET: usize = 196;

#[cfg(not(target_os = "windows"))]
unsafe fn dlopen(name: *const c_char, _flags: c_int) -> *mut c_void {
    if name.is_null() {
        return std::ptr::null_mut();
    }
    let Ok(s) = unsafe { CStr::from_ptr(name) }.to_str() else {
        return std::ptr::null_mut();
    };
    try_platform()
        .and_then(|p| p.exec.open_library(s, false).ok())
        .map_or(std::ptr::null_mut(), |h| h.0 as *mut c_void)
}

unsafe fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void {
    if handle.is_null() || symbol.is_null() {
        return std::ptr::null_mut();
    }
    let Ok(name) = unsafe { CStr::from_ptr(symbol) }.to_str() else {
        return std::ptr::null_mut();
    };
    try_platform()
        .and_then(|p| p.exec.get_symbol(LibHandle(handle as usize), name))
        .map_or(std::ptr::null_mut(), |a| a as *mut c_void)
}

#[cfg(not(target_os = "windows"))]
const RTLD_LAZY: c_int = 1;

#[derive(Debug, Clone, Copy)]
pub struct ShapedGlyph {
    pub codepoint: u32,
    pub cluster: u32,
    pub x_advance: i32,
    pub y_advance: i32,
    pub x_offset: i32,
    pub y_offset: i32,
}

/// Anti-aliased 8-bit alpha glyph bitmap rasterized by FreeType 2.
#[derive(Debug, Clone)]
pub struct RasterizedGlyph {
    pub glyph_index: u32,
    pub width: u32,
    pub height: u32,
    pub left: i32,
    pub top: i32,
    pub advance_x_26_6: i32,
    pub bitmap: Vec<u8>,
    /// For a glyph with colours of its own, as emoji have: red, green, blue and alpha.
    pub color: Option<Vec<u8>>,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct HbGlyphInfo {
    codepoint: u32,
    mask: u32,
    cluster: u32,
    var1: u32,
    var2: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct HbGlyphPosition {
    x_advance: i32,
    y_advance: i32,
    x_offset: i32,
    y_offset: i32,
    var: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct FtBitmap {
    rows: u32,
    width: u32,
    pitch: i32,
    _pad: u32,
    buffer: *const u8,
    num_grays: u16,
    pixel_mode: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct FtBitmapSize {
    height: i16,
    width: i16,
    size: c_long,
    x_ppem: c_long,
    y_ppem: c_long,
}
const FT_PIXEL_MODE_BGRA: u8 = 7;
const FT_FACE_NUM_FIXED_SIZES_OFFSET: usize = 56;
const FT_FACE_AVAILABLE_SIZES_OFFSET: usize = 64;

/// Whether a character is usually shown as a coloured picture.
fn is_emoji(c: char) -> bool {
    matches!(c, '\u{1f000}'..='\u{1faff}' | '\u{231a}' | '\u{231b}' | '\u{23e9}'..='\u{23ec}' | '\u{23f0}' | '\u{23f3}' | '\u{2614}' | '\u{2615}' | '\u{2648}'..='\u{2653}' | '\u{26a1}' | '\u{26bd}' | '\u{26be}' | '\u{2705}' | '\u{270a}' | '\u{270b}' | '\u{2728}' | '\u{274c}' | '\u{2753}'..='\u{2755}' | '\u{2757}' | '\u{2795}'..='\u{2797}' | '\u{2b50}' | '\u{2b55}')
}
/// A picture of premultiplied blue, green, red and alpha made smaller, each pixel the mean of
/// those it covers; as plain red, green, blue and alpha.
unsafe fn smaller(from: *const u8, pitch: usize, (w, h): (u32, u32), (nw, nh): (u32, u32)) -> Vec<u8> {
    let mut out = Vec::with_capacity((nw * nh * 4) as usize);
    let span = |i: u32, n: u32, of: u32| ((i as u64 * of as u64 / n as u64) as usize, (((i as u64 + 1) * of as u64).div_ceil(n as u64) as usize).min(of as usize));
    for y in 0..nh {
        let (y0, y1) = span(y, nh, h);
        for x in 0..nw {
            let (x0, x1) = span(x, nw, w);
            let mut sum = [0u32; 4];
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let p = unsafe { from.add(sy * pitch + sx * 4) };
                    (0..4).for_each(|i| sum[i] += unsafe { *p.add(i) } as u32);
                }
            }
            let n = ((y1 - y0) * (x1 - x0)).max(1) as u32;
            let a = sum[3] / n;
            let plain = |c: u32| if a == 0 { 0 } else { (c / n * 255 / a).min(255) as u8 };
            out.extend([plain(sum[2]), plain(sum[1]), plain(sum[0]), a as u8]);
        }
    }
    out
}

/// Glyphs in the order they are shown, each with its font.
pub type Shaped = std::sync::Arc<[(std::sync::Arc<str>, ShapedGlyph)]>;

/// The kind of a font that comes with a Mac, and its style, by the name of its family or its own
/// full name, as `Menlo-Bold`.
fn apple_font(name: &str) -> Option<(&'static str, String)> {
    let (family, face) = name.split_once('-').unwrap_or((name, ""));
    let plain: String = family.chars().filter(|c| !matches!(c, ' ' | '.')).collect::<String>().to_ascii_lowercase();
    const FIXED: [&str; 7] = ["sfmono", "sfnsmono", "menlo", "monaco", "courier", "andalemono", "applesystemuifontmonospaced"];
    const PLAIN: [&str; 9] = ["sfpro", "sfprotext", "sfprodisplay", "sfcompact", "sfns", "sfnstext", "applesystemuifont", "helvetica", "helveticaneue"];
    let kind = if FIXED.contains(&plain.as_str()) {
        "monospace"
    } else if PLAIN.contains(&plain.as_str()) || plain.starts_with("applesystemuifont") {
        "sans-serif"
    } else {
        return None;
    };
    let face = format!("{face} {plain}").to_ascii_lowercase();
    let mut style = String::new();
    // The more particular first: half of "semibold" is another.
    if let Some(w) = [("semibold", ":semibold"), ("demibold", ":semibold"), ("heavy", ":black"), ("black", ":black"), ("bold", ":bold"), ("medium", ":medium"), ("ultralight", ":extralight"), ("thin", ":thin"), ("light", ":light")].iter().find(|w| face.contains(w.0)) {
        style.push_str(w.1);
    }
    if face.contains("italic") || face.contains("oblique") {
        style.push_str(":italic");
    }
    Some((kind, style))
}

/// A size as HarfBuzz takes it.
fn scale_of(size_pt: f64) -> c_int {
    (size_pt.max(1.0) * 64.0) as c_int
}

struct FtState {
    ft_library: *mut c_void,
    faces: HashMap<String, usize>,
}
/// Fonts ready to shape with, by path: reading a file for every word is slow.
#[derive(Default)]
struct HbState {
    fonts: HashMap<String, usize>,
    /// Which font has a character that the one asked for has not.
    fallbacks: HashMap<(char, bool), Option<String>>,
    drawn: HashMap<(std::sync::Arc<str>, u32, u32), Option<std::sync::Arc<RasterizedGlyph>>>,
    /// Text that was shaped, by font, size and words: the same is asked for whenever it is measured or drawn.
    shaped: HashMap<String, HashMap<c_int, HashMap<String, Shaped>>>,
    shaped_count: usize,
}

unsafe impl Send for FtState {}

#[repr(C)]
pub struct FcFontSet {
    nfont: c_int,
    sfont: c_int,
    fonts: *mut *mut c_void,
}

/// One installed face: Fontconfig weight (0 thin .. 80 regular .. 200 bold .. 210 black),
/// slant (0 roman, 100 italic, 110 oblique) and spacing.
#[derive(Clone, Debug, PartialEq)]
pub struct InstalledFont {
    pub family: String,
    pub style: String,
    pub postscript_name: String,
    pub weight: i32,
    pub slant: i32,
    pub monospace: bool,
    pub path: String,
}

pub struct TextEngine {
    fc_lib: *mut c_void,
    ft_lib: *mut c_void,
    hb_lib: *mut c_void,
    font_cache: Mutex<HashMap<String, String>>,
    ft_state: Mutex<FtState>,
    hb_state: Mutex<HbState>,
}

unsafe impl Send for TextEngine {}
unsafe impl Sync for TextEngine {}

static TEXT_ENGINE: OnceLock<TextEngine> = OnceLock::new();

impl TextEngine {
    pub fn global() -> &'static Self {
        TEXT_ENGINE.get_or_init(|| Self {
            #[cfg(target_os = "windows")]
            fc_lib: std::ptr::null_mut(),
            #[cfg(target_os = "windows")]
            ft_lib: std::ptr::null_mut(),
            #[cfg(target_os = "windows")]
            hb_lib: std::ptr::null_mut(),
            #[cfg(not(target_os = "windows"))]
            fc_lib: unsafe { dlopen(b"libfontconfig.so.1\0".as_ptr() as *const c_char, RTLD_LAZY) },
            #[cfg(not(target_os = "windows"))]
            ft_lib: unsafe { dlopen(b"libfreetype.so.6\0".as_ptr() as *const c_char, RTLD_LAZY) },
            #[cfg(not(target_os = "windows"))]
            hb_lib: unsafe { dlopen(b"libharfbuzz.so.0\0".as_ptr() as *const c_char, RTLD_LAZY) },
            font_cache: Mutex::new(HashMap::new()),
            ft_state: Mutex::new(FtState {
                ft_library: std::ptr::null_mut(),
                faces: HashMap::new(),
            }),
            hb_state: Mutex::new(HbState::default()),
        })
    }

    pub fn is_available(&self) -> bool {
        !self.fc_lib.is_null() && !self.ft_lib.is_null() && !self.hb_lib.is_null()
    }

    /// Resolve a font family (e.g. "sans-serif", "SF Pro", "Menlo") to a concrete TTF/OTF path via Fontconfig.
    pub fn resolve_font_path(&self, family: &str) -> Option<String> {
        if let Ok(cache) = self.font_cache.lock() {
            if let Some(p) = cache.get(family) {
                return Some(p.clone());
            }
        }
        if self.fc_lib.is_null() {
            #[cfg(target_os = "windows")]
            {
                let (name, _style) = family.split_at(family.find(':').unwrap_or(family.len()));
                let lower = name.to_ascii_lowercase();
                let cand = if lower.contains("mono") || lower.contains("menlo") || lower.contains("courier") || lower.contains("consola") {
                    r"C:\Windows\Fonts\consola.ttf"
                } else if (lower.contains("serif") && !lower.contains("sans")) || lower.contains("times") {
                    r"C:\Windows\Fonts\times.ttf"
                } else if lower.contains("emoji") {
                    r"C:\Windows\Fonts\seguiemj.ttf"
                } else {
                    r"C:\Windows\Fonts\segoeui.ttf"
                };
                if std::path::Path::new(cand).exists() {
                    let s = cand.to_string();
                    if let Ok(mut cache) = self.font_cache.lock() {
                        cache.insert(family.to_string(), s.clone());
                    }
                    return Some(s);
                }
            }
            return None;
        }
        // A style can follow the family's name, as in "SF Pro:bold".
        let (name, style) = family.split_at(family.find(':').unwrap_or(family.len()));
        let like = apple_font(name);
        let mapped = like.as_ref().map_or(name, |l| l.0);
        let style = match &like {
            Some((_, said)) if style.is_empty() => said.as_str(),
            _ => style,
        };
        let resolved = unsafe {
            macro_rules! fc { ($n:literal, $t:ty) => { std::mem::transmute::<_, $t>(dlsym(self.fc_lib, concat!($n, "\0").as_ptr() as *const c_char)) }; }
            let fc_init = fc!("FcInitLoadConfigAndFonts", extern "C" fn() -> *mut c_void);
            let fc_name_parse = fc!("FcNameParse", extern "C" fn(*const c_char) -> *mut c_void);
            let fc_cfg_sub = fc!("FcConfigSubstitute", extern "C" fn(*mut c_void, *mut c_void, c_int) -> c_int);
            let fc_def_sub = fc!("FcDefaultSubstitute", extern "C" fn(*mut c_void));
            let fc_font_match = fc!("FcFontMatch", extern "C" fn(*mut c_void, *mut c_void, *mut c_int) -> *mut c_void);
            let fc_pat_get_str = fc!("FcPatternGetString", extern "C-unwind" fn(*mut c_void, *const c_char, c_int, *mut *const c_char) -> c_int);
            let fc_pat_destroy = fc!("FcPatternDestroy", extern "C" fn(*mut c_void));

            // Read once: it takes milliseconds, and there are many names.
            static SETTINGS: Mutex<usize> = Mutex::new(0);
            let mut settings = SETTINGS.lock().unwrap_or_else(|e| e.into_inner());
            if *settings == 0 {
                *settings = fc_init() as usize;
            }
            let cfg = *settings as *mut c_void;
            if cfg.is_null() { return None; }
            let cname = CString::new(format!("{mapped}{style}")).ok()?;
            let pat = fc_name_parse(cname.as_ptr());
            if pat.is_null() {
                return None;
            }
            fc_cfg_sub(cfg, pat, 0);
            fc_def_sub(pat);
            let mut result = 0;
            let matched = fc_font_match(cfg, pat, &mut result);
            let mut out = None;
            if !matched.is_null() {
                let mut file_ptr: *const c_char = std::ptr::null();
                if fc_pat_get_str(matched, b"file\0".as_ptr() as *const c_char, 0, &mut file_ptr) == 0
                    && !file_ptr.is_null()
                {
                    out = Some(CStr::from_ptr(file_ptr).to_string_lossy().into_owned());
                }
                fc_pat_destroy(matched);
            }
            fc_pat_destroy(pat);
            out
        };
        if let Some(ref p) = resolved {
            if let Ok(mut cache) = self.font_cache.lock() {
                cache.insert(family.to_owned(), p.clone());
            }
        }
        resolved
    }

    /// Has a name mean the font in a file.
    pub fn know(&self, name: &str, path: &str) {
        if let Ok(mut cache) = self.font_cache.lock() {
            cache.insert(name.to_owned(), path.to_owned());
        }
    }
    /// A file is not to be used for any name any more.
    pub fn forget(&self, path: &str) {
        if let Ok(mut cache) = self.font_cache.lock() {
            cache.retain(|_, p| p != path);
        }
        if let Ok(mut state) = self.hb_state.lock() {
            state.shaped.clear();
            state.shaped_count = 0;
        }
    }

    /// Every installed font face Fontconfig knows, sorted by family then style.
    pub fn installed_fonts(&self) -> Vec<InstalledFont> {
        if self.fc_lib.is_null() {
            #[cfg(target_os = "windows")]
            {
                let entries = [
                    ("Segoe UI", "Regular", "SegoeUI", 80, false, r"C:\Windows\Fonts\segoeui.ttf"),
                    ("Segoe UI", "Bold", "SegoeUI-Bold", 200, false, r"C:\Windows\Fonts\segoeuib.ttf"),
                    ("Arial", "Regular", "ArialMT", 80, false, r"C:\Windows\Fonts\arial.ttf"),
                    ("Consolas", "Regular", "Consolas", 80, true, r"C:\Windows\Fonts\consola.ttf"),
                    ("Courier New", "Regular", "CourierNewPSMT", 80, true, r"C:\Windows\Fonts\cour.ttf"),
                    ("Times New Roman", "Regular", "TimesNewRomanPSMT", 80, false, r"C:\Windows\Fonts\times.ttf"),
                    ("Calibri", "Regular", "Calibri", 80, false, r"C:\Windows\Fonts\calibri.ttf"),
                    ("Verdana", "Regular", "Verdana", 80, false, r"C:\Windows\Fonts\verdana.ttf"),
                    ("Georgia", "Regular", "Georgia", 80, false, r"C:\Windows\Fonts\georgia.ttf"),
                    ("Tahoma", "Regular", "Tahoma", 80, false, r"C:\Windows\Fonts\tahoma.ttf"),
                ];
                let mut out: Vec<InstalledFont> = entries
                    .iter()
                    .filter(|e| std::path::Path::new(e.5).exists())
                    .map(|e| InstalledFont {
                        family: e.0.into(),
                        style: e.1.into(),
                        postscript_name: e.2.into(),
                        weight: e.3,
                        slant: 0,
                        monospace: e.4,
                        path: e.5.into(),
                    })
                    .collect();
                out.sort_by(|a, b| a.family.cmp(&b.family).then(a.weight.cmp(&b.weight)));
                return out;
            }
            #[cfg(not(target_os = "windows"))]
            return Vec::new();
        }
        let mut out = unsafe {
            macro_rules! fc { ($n:literal, $t:ty) => { std::mem::transmute::<_, $t>(dlsym(self.fc_lib, concat!($n, "\0").as_ptr() as *const c_char)) }; }
            let fc_init = fc!("FcInitLoadConfigAndFonts", extern "C" fn() -> *mut c_void);
            let fc_pat_create = fc!("FcPatternCreate", extern "C" fn() -> *mut c_void);
            let fc_os_build = fc!("FcObjectSetCreate", extern "C" fn() -> *mut c_void);
            let fc_os_add = fc!("FcObjectSetAdd", extern "C-unwind" fn(*mut c_void, *const c_char) -> c_int);
            let fc_font_list = fc!("FcFontList", extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> *mut FcFontSet);
            let fc_pat_get_str = fc!("FcPatternGetString", extern "C-unwind" fn(*mut c_void, *const c_char, c_int, *mut *const c_char) -> c_int);
            let fc_pat_get_int = fc!("FcPatternGetInteger", extern "C-unwind" fn(*mut c_void, *const c_char, c_int, *mut c_int) -> c_int);
            let fc_set_destroy = fc!("FcFontSetDestroy", extern "C" fn(*mut FcFontSet));
            let fc_os_destroy = fc!("FcObjectSetDestroy", extern "C" fn(*mut c_void));
            let fc_pat_destroy = fc!("FcPatternDestroy", extern "C" fn(*mut c_void));
            let fc_cfg_destroy = fc!("FcConfigDestroy", extern "C" fn(*mut c_void));
            let cfg = fc_init();
            if cfg.is_null() {
                return Vec::new();
            }
            let pat = fc_pat_create();
            let os = fc_os_build();
            for k in [&b"family\0"[..], b"style\0", b"postscriptname\0", b"weight\0", b"slant\0", b"spacing\0", b"file\0"] {
                fc_os_add(os, k.as_ptr() as *const c_char);
            }
            let set = fc_font_list(cfg, pat, os);
            let mut fonts = Vec::new();
            if !set.is_null() {
                let fs = &*set;
                for i in 0..fs.nfont.max(0) as usize {
                    let p = *fs.fonts.add(i);
                    let get_s = |k: &[u8]| {
                        let mut v: *const c_char = std::ptr::null();
                        (fc_pat_get_str(p, k.as_ptr() as *const c_char, 0, &mut v) == 0 && !v.is_null())
                            .then(|| CStr::from_ptr(v).to_string_lossy().into_owned())
                    };
                    let get_i = |k: &[u8], d: c_int| {
                        let mut v: c_int = d;
                        if fc_pat_get_int(p, k.as_ptr() as *const c_char, 0, &mut v) == 0 { v } else { d }
                    };
                    let Some(family) = get_s(b"family\0") else { continue };
                    fonts.push(InstalledFont {
                        style: get_s(b"style\0").unwrap_or_else(|| "Regular".into()),
                        postscript_name: get_s(b"postscriptname\0").unwrap_or_else(|| family.replace(' ', "")),
                        family,
                        weight: get_i(b"weight\0", 80),
                        slant: get_i(b"slant\0", 0),
                        monospace: get_i(b"spacing\0", 0) >= 100,
                        path: get_s(b"file\0").unwrap_or_default(),
                    });
                }
                fc_set_destroy(set);
            }
            fc_os_destroy(os);
            fc_pat_destroy(pat);
            fc_cfg_destroy(cfg);
            fonts
        };
        out.sort_by(|a, b| a.family.cmp(&b.family).then(a.weight.cmp(&b.weight)).then(a.slant.cmp(&b.slant)).then(a.style.cmp(&b.style)));
        out.dedup_by(|a, b| a.postscript_name == b.postscript_name);
        out
    }

    /// Shape a UTF-8 string using native HarfBuzz + default sans-serif font.
    pub fn shape_text(&self, text: &str, size_pt: f64) -> Vec<ShapedGlyph> {
        let Some(font_path) = self.resolve_font_path("sans-serif") else {
            return Vec::new();
        };
        self.shape_text_with_font(&font_path, text, size_pt)
    }

    /// The font at a path, opened once.
    fn hb_font(&self, state: &mut HbState, path: &str) -> Option<*mut c_void> {
        if let Some(&f) = state.fonts.get(path) {
            return Some(f as *mut c_void);
        }
        let cpath = CString::new(path).ok()?;
        let font = unsafe {
            macro_rules! hb { ($n:literal, $t:ty) => { std::mem::transmute::<_, $t>(dlsym(self.hb_lib, concat!($n, "\0").as_ptr() as *const c_char)) }; }
            let blob = hb!("hb_blob_create_from_file", extern "C" fn(*const c_char) -> *mut c_void)(cpath.as_ptr());
            let face = hb!("hb_face_create", extern "C" fn(*mut c_void, c_uint) -> *mut c_void)(blob, 0);
            hb!("hb_font_create", extern "C" fn(*mut c_void) -> *mut c_void)(face)
        };
        state.fonts.insert(path.to_owned(), font as usize);
        Some(font)
    }

    /// Whether a font has a character.
    pub fn covers(&self, path: &str, c: char) -> bool {
        if self.hb_lib.is_null() {
            return true;
        }
        let mut state = self.hb_state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(font) = self.hb_font(&mut state, path) else { return true };
        let mut glyph = 0u32;
        let nominal: extern "C" fn(*mut c_void, u32, *mut u32) -> c_int = unsafe { std::mem::transmute(dlsym(self.hb_lib, c"hb_font_get_nominal_glyph".as_ptr())) };
        nominal(font, c as u32, &mut glyph) != 0
    }

    /// The font the desktop would show a character in, if any has it.
    pub fn font_with(&self, c: char, bold: bool) -> Option<String> {
        if let Some(known) = self.hb_state.lock().unwrap_or_else(|e| e.into_inner()).fallbacks.get(&(c, bold)) {
            return known.clone();
        }
        let family = if is_emoji(c) { "emoji" } else { "sans-serif" };
        let name = format!("{family}{}:charset={:x}", if bold { ":bold" } else { "" }, c as u32);
        let found = self.resolve_font_path(&name).filter(|p| self.covers(p, c));
        self.hb_state.lock().unwrap_or_else(|e| e.into_inner()).fallbacks.insert((c, bold), found.clone());
        found
    }

    /// Splits text where the font has to change: a character the font lacks is shown in one
    /// that has it, together with what joins on to it.
    pub fn runs(&self, path: &str, text: &str) -> Vec<(String, std::ops::Range<usize>)> {
        let mut out: Vec<(String, std::ops::Range<usize>)> = Vec::new();
        if text.is_ascii() {
            // Every text font has these.
            return if text.is_empty() { out } else { vec![(path.to_owned(), 0..text.len())] };
        }
        let bold = path.to_lowercase().contains("bold");
        let mut chars = text.char_indices().peekable();
        while let Some((i, c)) = chars.next() {
            let end = i + c.len_utf8();
            // Marks, joiners and variation selectors stay with what they follow.
            const JOINER: char = '\u{200d}';
            let joins = matches!(c, '\u{300}'..='\u{36f}' | '\u{fe00}'..='\u{fe0f}' | JOINER | '\u{20d0}'..='\u{20ff}' | '\u{1f3fb}'..='\u{1f3ff}') || text[..i].ends_with(JOINER);
            if joins {
                if let Some(last) = out.last_mut() {
                    last.1.end = end;
                    continue;
                }
            }
            // A selector after it asks for its picture.
            let pictured = chars.peek().is_some_and(|n| n.1 == '\u{fe0f}');
            let font = if c.is_whitespace() || c.is_control() {
                path.to_owned()
            } else if !(is_emoji(c) && c as u32 > 0xffff || pictured) && self.covers(path, c) {
                path.to_owned()
            } else if pictured {
                self.resolve_font_path("emoji").filter(|p| self.covers(p, c)).or_else(|| self.font_with(c, bold)).unwrap_or_else(|| path.to_owned())
            } else {
                self.font_with(c, bold).unwrap_or_else(|| path.to_owned())
            };
            match out.last_mut() {
                Some(l) if l.0 == font => l.1.end = end,
                _ => out.push((font, i..end)),
            }
        }
        out
    }

    /// Shapes text in a font and those that stand in for it: each glyph with its font.
    pub fn shape_with_fallback(&self, path: &str, text: &str, size_pt: f64) -> Shaped {
        // Long text is seldom asked for twice.
        const LONGEST: usize = 256;
        const MOST: usize = 2048;
        let lock = || self.hb_state.lock().unwrap_or_else(|e| e.into_inner());
        let scale = scale_of(size_pt);
        let keep = text.len() <= LONGEST;
        if keep {
            if let Some(known) = lock().shaped.get(path).and_then(|f| f.get(&scale)?.get(text)) {
                return known.clone();
            }
        }
        let mut out = Vec::new();
        for (font, range) in self.runs(path, text) {
            let name: std::sync::Arc<str> = font.as_str().into();
            out.extend(self.shape_text_with_font(&font, &text[range.clone()], size_pt).into_iter().map(|g| (name.clone(), ShapedGlyph { cluster: g.cluster + range.start as u32, ..g })));
        }
        let out: Shaped = out.into();
        if keep {
            let mut state = lock();
            if state.shaped_count >= MOST {
                state.shaped.clear();
                state.shaped_count = 0;
            }
            state.shaped_count += 1;
            state.shaped.entry(path.to_owned()).or_default().entry(scale).or_default().insert(text.to_owned(), out.clone());
        }
        out
    }

    /// Shape a UTF-8 string with a specific TTF/OTF font path via HarfBuzz (or native Win32 GDI32 on Windows).
    pub fn shape_text_with_font(&self, font_path: &str, text: &str, size_pt: f64) -> Vec<ShapedGlyph> {
        if text.is_empty() {
            return Vec::new();
        }
        if self.hb_lib.is_null() {
            #[cfg(target_os = "windows")]
            {
                return win32_gdi_shape_text(font_path, text, size_pt);
            }
            #[cfg(not(target_os = "windows"))]
            {
                return Vec::new();
            }
        }
        unsafe {
            macro_rules! hb { ($n:literal, $t:ty) => { std::mem::transmute::<_, $t>(dlsym(self.hb_lib, concat!($n, "\0").as_ptr() as *const c_char)) }; }
            let hb_font_set_scale = hb!("hb_font_set_scale", extern "C" fn(*mut c_void, c_int, c_int));
            let hb_buf_create = hb!("hb_buffer_create", extern "C" fn() -> *mut c_void);
            let hb_buf_add_utf8 = hb!("hb_buffer_add_utf8", extern "C-unwind" fn(*mut c_void, *const c_char, c_int, c_uint, c_int));
            let hb_buf_guess = hb!("hb_buffer_guess_segment_properties", extern "C" fn(*mut c_void));
            let hb_shape = hb!("hb_shape", extern "C" fn(*mut c_void, *mut c_void, *const c_void, c_uint));
            let hb_buf_infos = hb!("hb_buffer_get_glyph_infos", extern "C" fn(*mut c_void, *mut c_uint) -> *const HbGlyphInfo);
            let hb_buf_pos = hb!("hb_buffer_get_glyph_positions", extern "C" fn(*mut c_void, *mut c_uint) -> *const HbGlyphPosition);
            let hb_buf_destroy = hb!("hb_buffer_destroy", extern "C" fn(*mut c_void));

            let mut state = self.hb_state.lock().unwrap_or_else(|e| e.into_inner());
            let Some(font) = self.hb_font(&mut state, font_path) else { return Vec::new() };
            let scale = scale_of(size_pt);
            hb_font_set_scale(font, scale, scale);

            let buf = hb_buf_create();
            hb_buf_add_utf8(buf, text.as_ptr() as *const c_char, text.len() as c_int, 0, text.len() as c_int);
            hb_buf_guess(buf);
            hb_shape(font, buf, std::ptr::null(), 0);

            let mut count = 0u32;
            let infos = hb_buf_infos(buf, &mut count);
            let mut pos_count = 0u32;
            let positions = hb_buf_pos(buf, &mut pos_count);
            let n = count.min(pos_count) as usize;
            let mut glyphs = Vec::with_capacity(n);
            for i in 0..n {
                let info = *infos.add(i);
                let pos = *positions.add(i);
                glyphs.push(ShapedGlyph {
                    codepoint: info.codepoint,
                    cluster: info.cluster,
                    x_advance: pos.x_advance,
                    y_advance: pos.y_advance,
                    x_offset: pos.x_offset,
                    y_offset: pos.y_offset,
                });
            }

            hb_buf_destroy(buf);
            glyphs
        }
    }

    /// A glyph drawn at a size in pixels, kept for the next time.
    pub fn glyph(&self, font: &std::sync::Arc<str>, id: u32, px: u32) -> Option<std::sync::Arc<RasterizedGlyph>> {
        let key = (font.clone(), id, px);
        let lock = || self.hb_state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(g) = lock().drawn.get(&key) {
            return g.clone();
        }
        let new = self.rasterize_glyph(font, id, px).map(std::sync::Arc::new);
        let mut state = lock();
        const MOST: usize = 8192;
        if state.drawn.len() >= MOST {
            state.drawn.clear();
        }
        state.drawn.insert(key, new.clone());
        new
    }

    /// Rasterize a single glyph index via real FreeType 2 (`libfreetype.so.6`) into an 8-bit alpha bitmap.
    pub fn rasterize_glyph(&self, font_path: &str, glyph_index: u32, size_px: u32) -> Option<RasterizedGlyph> {
        if self.ft_lib.is_null() {
            #[cfg(target_os = "windows")]
            {
                return win32_gdi_rasterize_glyph(font_path, glyph_index, size_px);
            }
            #[cfg(not(target_os = "windows"))]
            return None;
        }
        let mut state = self.ft_state.lock().ok()?;
        unsafe {
            let ft_init: extern "C" fn(*mut *mut c_void) -> c_int =
                std::mem::transmute(dlsym(self.ft_lib, b"FT_Init_FreeType\0".as_ptr() as *const c_char));
            let ft_new_face: extern "C-unwind" fn(*mut c_void, *const c_char, c_long, *mut *mut c_void) -> c_int =
                std::mem::transmute(dlsym(self.ft_lib, b"FT_New_Face\0".as_ptr() as *const c_char));
            let ft_set_px: extern "C" fn(*mut c_void, c_uint, c_uint) -> c_int =
                std::mem::transmute(dlsym(self.ft_lib, b"FT_Set_Pixel_Sizes\0".as_ptr() as *const c_char));
            let ft_load_glyph: extern "C" fn(*mut c_void, c_uint, i32) -> c_int =
                std::mem::transmute(dlsym(self.ft_lib, b"FT_Load_Glyph\0".as_ptr() as *const c_char));

            if state.ft_library.is_null() && ft_init(&mut state.ft_library) != 0 {
                return None;
            }
            let face = if let Some(&ptr) = state.faces.get(font_path) {
                ptr as *mut c_void
            } else {
                let cpath = CString::new(font_path).ok()?;
                let mut f: *mut c_void = std::ptr::null_mut();
                if ft_new_face(state.ft_library, cpath.as_ptr(), 0, &mut f) != 0 || f.is_null() {
                    return None;
                }
                state.faces.insert(font_path.to_owned(), f as usize);
                f
            };

            let px = size_px.max(6);
            let face_bytes = face as *const u8;
            // How much larger the picture is than was asked, for fonts that only have pictures.
            let mut larger = 1.0;
            if ft_set_px(face, 0, px) != 0 {
                let strikes = *(face_bytes.add(FT_FACE_NUM_FIXED_SIZES_OFFSET) as *const c_int);
                let sizes = *(face_bytes.add(FT_FACE_AVAILABLE_SIZES_OFFSET) as *const *const FtBitmapSize);
                if strikes <= 0 || sizes.is_null() {
                    return None;
                }
                let ppem = |i: c_int| (*sizes.add(i as usize)).y_ppem as f64 / 64.0;
                // The smallest that is large enough, or the largest there is.
                let best = (0..strikes).filter(|&i| ppem(i) >= px as f64).min_by(|&a, &b| ppem(a).total_cmp(&ppem(b))).or_else(|| (0..strikes).max_by(|&a, &b| ppem(a).total_cmp(&ppem(b))))?;
                let select: extern "C" fn(*mut c_void, c_int) -> c_int = std::mem::transmute(dlsym(self.ft_lib, c"FT_Select_Size".as_ptr()));
                if select(face, best) != 0 {
                    return None;
                }
                larger = ppem(best) / px as f64;
            }
            const FT_LOAD_COLOR: i32 = 1 << 20;
            if ft_load_glyph(face, glyph_index, FT_LOAD_RENDER | FT_LOAD_COLOR) != 0 {
                return None;
            }

            let slot_ptr = *(face_bytes.add(FT_FACE_GLYPH_OFFSET) as *const *const u8);
            if slot_ptr.is_null() {
                return None;
            }
            let adv_x = *(slot_ptr.add(FT_SLOT_ADVANCE_OFFSET) as *const c_long) as i32;
            let bm = *(slot_ptr.add(FT_SLOT_BITMAP_OFFSET) as *const FtBitmap);
            let left = *(slot_ptr.add(FT_SLOT_BITMAP_LEFT_OFFSET) as *const c_int);
            let top = *(slot_ptr.add(FT_SLOT_BITMAP_TOP_OFFSET) as *const c_int);

            let w = bm.width;
            let h = bm.rows;
            if bm.pixel_mode == FT_PIXEL_MODE_BGRA && !bm.buffer.is_null() && w > 0 && h > 0 {
                let (nw, nh) = (((w as f64 / larger).round() as u32).max(1), ((h as f64 / larger).round() as u32).max(1));
                let color = smaller(bm.buffer, bm.pitch.unsigned_abs() as usize, (w, h), (nw, nh));
                return Some(RasterizedGlyph {
                    glyph_index,
                    width: nw,
                    height: nh,
                    left: (left as f64 / larger).round() as i32,
                    top: (top as f64 / larger).round() as i32,
                    advance_x_26_6: (adv_x as f64 / larger) as i32,
                    bitmap: color.chunks_exact(4).map(|p| p[3]).collect(),
                    color: Some(color),
                });
            }
            let mut bitmap = vec![0u8; (w as usize) * (h as usize)];
            if !bm.buffer.is_null() && w > 0 && h > 0 {
                let pitch = bm.pitch;
                for row in 0..h as usize {
                    let src_row = if pitch >= 0 {
                        bm.buffer.add(row * (pitch as usize))
                    } else {
                        bm.buffer.add((h as usize - 1 - row) * ((-pitch) as usize))
                    };
                    for col in 0..w as usize {
                        let alpha = if bm.pixel_mode == FT_PIXEL_MODE_MONO {
                            let byte = *src_row.add(col / 8);
                            if (byte & (0x80 >> (col % 8))) != 0 { 255 } else { 0 }
                        } else {
                            *src_row.add(col)
                        };
                        bitmap[row * (w as usize) + col] = alpha;
                    }
                }
            }
            Some(RasterizedGlyph {
                glyph_index,
                width: w,
                height: h,
                left,
                top,
                advance_x_26_6: adv_x,
                bitmap,
                color: None,
            })
        }
    }

    /// Shape + rasterize a full UTF-8 run returning `(pen_x_px, pen_y_px, RasterizedGlyph)` entries.
    pub fn render_text_run(&self, font_path: &str, text: &str, size_pt: f64) -> Vec<(i32, i32, std::sync::Arc<RasterizedGlyph>)> {
        let shaped = self.shape_with_fallback(font_path, text, size_pt);
        let px = size_pt.round().max(6.0) as u32;
        let mut pen_x_26_6 = 0i32;
        let mut pen_y_26_6 = 0i32;
        let mut out = Vec::with_capacity(shaped.len());
        for (font, g) in shaped.iter() {
            if let Some(rg) = self.glyph(font, g.codepoint, px) {
                let gx = ((pen_x_26_6 + g.x_offset) >> 6) + rg.left;
                let gy = ((pen_y_26_6 - g.y_offset) >> 6) - rg.top;
                out.push((gx, gy, rg));
            }
            pen_x_26_6 += g.x_advance;
            pen_y_26_6 += g.y_advance;
        }
        out
    }
}

/// Native Win32 GDI32 text shaper when HarfBuzz is not installed on Windows.
/// Measures real Segoe UI / Consolas / Times New Roman proportional glyph advances via
/// `GetTextExtentPoint32W` (`gdi32.dll`) into 26.6 fixed-point `ShapedGlyph` entries.
#[cfg(target_os = "windows")]
fn win32_gdi_shape_text(font_path: &str, text: &str, size_pt: f64) -> Vec<ShapedGlyph> {
    #[repr(C)]
    struct Size {
        cx: i32,
        cy: i32,
    }
    #[link(name = "gdi32")]
    extern "system" {
        fn CreateCompatibleDC(hdc: *mut c_void) -> *mut c_void;
        fn DeleteDC(hdc: *mut c_void) -> i32;
        fn CreateFontW(
            height: i32,
            width: i32,
            esc: i32,
            orient: i32,
            weight: i32,
            italic: u32,
            underline: u32,
            strike: u32,
            charset: u32,
            out_prec: u32,
            clip_prec: u32,
            quality: u32,
            pitch_and_family: u32,
            face: *const u16,
        ) -> *mut c_void;
        fn SelectObject(hdc: *mut c_void, obj: *mut c_void) -> *mut c_void;
        fn DeleteObject(obj: *mut c_void) -> i32;
        fn GetTextExtentPoint32W(hdc: *mut c_void, s: *const u16, len: i32, sz: *mut Size) -> i32;
    }

    let lower = font_path.to_ascii_lowercase();
    let face_name = if lower.contains("consola") || lower.contains("mono") || lower.contains("courier") {
        "Consolas"
    } else if lower.contains("times") || (lower.contains("serif") && !lower.contains("sans")) {
        "Times New Roman"
    } else {
        "Segoe UI"
    };
    let weight = if lower.contains("bold") { 700 } else { 400 };
    let wide_face: Vec<u16> = face_name.encode_utf16().chain(std::iter::once(0)).collect();
    // Measure at 4x pixel height for crisp sub-pixel 26.6 advances without rounding drift.
    let scale_mul = 4.0;
    let h_px = -((size_pt.max(6.0) * scale_mul).round() as i32);

    let hdc = unsafe { CreateCompatibleDC(std::ptr::null_mut()) };
    if hdc.is_null() {
        return Vec::new();
    }
    let hfont = unsafe {
        CreateFontW(h_px, 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 4, 0, wide_face.as_ptr())
    };
    let old = if !hfont.is_null() { unsafe { SelectObject(hdc, hfont) } } else { std::ptr::null_mut() };

    let mut glyphs = Vec::with_capacity(text.len());
    let mut u16_buf = [0u16; 2];
    for (byte_idx, ch) in text.char_indices() {
        let encoded = ch.encode_utf16(&mut u16_buf);
        let mut sz = Size { cx: 0, cy: 0 };
        let ok = unsafe { GetTextExtentPoint32W(hdc, encoded.as_ptr(), encoded.len() as i32, &mut sz) };
        let adv_26_6 = if ok != 0 && sz.cx > 0 {
            ((sz.cx as f64 / scale_mul) * 64.0).round() as i32
        } else {
            ((size_pt.max(6.0) * 0.55) * 64.0).round() as i32
        };
        glyphs.push(ShapedGlyph {
            codepoint: ch as u32,
            cluster: byte_idx as u32,
            x_advance: adv_26_6,
            y_advance: 0,
            x_offset: 0,
            y_offset: 0,
        });
    }

    if !old.is_null() {
        unsafe { SelectObject(hdc, old) };
    }
    if !hfont.is_null() {
        unsafe { DeleteObject(hfont) };
    }
    unsafe { DeleteDC(hdc) };
    glyphs
}

/// Native Win32 GDI32 antialiased glyph rasterizer (`GetGlyphOutlineW` with `GGO_GRAY8_BITMAP`)
/// when FreeType is not installed on Windows.
#[cfg(target_os = "windows")]
fn win32_gdi_rasterize_glyph(font_path: &str, codepoint: u32, size_px: u32) -> Option<RasterizedGlyph> {
    #[repr(C)]
    #[derive(Default)]
    struct Point {
        x: i32,
        y: i32,
    }
    #[repr(C)]
    #[derive(Default)]
    struct GlyphMetrics {
        black_box_x: u32,
        black_box_y: u32,
        glyph_origin: Point,
        cell_inc_x: i16,
        cell_inc_y: i16,
    }
    #[repr(C)]
    struct Fixed {
        fract: u16,
        value: i16,
    }
    #[repr(C)]
    struct Mat2 {
        e_m11: Fixed,
        e_m12: Fixed,
        e_m21: Fixed,
        e_m22: Fixed,
    }
    #[link(name = "gdi32")]
    extern "system" {
        fn CreateCompatibleDC(hdc: *mut c_void) -> *mut c_void;
        fn DeleteDC(hdc: *mut c_void) -> i32;
        fn CreateFontW(
            height: i32, width: i32, esc: i32, orient: i32, weight: i32,
            italic: u32, underline: u32, strike: u32, charset: u32,
            out_prec: u32, clip_prec: u32, quality: u32, pitch_and_family: u32,
            face: *const u16,
        ) -> *mut c_void;
        fn SelectObject(hdc: *mut c_void, obj: *mut c_void) -> *mut c_void;
        fn DeleteObject(obj: *mut c_void) -> i32;
        fn GetGlyphOutlineW(
            hdc: *mut c_void, ch: u32, format: u32, gm: *mut GlyphMetrics,
            cb_buf: u32, buf: *mut u8, mat2: *const Mat2,
        ) -> u32;
    }

    const GGO_GRAY8_BITMAP: u32 = 0x0006;
    const GDI_ERROR: u32 = 0xFFFF_FFFF;

    let lower = font_path.to_ascii_lowercase();
    let face_name = if lower.contains("consola") || lower.contains("mono") || lower.contains("courier") {
        "Consolas"
    } else if lower.contains("times") || (lower.contains("serif") && !lower.contains("sans")) {
        "Times New Roman"
    } else {
        "Segoe UI"
    };
    let weight = if lower.contains("bold") { 700 } else { 400 };
    let wide_face: Vec<u16> = face_name.encode_utf16().chain(std::iter::once(0)).collect();
    let px = size_px.max(6) as i32;

    let hdc = unsafe { CreateCompatibleDC(std::ptr::null_mut()) };
    if hdc.is_null() {
        return None;
    }
    let hfont = unsafe { CreateFontW(-px, 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 4, 0, wide_face.as_ptr()) };
    let old = if !hfont.is_null() { unsafe { SelectObject(hdc, hfont) } } else { std::ptr::null_mut() };

    let mat = Mat2 {
        e_m11: Fixed { fract: 0, value: 1 },
        e_m12: Fixed { fract: 0, value: 0 },
        e_m21: Fixed { fract: 0, value: 0 },
        e_m22: Fixed { fract: 0, value: 1 },
    };
    let mut gm = GlyphMetrics::default();
    let need = unsafe { GetGlyphOutlineW(hdc, codepoint, GGO_GRAY8_BITMAP, &mut gm, 0, std::ptr::null_mut(), &mat) };
    let result = if need == GDI_ERROR {
        None
    } else if need == 0 || gm.black_box_x == 0 || gm.black_box_y == 0 {
        Some(RasterizedGlyph {
            glyph_index: codepoint,
            width: 0,
            height: 0,
            left: gm.glyph_origin.x,
            top: gm.glyph_origin.y,
            advance_x_26_6: (gm.cell_inc_x as i32) * 64,
            bitmap: Vec::new(),
            color: None,
        })
    } else {
        let mut raw = vec![0u8; need as usize];
        let got = unsafe { GetGlyphOutlineW(hdc, codepoint, GGO_GRAY8_BITMAP, &mut gm, need, raw.as_mut_ptr(), &mat) };
        if got == GDI_ERROR {
            None
        } else {
            let w = gm.black_box_x as usize;
            let h = gm.black_box_y as usize;
            let pitch = (w + 3) & !3;
            let mut bitmap = vec![0u8; w * h];
            for row in 0..h {
                for col in 0..w {
                    let v = raw.get(row * pitch + col).copied().unwrap_or(0) as u32;
                    bitmap[row * w + col] = ((v.min(64) * 255) / 64) as u8;
                }
            }
            Some(RasterizedGlyph {
                glyph_index: codepoint,
                width: w as u32,
                height: h as u32,
                left: gm.glyph_origin.x,
                top: gm.glyph_origin.y,
                advance_x_26_6: (gm.cell_inc_x as i32) * 64,
                bitmap,
                color: None,
            })
        }
    };

    if !old.is_null() {
        unsafe { SelectObject(hdc, old) };
    }
    if !hfont.is_null() {
        unsafe { DeleteObject(hfont) };
    }
    unsafe { DeleteDC(hdc) };
    result
}
