// SPDX-License-Identifier: MIT
//! Swaps the device trees inside an Android `vendor_boot` image (header v4), and proves that nothing else
//! changed. A laptop tool: the phone never needs it. It only reads its inputs and writes the one named file.
//!
//! vendor_boot make OLD.img OUT.img TREE.dtb...     replace the device trees, in this order
//! vendor_boot check OLD.img NEW.img ALLOWED.txt    exit 0 only if every difference is an allowed one
//!
//! `check` shares no result with `make`: it takes both files apart again. Outside the device trees every byte
//! must be equal, apart from the header's own device tree size. Inside, both sides are read into plain lists of
//! properties, and each property that was added, removed or changed must be named in ALLOWED.txt.

use std::collections::{BTreeMap, BTreeSet};
use std::process::ExitCode;

type Fault = Result<(), String>;

const HEADER: usize = 2128;
const RAMDISK_SIZE: usize = 24;
const DTB_SIZE: usize = 2100;

fn word(d: &[u8], at: usize, big: bool) -> Result<usize, String> {
    let b: [u8; 4] = d
        .get(at..at.saturating_add(4))
        .and_then(|b| b.try_into().ok())
        .ok_or_else(|| format!("the data ends before offset {at}"))?;
    Ok(if big {
        u32::from_be_bytes(b)
    } else {
        u32::from_le_bytes(b)
    } as usize)
}

/// Where each part of the image lies: header page, ramdisk, device trees, and all that follows.
struct Parts<'a> {
    page: usize,
    head: &'a [u8],
    ramdisk: &'a [u8],
    trees: &'a [u8],
    /// Padding after the trees: must be zero
    pad: &'a [u8],
    rest: &'a [u8],
}

fn up(n: usize, page: usize) -> usize {
    n.div_ceil(page) * page
}

fn parts(d: &[u8]) -> Result<Parts<'_>, String> {
    if d.get(..8) != Some(b"VNDRBOOT") || word(d, 8, false)? != 4 {
        return Err("not a vendor_boot image with header version 4".into());
    }
    let page = word(d, 12, false)?;
    if !page.is_power_of_two() || !(2048..=16384).contains(&page) {
        return Err(format!("page size {page}"));
    }
    if word(d, 2096, false)? != HEADER {
        return Err("the header has another size".into());
    }
    let ramdisk = up(HEADER, page);
    let trees = ramdisk + up(word(d, RAMDISK_SIZE, false)?, page);
    let size = word(d, DTB_SIZE, false)?;
    let rest = trees + up(size, page);
    // The ramdisk table and the boot config
    let end = rest + up(word(d, 2112, false)?, page) + up(word(d, 2124, false)?, page);
    if size == 0 || end != d.len() {
        return Err(format!(
            "the header describes {end} bytes, the file has {}",
            d.len()
        ));
    }
    Ok(Parts {
        page,
        head: &d[..ramdisk],
        ramdisk: &d[ramdisk..trees],
        trees: &d[trees..trees + size],
        pad: &d[trees + size..rest],
        rest: &d[rest..],
    })
}

/// The device trees stand one after the other with nothing between them.
fn split(mut d: &[u8]) -> Result<Vec<&[u8]>, String> {
    let mut all = Vec::new();
    while !d.is_empty() {
        let size = word(d, 4, true)?;
        if word(d, 0, true)? != 0xd00d_feed || size < 40 || size > d.len() {
            return Err(format!("device tree {} is damaged", all.len()));
        }
        all.push(&d[..size]);
        d = &d[size..];
    }
    Ok(all)
}

fn text(d: &[u8], at: usize) -> Result<&str, String> {
    let d = d.get(at..).ok_or("a name lies outside the tree")?;
    let end = d.iter().position(|b| *b == 0).ok_or("a name never ends")?;
    std::str::from_utf8(&d[..end]).map_err(|_| "a name is not text".into())
}

/// Every property by its full path. A node counts as a property named "/", so that empty nodes show up too.
fn flat(d: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let (tree, names) = (word(d, 8, true)?, word(d, 12, true)?);
    let mut all = BTreeMap::new();
    let mut path: Vec<String> = Vec::new();
    let mut at = tree;
    // The reserved memory list is not part of the tree
    let mut r = word(d, 16, true)?;
    loop {
        let entry = d
            .get(r..r + 16)
            .ok_or("the reserved memory list never ends")?;
        if entry.iter().all(|b| *b == 0) {
            break;
        }
        all.insert(format!("reserved:{r:x}"), entry.to_vec());
        r += 16;
    }
    loop {
        let token = word(d, at, true)?;
        at += 4;
        match token {
            1 => {
                let name = text(d, at)?;
                at = (at + name.len() + 1).next_multiple_of(4);
                path.push(name.to_owned());
                if all.insert(path.join("/") + "/", Vec::new()).is_some() {
                    return Err(format!("{} is there twice", path.join("/")));
                }
            }
            2 => {
                path.pop().ok_or("a node ends that never began")?;
            }
            3 => {
                let (size, name) = (word(d, at, true)?, word(d, at + 4, true)?);
                at += 8;
                let value = d.get(at..at + size).ok_or("a value is cut short")?;
                let key = format!("{}:{}", path.join("/"), text(d, names + name)?);
                if all.insert(key.clone(), value.to_vec()).is_some() {
                    return Err(format!("{key} is there twice"));
                }
                at = (at + size).next_multiple_of(4);
            }
            4 => {}
            9 if path.is_empty() => return Ok(all),
            _ => return Err(format!("unknown token {token} at {at}")),
        }
    }
}

/// `*` at the end of a line allows everything that begins so. The sign says what may happen there.
fn allowed(rules: &[&str], sign: char, key: &str, used: &mut BTreeSet<usize>) -> bool {
    let hit = rules.iter().position(|r| {
        r.strip_prefix(sign)
            .map(str::trim)
            .is_some_and(|r| match r.strip_suffix('*') {
                Some(start) => key.starts_with(start),
                None => key == r,
            })
    });
    hit.is_some_and(|n| {
        used.insert(n);
        true
    })
}

fn show(v: &[u8]) -> String {
    match v.strip_suffix(&[0]) {
        Some(t) if !t.is_empty() && t.iter().all(|b| (32..127).contains(b)) => {
            format!("\"{}\"", String::from_utf8_lossy(t))
        }
        _ => v
            .chunks(4)
            .take(6)
            .map(|c| c.iter().map(|b| format!("{b:02x}")).collect::<String>())
            .collect::<Vec<_>>()
            .join(" "),
    }
}

fn check(old: &[u8], new: &[u8], rules: &str) -> Fault {
    let (a, b) = (parts(old)?, parts(new)?);
    let mut head = b.head.to_vec();
    head[DTB_SIZE..DTB_SIZE + 4].copy_from_slice(&a.head[DTB_SIZE..DTB_SIZE + 4]);
    for (what, same) in [
        ("header, apart from the device tree size", a.head == head),
        ("ramdisk", a.ramdisk == b.ramdisk),
        ("ramdisk table and boot config", a.rest == b.rest),
        (
            "padding after the device trees",
            b.pad.iter().all(|b| *b == 0),
        ),
    ] {
        println!("{} {what}", if same { "same   " } else { "CHANGED" });
        if !same {
            return Err(format!("{what}: changed"));
        }
    }
    let rules: Vec<&str> = rules
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();
    let (old, new) = (split(a.trees)?, split(b.trees)?);
    if old.len() != new.len() {
        return Err(format!(
            "{} device trees, there were {}",
            new.len(),
            old.len()
        ));
    }
    let mut bad = 0;
    let mut used = BTreeSet::new();
    for (n, (old, new)) in old.iter().zip(&new).enumerate() {
        // Version, boot processor and the like
        if old[20..32] != new[20..32] {
            return Err(format!("device tree {n}: another kind of header"));
        }
        let (old, new) = (flat(old)?, flat(new)?);
        let (mut added, mut changed) = (0, 0);
        for key in old.keys().chain(new.keys()).collect::<BTreeSet<_>>() {
            let (sign, line) = match (old.get(key), new.get(key)) {
                (Some(x), Some(y)) if x == y => continue,
                (Some(x), Some(y)) => {
                    changed += 1;
                    ('~', format!("{key}: {} -> {}", show(x), show(y)))
                }
                (None, _) => {
                    added += 1;
                    ('+', key.clone())
                }
                (_, None) => ('-', key.clone()),
            };
            let fine = allowed(&rules, sign, key, &mut used);
            if !fine {
                bad += 1;
            }
            // Additions are many and new: naming the changes to what was there matters more
            if !fine || sign == '~' {
                println!(
                    "tree {n} {} {sign} {line}",
                    if fine { "allowed    " } else { "NOT ALLOWED" }
                );
            }
        }
        println!(
            "tree {n}: {} of {} old entries untouched, {changed} changed, {added} added",
            old.len() - changed,
            old.len()
        );
    }
    for (n, rule) in rules.iter().enumerate() {
        if !used.contains(&n) {
            println!("missing     {rule}");
            bad += 1;
        }
    }
    if bad > 0 {
        return Err(format!("{bad} differences are not as expected"));
    }
    Ok(())
}

fn make(old: &[u8], trees: &[u8]) -> Result<Vec<u8>, String> {
    let p = parts(old)?;
    split(trees)?;
    let size = u32::try_from(trees.len()).map_err(|_| "the device trees are too large")?;
    let mut new = p.head.to_vec();
    new[DTB_SIZE..DTB_SIZE + 4].copy_from_slice(&size.to_le_bytes());
    new.extend(p.ramdisk);
    new.extend(trees);
    new.resize(up(new.len(), p.page), 0);
    new.extend(p.rest);
    Ok(new)
}

fn run() -> Fault {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let read = |p: &str| std::fs::read(p).map_err(|e| format!("{p}: {e}"));
    match args.as_slice() {
        ["make", old, out, trees @ ..] if !trees.is_empty() => {
            let mut all = Vec::new();
            for t in trees {
                all.extend(read(t)?);
            }
            std::fs::write(out, make(&read(old)?, &all)?).map_err(|e| format!("{out}: {e}"))
        }
        ["check", old, new, rules] => {
            let rules = String::from_utf8(read(rules)?).map_err(|_| "the rules are not text")?;
            check(&read(old)?, &read(new)?, &rules)
        }
        _ => Err(
            "vendor_boot make OLD OUT TREE.dtb... | vendor_boot check OLD NEW ALLOWED.txt".into(),
        ),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => {
            println!("OK");
            ExitCode::SUCCESS
        }
        Err(e) => {
            println!("FAILED: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tree with one node "a" holding the given properties.
    fn tree(props: &[(&str, &[u8])]) -> Vec<u8> {
        let (mut body, mut names) = (Vec::new(), Vec::new());
        let w = |n: usize| u32::try_from(n).unwrap().to_be_bytes();
        body.extend([w(1), w(0), w(1)].concat());
        body.extend(b"a\0\0\0");
        for (name, value) in props {
            body.extend([w(3), w(value.len()), w(names.len())].concat());
            body.extend(*value);
            body.resize(body.len().next_multiple_of(4), 0);
            names.extend(name.bytes().chain([0]));
        }
        body.extend([w(2), w(2), w(9)].concat());
        let size = 56 + body.len() + names.len();
        let mut d: Vec<u8> = [
            0xd00d_feed,
            size,
            56,
            56 + body.len(),
            40,
            17,
            16,
            0,
            names.len(),
            body.len(),
        ]
        .into_iter()
        .flat_map(w)
        .collect();
        d.resize(56, 0);
        [d, body, names].concat()
    }

    fn image(trees: &[u8]) -> Vec<u8> {
        let mut d = vec![0; 4096];
        d[..8].copy_from_slice(b"VNDRBOOT");
        for (at, n) in [
            (8, 4),
            (12, 2048),
            (RAMDISK_SIZE, 3000),
            (2096, HEADER),
            (DTB_SIZE, trees.len()),
            (2112, 108),
        ] {
            d[at..at + 4].copy_from_slice(&u32::try_from(n).unwrap().to_le_bytes());
        }
        d.extend([7; 3000]);
        d.resize(8192, 0);
        d.extend(trees);
        d.resize(up(d.len(), 2048), 0);
        d.extend([9; 108]);
        d.resize(up(d.len(), 2048), 0);
        d
    }

    #[test]
    fn only_the_named_changes_pass() {
        let (x, y) = (
            tree(&[("status", b"okay\0"), ("reg", &[1])]),
            tree(&[
                ("reg", &[1]),
                ("status", b"disabled\0"),
                ("new", &[0; 3000]),
            ]),
        );
        let old = image(&[x.clone(), x.clone()].concat());
        let new = make(&old, &[y.clone(), y.clone()].concat()).unwrap();
        assert!(new.len() > old.len());
        let rules = "# words\n~ /a:status\n+ /a:n*\n";
        assert_eq!(check(&old, &new, rules), Ok(()));
        assert_eq!(make(&new, &[x.clone(), x.clone()].concat()).unwrap(), old);

        // Too few rules, the wrong sign, and a rule for something that didn't happen
        for r in [
            "~ /a:status",
            "+ /a:n*",
            "+ /a:status\n+ /a:n*",
            "~ /a:status\n+ /a:n*\n- /a:reg",
        ] {
            assert!(check(&old, &new, r).is_err(), "{r}");
        }
        // One tree fewer, another value, a property lost
        for t in [
            y.clone(),
            [y.clone(), tree(&[("reg", &[2]), ("status", b"disabled\0")])].concat(),
            [y.clone(), tree(&[("status", b"disabled\0")])].concat(),
        ] {
            assert!(check(&old, &make(&old, &t).unwrap(), rules).is_err());
        }
    }

    #[test]
    fn a_change_anywhere_else_fails() {
        let old = image(&tree(&[("reg", &[1])]));
        assert_eq!(check(&old, &old, ""), Ok(()));
        for at in (0..old.len()).step_by(13) {
            let mut bad = old.clone();
            bad[at] ^= 0x40;
            // Bytes the tree format itself ignores are the only ones that may pass
            let tree = 8192..8192 + word(&old, DTB_SIZE, false).unwrap();
            assert!(
                check(&old, &bad, "").is_err() || tree.contains(&at),
                "byte {at}"
            );
        }
        for end in (0..old.len()).step_by(97) {
            assert!(check(&old, &old[..end], "").is_err(), "cut at {end}");
        }
        assert!(make(&old, b"not a tree").is_err());
    }
}
