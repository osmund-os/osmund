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
        dcphy::make(&empty).unwrap_err(),
    ] {
        assert!(e.contains("doesn't know"), "{e}");
    }
}
