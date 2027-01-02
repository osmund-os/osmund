//! The settings maker, on small made-up files. The real library is Google's and isn't here;
//! os/mobile/camera/README.md says how the maker was checked against it.

use osmund_camera::settings::archive::{self, Window};
use osmund_camera::settings::disk::Disk;
use osmund_camera::settings::library::Library;
use osmund_camera::settings::{self, dcphy, imx386};
use std::path::PathBuf;
use std::sync::Arc;

/// Python's zlib made these two: the first with the standard's fixed codes, the second with its own.
const FIXED: &str = "4b4c4a4e44420ac989b9a94589508a0b00";
const OWN: &str = concat!(
    "5dd33b6ec4300c45d19eabf012c48f286b390192226532c8fef3dce94e4943208fa8e771bd7efe3e7ebf3eafefd735cccfd2",
    "2dceb22ccf725be170db3ceb98d6679d6d0bddb6dd67dd65fbac6f371f1830c4a32f740644af324fb2b639a1bbcd4995d59b",
    "789d01376ef5013843b336afa88dc15c3207cc553ac3b5de6501f38c6d01f35c6d0173cb1c30f77306e6f5f481793db3b866",
    "7912e62d73c2bc75afe49e872e9f5cf4d086929b76ad31279f4cee6c7ed28324e09e7ab5bcdf5e561341f7a9f72f66a4852f",
    "86a495a4a27e296c45fdad3cd65b4e14d9625086f4c5a4b8825f8c4a0cf5823e726822f451c36d0ea64efa097df4730afa58",
    "ea3593e1d4c4097dece787843e1ffde44fa94ddb5c6fb1562f263db5afc9a897b6fa0f"
);

fn squares() -> Vec<u8> {
    (0..60)
        .flat_map(|i| format!("{i} squared is {}\n", i * i).into_bytes())
        .collect()
}

fn bytes(hex: &str) -> Vec<u8> {
    let pairs = hex.as_bytes().as_chunks::<2>().0;
    pairs
        .iter()
        .map(|h| u8::from_str_radix(std::str::from_utf8(h).unwrap(), 16).unwrap())
        .collect()
}

fn crc(data: &[u8]) -> u32 {
    !data.iter().fold(!0u32, |c, &b| {
        (0..8).fold(c ^ u32::from(b), |c, _| {
            if c & 1 == 1 {
                c >> 1 ^ 0xedb8_8320
            } else {
                c >> 1
            }
        })
    })
}

/// A zip file of these: name, way of packing, packed bytes, and what they unpack to.
fn zip(entries: &[(&str, u16, &[u8], &[u8])]) -> Vec<u8> {
    let (mut out, mut list) = (Vec::new(), Vec::new());
    for (name, method, packed, plain) in entries {
        let at = out.len() as u32;
        let mut same = vec![20, 0, 0, 0];
        same.extend(method.to_le_bytes());
        same.extend([0; 4]);
        for v in [crc(plain), packed.len() as u32, plain.len() as u32] {
            same.extend(v.to_le_bytes());
        }
        same.extend((name.len() as u16).to_le_bytes());
        same.extend([0; 2]);
        out.extend(b"PK\x03\x04");
        out.extend(&same);
        out.extend(name.as_bytes());
        out.extend(*packed);
        list.extend(b"PK\x01\x02\x14\0");
        list.extend(&same);
        list.extend([0; 10]);
        list.extend(at.to_le_bytes());
        list.extend(name.as_bytes());
    }
    let at = out.len() as u32;
    out.extend(&list);
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend((entries.len() as u16).to_le_bytes());
    out.extend((entries.len() as u16).to_le_bytes());
    out.extend((list.len() as u32).to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend([0; 2]);
    out
}

fn window(b: Vec<u8>) -> Window {
    Window::memory(Arc::new(b))
}

fn unpack(z: Vec<u8>) -> Result<Vec<u8>, String> {
    let w = window(z);
    let mut out = Vec::new();
    archive::unpack(&w, archive::entries(&w)?.first().ok_or("empty")?, &mut out)?;
    Ok(out)
}

#[test]
fn every_way_of_packing_comes_out_right() {
    let fixed = b"abcabcabcabcabc camera camera\n";
    assert_eq!(
        unpack(zip(&[("a", 8, &bytes(FIXED), fixed)])).unwrap(),
        fixed
    );
    assert_eq!(
        unpack(zip(&[("a", 8, &bytes(OWN), &squares())])).unwrap(),
        squares()
    );
    assert_eq!(
        unpack(zip(&[("a", 0, &squares(), &squares())])).unwrap(),
        squares()
    );
    // Longer than all that is held back at once, in unpacked pieces
    let big: Vec<u8> = (0..3u32 << 20)
        .map(|i| (i.wrapping_mul(i) >> 7) as u8)
        .collect();
    let mut packed = Vec::new();
    for (i, piece) in big.chunks(65_535).enumerate() {
        packed.push(u8::from((i + 1) * 65_535 >= big.len()));
        packed.extend((piece.len() as u16).to_le_bytes());
        packed.extend((!(piece.len() as u16)).to_le_bytes());
        packed.extend(piece);
    }
    assert_eq!(unpack(zip(&[("a", 8, &packed, &big)])).unwrap(), big);
}

/// A changed or missing byte gives an error or still the right answer: no crash, no wrong one.
#[test]
fn damage_is_noticed() {
    let good = zip(&[("a", 8, &bytes(OWN), &squares())]);
    for i in 0..good.len() {
        for flip in [1, 0x80, 0xff] {
            let mut bad = good.clone();
            bad[i] ^= flip;
            if let Ok(out) = unpack(bad) {
                assert_eq!(out, squares(), "byte {i} changed");
            }
        }
        assert!(unpack(good[..i].to_vec()).is_err(), "cut at {i}");
    }
}

/// An ext4 image with these files, by mke2fs. None where that isn't installed.
fn disk(name: &str, megabytes: u32, files: &[(&str, &[u8])]) -> Option<Vec<u8>> {
    let tool = ["/usr/sbin/mke2fs", "/sbin/mke2fs"]
        .into_iter()
        .map(PathBuf::from)
        .find(|p| p.exists());
    let Some(tool) = tool else {
        eprintln!("skipped: no mke2fs");
        return None;
    };
    let d = std::env::temp_dir().join(format!("osmund-settings-{}-{name}", std::process::id()));
    for (path, bytes) in files {
        let at = d.join("tree").join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, bytes).unwrap();
    }
    let made = std::process::Command::new(tool)
        .args(["-q", "-t", "ext4", "-O", "^has_journal", "-b", "4096", "-d"])
        .args([d.join("tree"), d.join("image")])
        .arg(format!("{megabytes}M"))
        .status()
        .unwrap();
    assert!(made.success());
    let out = std::fs::read(d.join("image")).unwrap();
    std::fs::remove_dir_all(d).unwrap();
    Some(out)
}

#[test]
fn files_come_out_of_a_disk_image() {
    let long: Vec<u8> = (0..5_000_003u32)
        .map(|i| (i.wrapping_mul(31) >> 3) as u8)
        .collect();
    let files: [(&str, &[u8]); 3] = [("a/b/long", &long), ("a/short", b"hello"), ("a/none", b"")];
    let Some(image) = disk("files", 12, &files) else {
        return;
    };
    let whole = window(image.clone());
    let d = Disk::open(whole).unwrap();
    for (path, want) in files {
        assert_eq!(d.file(path).unwrap().as_deref(), Some(want), "{path}");
    }
    for missing in ["a", "a/b", "b", "a/short/x", "a/b/longer", ""] {
        assert_eq!(d.file(missing).unwrap(), None, "{missing}");
    }
    // Damaged tables: an error or an answer, never a crash
    for at in (1024..1424).chain(4096..4200) {
        let mut bad = image.clone();
        bad[at] ^= 0xff;
        if let Ok(d) = Disk::open(window(bad)) {
            let _ = d.file("a/short");
        }
    }
}

#[test]
fn the_library_is_found_inside_everything_else() {
    let library = b"\x7fELF and so on";
    let Some(inner) = disk("apex", 2, &[("lib64/liblyric_hwl.so", library)]) else {
        return;
    };
    let apex = zip(&[
        ("apex_manifest.pb", 0, &[1], &[1]),
        ("apex_payload.img", 0, &inner, &inner),
    ]);
    let vendor = disk(
        "vendor",
        8,
        &[("apex/com.google.pixel.camera.hal.apex", &apex)],
    )
    .unwrap();
    let image = zip(&[
        ("boot.img", 0, &[2], &[2]),
        ("vendor.img", 0, &vendor, &vendor),
    ]);
    let factory = zip(&[
        ("raven/flash-all.sh", 0, &[3], &[3]),
        ("raven/image-raven-x.zip", 0, &image, &image),
    ]);

    let d = std::env::temp_dir().join(format!("osmund-settings-{}-all", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let get = |bytes: &[u8]| {
        std::fs::write(d.join("from"), bytes).unwrap();
        settings::library_from(&d.join("from"), &d.join("room"), &mut |_| {})
    };
    for whole in [&factory, &image, &vendor, &apex, &inner] {
        assert_eq!(get(whole).unwrap(), library);
    }
    assert_eq!(get(library).unwrap(), library);
    assert!(get(b"something else entirely").is_err());
    assert!(get(b"").is_err());
    let e = get(&zip(&[("holiday.jpg", 0, &[3], &[3])])).unwrap_err();
    assert!(e.contains("isn't a factory image"), "{e}");
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn an_unknown_library_is_refused_plainly() {
    assert!(Library::read(b"").is_err());
    assert!(Library::read(&[b"\x7fELF\x02\x01".to_vec(), vec![0; 200]].concat()).is_err());
    let empty = Library {
        image: vec![0; 4096],
        code: 0..4096,
        imports: std::collections::HashMap::new(),
    };
    for e in [
        imx386::make(&empty).unwrap_err(),
        imx386::make_imx663(&empty).unwrap_err(),
        imx386::make_imx586(&empty).unwrap_err(),
        dcphy::make(&empty).unwrap_err(),
    ] {
        assert!(e.contains("doesn't know"), "{e}");
    }
}

/// Builds a synthetic AArch64 `Library` containing vtable-dispatched Sony CCS sensor tables
/// (start-up `.rodata` pairs + heap-allocated mode register lists) and checks that `make_imx663`
/// and `make_imx586` select the Pixel 6 Pro tables and emit valid `OSCS` v1 blobs.
#[test]
fn imx663_and_imx586_vtable_extraction_packs_valid_oscs_v1() {
    use osmund_camera::settings::library::{move_number, LANDING, RETURN};
    use std::collections::HashMap;

    // Layout:
    //   0x0000..0x0400  .text (code)
    //   0x0400..0x0440  .plt (import stub for _Znwm at 0x0400)
    //   0x0800..0x2000  .rodata (init tables + mode templates + vtables)
    let mut image = vec![0u8; 0x2000];
    let znwm_stub: u64 = 0x0400;

    let write_u32 = |img: &mut [u8], at: u64, v: u32| {
        img[at as usize..at as usize + 4].copy_from_slice(&v.to_le_bytes());
    };
    let write_u64 = |img: &mut [u8], at: u64, v: u64| {
        img[at as usize..at as usize + 8].copy_from_slice(&v.to_le_bytes());
    };
    let write_pairs = |img: &mut [u8], at: u64, pairs: &[(u16, u8)]| {
        for (i, &(r, v)) in pairs.iter().enumerate() {
            let off = at as usize + i * 16;
            img[off..off + 8].copy_from_slice(&u64::from(r).to_le_bytes());
            img[off + 8..off + 16].copy_from_slice(&u64::from(v).to_le_bytes());
        }
    };
    // Emit `adr x0, target; mov w1, #count; ret`
    let emit_init_fn = |img: &mut [u8], at: u64, table: u64, count: u16| {
        let delta = (table as i64) - (at as i64);
        let immlo = ((delta & 3) as u32) << 29;
        let immhi = (((delta >> 2) & 0x7ffff) as u32) << 5;
        write_u32(img, at, 0x1000_0000 | immlo | immhi); // adr x0, table
        write_u32(img, at + 4, move_number(1, count)); // mov w1, #count
        write_u32(img, at + 8, RETURN);
    };
    // Emit a tiny mode builder that calls `_Znwm(len)` and copies `count` 16-byte pairs from `src`:
    //   stp x29, x30, [sp, #-16]!
    //   mov w0, #(count * 16)
    //   bl znwm_stub
    //   adr x1, src
    //   mov w2, #count
    // loop:
    //   ldr q0, [x1], #16
    //   str q0, [x0], #16
    //   subs w2, w2, #1
    //   b.ne loop
    //   ldp x29, x30, [sp], #16
    //   ret
    let emit_mode_fn = |img: &mut [u8], at: u64, src: u64, count: u16| {
        let bl = |pc: u64, target: u64| -> u32 {
            let imm26 = (((target as i64 - pc as i64) >> 2) as u32) & 0x03ff_ffff;
            0x9400_0000 | imm26
        };
        let adr_x1 = |pc: u64, target: u64| -> u32 {
            let delta = (target as i64) - (pc as i64);
            let immlo = ((delta & 3) as u32) << 29;
            let immhi = (((delta >> 2) & 0x7ffff) as u32) << 5;
            0x1000_0001 | immlo | immhi
        };
        let insns = [
            0xa9bf_7bfd, // stp x29, x30, [sp, #-16]!
            move_number(0, count * 16),
            bl(at + 8, znwm_stub),
            adr_x1(at + 12, src),
            move_number(2, count),
            0x3cc1_0420, // ldr q0, [x1], #16
            0x3c81_0400, // str q0, [x0], #16
            0x7100_0442, // subs w2, w2, #1
            0x54ff_ffa1, // b.ne -12 (loop)
            0xa8c1_7bfd, // ldp x29, x30, [sp], #16
            RETURN,
        ];
        for (i, &w) in insns.iter().enumerate() {
            write_u32(img, at + (i as u64) * 4, w);
        }
    };

    // Init register lists (with 0x0136 clock and a 0x0100 streaming entry that must be stripped)
    let init_regs: [(u16, u8); 4] = [
        (0x0136, 0x18),
        (0x0137, 0x93),
        (0x0100, 0x00),
        (0x3020, 0x01),
    ];
    write_pairs(&mut image, 0x0800, &init_regs);

    // IMX663 Raven 3840x2880 mode (16 regs; omits 0x0301 so default 5 is used)
    let imx663_raven_mode: [(u16, u8); 16] = [
        (0x0303, 2),
        (0x0305, 4),
        (0x0306, 1),
        (0x0307, 31),
        (0x030b, 1),
        (0x030d, 4),
        (0x030e, 1),
        (0x030f, 14),
        (0x0340, 0x10),
        (0x0341, 0x9c), // fl = 4252
        (0x0342, 0x15),
        (0x0343, 0x98), // ll = 5528
        (0x034c, 0x0f),
        (0x034d, 0x00), // w = 3840
        (0x034e, 0x0b),
        (0x034f, 0x40), // h = 2880
    ];
    // IMX663 Oriole 3264x2448 distractor mode (must not be picked for Pixel 6 Pro)
    let mut imx663_oriole_mode = imx663_raven_mode;
    imx663_oriole_mode[12] = (0x034c, 0x0c);
    imx663_oriole_mode[13] = (0x034d, 0xc0); // w = 3264
    imx663_oriole_mode[14] = (0x034e, 0x09);
    imx663_oriole_mode[15] = (0x034f, 0x90); // h = 2448

    // IMX586 Raven 4000x3000 mode (17 regs; includes 0x0301 = 5 and 0x0100 stripped)
    let imx586_mode: [(u16, u8); 17] = [
        (0x0301, 5),
        (0x0303, 2),
        (0x0305, 4),
        (0x0306, 1),
        (0x0307, 41),
        (0x030b, 1),
        (0x030d, 4),
        (0x030e, 1),
        (0x030f, 76),
        (0x0340, 0x18),
        (0x0341, 0x24), // fl = 6180
        (0x0342, 0x1e),
        (0x0343, 0xc0), // ll = 7872
        (0x034c, 0x0f),
        (0x034d, 0xa0), // w = 4000
        (0x034e, 0x0b),
        (0x034f, 0xb8), // h = 3000
    ];

    write_pairs(&mut image, 0x0900, &imx663_raven_mode);
    write_pairs(&mut image, 0x0b00, &imx663_oriole_mode);
    write_pairs(&mut image, 0x0d00, &imx586_mode);

    // Chip-ID getters
    let id_663: u64 = 0x0000;
    write_u32(&mut image, id_663, LANDING);
    write_u32(&mut image, id_663 + 4, move_number(0, 0x0663));
    write_u32(&mut image, id_663 + 8, RETURN);

    let id_586: u64 = 0x0010;
    write_u32(&mut image, id_586, LANDING);
    write_u32(&mut image, id_586 + 4, move_number(0, 0x0586));
    write_u32(&mut image, id_586 + 8, RETURN);

    // Init & mode functions
    let init_fn: u64 = 0x0020;
    emit_init_fn(&mut image, init_fn, 0x0800, init_regs.len() as u16);

    let mode_663_raven: u64 = 0x0040;
    emit_mode_fn(
        &mut image,
        mode_663_raven,
        0x0900,
        imx663_raven_mode.len() as u16,
    );
    let mode_663_oriole: u64 = 0x0080;
    emit_mode_fn(
        &mut image,
        mode_663_oriole,
        0x0b00,
        imx663_oriole_mode.len() as u16,
    );
    let mode_586: u64 = 0x00c0;
    emit_mode_fn(&mut image, mode_586, 0x0d00, imx586_mode.len() as u16);

    // Three vtables in .rodata (id at slot 0, init at slot -2, modes at slot -5)
    for (id_slot, id_fn, mode_fn) in [
        (0x1040u64, id_663, mode_663_raven),
        (0x10c0u64, id_663, mode_663_oriole),
        (0x1140u64, id_586, mode_586),
    ] {
        write_u64(&mut image, id_slot, id_fn);
        write_u64(&mut image, id_slot - 16, init_fn);
        write_u64(&mut image, id_slot - 40, mode_fn);
    }

    let mut imports = HashMap::new();
    imports.insert(znwm_stub, "_Znwm".to_owned());
    let lib = Library {
        image,
        code: 0..0x0400,
        imports,
    };

    let u16_at = |b: &[u8], o: usize| u16::from_le_bytes([b[o], b[o + 1]]);
    let u32_at = |b: &[u8], o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);

    let front = imx386::make_imx663(&lib).unwrap();
    assert_eq!(&front[0..4], b"OSCS");
    assert_eq!(u16_at(&front, 4), 1); // version
    assert_eq!(u16_at(&front, 6), 1); // num_modes
    assert_eq!(u16_at(&front, 8), 0x0663); // chip_id
    assert_eq!(u16_at(&front, 10), 0); // RGGB
    assert_eq!(u16_at(&front, 16), 18); // exposure_margin
    assert_eq!(u32_at(&front, 24), 3); // init_count (0x0100 stripped)
    assert_eq!(u16_at(&front, 28), 3840);
    assert_eq!(u16_at(&front, 30), 2880);
    assert_eq!(u32_at(&front, 36), 705_331_200);
    assert_eq!(u32_at(&front, 40), 829_440_000);

    let tele = imx386::make_imx586(&lib).unwrap();
    assert_eq!(&tele[0..4], b"OSCS");
    assert_eq!(u16_at(&tele, 4), 1);
    assert_eq!(u16_at(&tele, 6), 1);
    assert_eq!(u16_at(&tele, 8), 0x0586);
    assert_eq!(u16_at(&tele, 10), 0);
    assert_eq!(u16_at(&tele, 16), 48);
    assert_eq!(u32_at(&tele, 24), 3); // init_count (0x0100 stripped)
    assert_eq!(u16_at(&tele, 28), 4000);
    assert_eq!(u16_at(&tele, 30), 3000);
    assert_eq!(u32_at(&tele, 36), 1_459_814_400);
    assert_eq!(u32_at(&tele, 40), 1_019_904_000);
}
