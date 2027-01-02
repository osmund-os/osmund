//! make-dex OUT: writes the one Java class we need, as Android's own machine code for it (dex).
//!
//! Android's start program for Java can only begin with a class. This one loads our Rust library and calls
//! it, and does nothing else:
//!
//!     package uk.osmund;
//!     class Agent { static void main(String[] a) { System.load(LIBRARY); run(); }  static native void run(); }

const LIBRARY: &str = "/system/lib64/libosmund_agent.so";

/// All names in it, in the order the format wants: by letter.
const NAMES: [&str; 11] = [
    LIBRARY, "Ljava/lang/Object;", "Ljava/lang/String;", "Ljava/lang/System;", "Luk/osmund/Agent;", "V", "VL", "[Ljava/lang/String;", "load", "main", "run",
];

fn name(s: &str) -> u32 {
    NAMES.iter().position(|n| *n == s).expect("is in the list") as u32
}

/// Kinds, by name.
const KINDS: [&str; 6] =
    ["Ljava/lang/Object;", "Ljava/lang/String;", "Ljava/lang/System;", "Luk/osmund/Agent;", "V", "[Ljava/lang/String;"];

fn kind(s: &str) -> u32 {
    KINDS.iter().position(|n| *n == s).expect("is in the list") as u32
}

fn u32s(to: &mut Vec<u8>, all: &[u32]) {
    all.iter().for_each(|n| to.extend(n.to_le_bytes()));
}
fn u16s(to: &mut Vec<u8>, all: &[u16]) {
    all.iter().for_each(|n| to.extend(n.to_le_bytes()));
}
fn small(to: &mut Vec<u8>, mut n: u32) {
    while n > 127 {
        to.push(n as u8 | 128);
        n >>= 7;
    }
    to.push(n as u8);
}

fn adler(b: &[u8]) -> u32 {
    let (a, b) = b.iter().fold((1u32, 0u32), |(a, s), x| {
        let a = (a + *x as u32) % 65521;
        (a, (s + a) % 65521)
    });
    b << 16 | a
}

/// The format also wants this old checksum (SHA-1). It is not used for safety here.
fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h = [0x67452301u32, 0xefcdab89, 0x98badcfe, 0x10325476, 0xc3d2e1f0];
    let mut all = data.to_vec();
    all.push(0x80);
    while all.len() % 64 != 56 {
        all.push(0);
    }
    all.extend((data.len() as u64 * 8).to_be_bytes());
    for block in all.chunks(64) {
        let mut w = [0u32; 80];
        for i in 0..80 {
            w[i] = if i < 16 {
                u32::from_be_bytes(block[i * 4..i * 4 + 4].try_into().expect("four"))
            } else {
                (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1)
            };
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, w) in w.iter().enumerate() {
            let (f, k) = match i / 20 {
                0 => (b & c | !b & d, 0x5a827999),
                1 => (b ^ c ^ d, 0x6ed9eba1),
                2 => (b & c | b & d | c & d, 0x8f1bbcdc),
                _ => (b ^ c ^ d, 0xca62c1d6),
            };
            let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*w);
            (e, d, c, b, a) = (d, c, b.rotate_left(30), a, t);
        }
        for (h, v) in h.iter_mut().zip([a, b, c, d, e]) {
            *h = h.wrapping_add(v);
        }
    }
    let mut out = [0; 20];
    h.iter().enumerate().for_each(|(i, h)| out[i * 4..][..4].copy_from_slice(&h.to_be_bytes()));
    out
}

fn dex() -> Vec<u8> {
    const HEAD: u32 = 0x70;
    let strings_at = HEAD;
    let kinds_at = strings_at + 4 * NAMES.len() as u32;
    let shapes_at = kinds_at + 4 * KINDS.len() as u32;
    let methods_at = shapes_at + 12 * 3;
    let classes_at = methods_at + 8 * 3;
    let data_at = classes_at + 32;

    // What the tables below point at
    let mut data = vec![];
    let at = |d: &Vec<u8>| data_at + d.len() as u32;
    let even = |d: &mut Vec<u8>| d.resize(d.len().next_multiple_of(4), 0);
    let one_string = at(&data);
    u32s(&mut data, &[1]);
    u16s(&mut data, &[kind("Ljava/lang/String;") as u16, 0]);
    let strings_list = at(&data);
    u32s(&mut data, &[1]);
    u16s(&mut data, &[kind("[Ljava/lang/String;") as u16, 0]);
    let code = at(&data);
    u16s(&mut data, &[2, 1, 1, 0]); // places for values, of which given, handed on; no catching
    u32s(&mut data, &[0, 9]);
    // Methods by class and name: System.load, Agent.main, Agent.run
    u16s(&mut data, &[0x001a, name(LIBRARY) as u16, 0x1071, 0, 0, 0x0071, 2, 0, 0x000e]);
    even(&mut data);
    let mut texts = vec![];
    for n in NAMES {
        texts.push(at(&data));
        small(&mut data, n.len() as u32);
        data.extend(n.as_bytes());
        data.push(0);
    }
    let class = at(&data);
    [0, 0, 2, 0].iter().for_each(|n| small(&mut data, *n)); // two methods that belong to the class
    [1, 0x9, code, 1, 0x109, 0].iter().for_each(|n| small(&mut data, *n)); // main; then run, which is native
    even(&mut data);
    let map = at(&data);
    let parts: [(u16, u32, u32); 12] = [
        (0, 1, 0),
        (1, NAMES.len() as u32, strings_at),
        (2, KINDS.len() as u32, kinds_at),
        (3, 3, shapes_at),
        (5, 3, methods_at),
        (6, 1, classes_at),
        (0x1001, 2, one_string),
        (0x2001, 1, code),
        (0x2002, NAMES.len() as u32, texts[0]),
        (0x2000, 1, class),
        (0x1000, 1, map),
        (0, 0, 0),
    ];
    let parts = &parts[..11];
    u32s(&mut data, &[parts.len() as u32]);
    for (what, count, at) in parts {
        u16s(&mut data, &[*what, 0]);
        u32s(&mut data, &[*count, *at]);
    }

    let mut out = b"dex\n035\0".to_vec();
    out.extend([0; 24]);
    let size = data_at + data.len() as u32;
    u32s(&mut out, &[size, HEAD, 0x1234_5678, 0, 0, map]);
    u32s(&mut out, &[NAMES.len() as u32, strings_at, KINDS.len() as u32, kinds_at, 3, shapes_at, 0, 0]);
    u32s(&mut out, &[3, methods_at, 1, classes_at, data.len() as u32, data_at]);
    u32s(&mut out, &texts);
    KINDS.iter().for_each(|k| u32s(&mut out, &[name(k)]));
    let v = kind("V");
    u32s(&mut out, &[name("V"), v, 0, name("VL"), v, one_string, name("VL"), v, strings_list]);
    for (class, shape, n) in [("Ljava/lang/System;", 1, "load"), ("Luk/osmund/Agent;", 2, "main"), ("Luk/osmund/Agent;", 0, "run")] {
        u16s(&mut out, &[kind(class) as u16, shape]);
        u32s(&mut out, &[name(n)]);
    }
    u32s(&mut out, &[kind("Luk/osmund/Agent;"), 1, kind("Ljava/lang/Object;"), 0, u32::MAX, 0, class, 0]);
    out.extend(data);
    let sum = sha1(&out[32..]);
    out[12..32].copy_from_slice(&sum);
    let sum = adler(&out[12..]);
    out[8..12].copy_from_slice(&sum.to_le_bytes());
    out
}

fn main() {
    let out = std::env::args().nth(1).expect("make-dex OUT");
    std::fs::write(out, dex()).expect("write the class");
}
