//! Which carrier the SIM belongs to, and what the phone needs to know for it: the internet access point
//! and the modem's own profile for that network. Settings typed by the user always win.

use std::fs;
use std::path::Path;

use rusqlite::{Connection, OpenFlags};

use crate::wire::Apn;

/// The settings file: `name = value` lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub apn: Option<Apn>,
    /// A manifest number, or empty for none, or `None` to choose by the SIM
    pub profile: Option<String>,
    pub data: bool,
    pub roaming: bool,
    pub call_sound: bool,
    /// Whose members may use the modem
    pub group: String,
}

impl Settings {
    pub fn read(text: &str) -> Self {
        let get = |name: &str| {
            let mut lines = text.lines().map(str::trim).filter(|l| !l.starts_with('#'));
            let value = lines.find_map(|l| {
                let (n, v) = l.split_once('=')?;
                (n.trim() == name).then(|| v.trim())
            })?;
            (!value.is_empty() && value != "auto").then(|| value.to_string())
        };
        let on = |name: &str, usual: bool| match get(name).as_deref() {
            Some("on" | "yes") => true,
            Some("off" | "no") => false,
            _ => usual,
        };
        let or_empty = |name: &str| get(name).unwrap_or_default();
        Self {
            apn: get("apn")
                .and_then(|n| Apn::new(&n, &or_empty("apn_user"), &or_empty("apn_password"))),
            profile: get("carrier_profile").map(|p| if p == "none" { String::new() } else { p }),
            data: on("data", true),
            roaming: on("roaming", false),
            call_sound: on("call_sound", true),
            group: get("group").unwrap_or_else(|| "sudo".into()),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Carrier {
    /// The name to show when the network doesn't give one
    pub name: String,
    pub apn: Option<Apn>,
    pub manifest: Option<[u8; 20]>,
}

struct Known {
    /// Home networks this holds for
    networks: &'static [&'static str],
    /// How the SIM names itself, for carriers that share another one's network. Empty for the network's own.
    named: &'static str,
    name: &'static str,
    /// Access point, user, password: all published by the carriers
    apn: (&'static str, &'static str, &'static str),
}

const VODAFONE: &[&str] = &["23415"];
const O2: &[&str] = &["23402", "23410", "23411"];
const THREE: &[&str] = &["23420"];
const EE: &[&str] = &["23430", "23433", "23434"];

const KNOWN: [Known; 9] = [
    Known {
        networks: VODAFONE,
        named: "lebara",
        name: "Lebara",
        apn: ("uk.lebara.mobi", "wap", "wap"),
    },
    Known {
        networks: VODAFONE,
        named: "voxi",
        name: "VOXI",
        apn: ("pp.vodafone.co.uk", "wap", "wap"),
    },
    Known {
        networks: O2,
        named: "giffgaff",
        name: "giffgaff",
        apn: ("giffgaff.com", "giffgaff", ""),
    },
    Known {
        networks: THREE,
        named: "smarty",
        name: "SMARTY",
        apn: ("mob.asm.net", "", ""),
    },
    Known {
        networks: THREE,
        named: "id",
        name: "iD Mobile",
        apn: ("id", "", ""),
    },
    Known {
        networks: VODAFONE,
        named: "",
        name: "Vodafone",
        apn: ("wap.vodafone.co.uk", "wap", "wap"),
    },
    Known {
        networks: O2,
        named: "",
        name: "O2",
        apn: ("mobile.o2.co.uk", "o2web", "password"),
    },
    Known {
        networks: THREE,
        named: "",
        name: "Three",
        apn: ("three.co.uk", "", ""),
    },
    Known {
        networks: EE,
        named: "",
        name: "EE",
        apn: ("everywhere", "eesecure", "secure"),
    },
];

/// The home network's number, from the front of the subscriber number. Network codes have two digits, in
/// North America three.
fn homes(subscriber: &str) -> [&str; 2] {
    let two = subscriber.get(..5).unwrap_or("");
    let three = subscriber.get(..6).unwrap_or("");
    if subscriber.starts_with('3') {
        [three, two]
    } else {
        [two, three]
    }
}

/// `named` is what the SIM calls its carrier, or empty. The subscriber number goes no further than this.
pub fn choose(settings: &Settings, vendor: &Path, subscriber: &str, named: &str) -> Carrier {
    let homes = homes(subscriber);
    let named = named.trim().to_lowercase();
    let known = homes.iter().find_map(|home| {
        let mut fits = KNOWN.iter().filter(|k| k.networks.contains(home));
        fits.find(|k| k.named.is_empty() || named.split_whitespace().next() == Some(k.named))
    });
    let manifest = match &settings.profile {
        Some(p) => p.clone(),
        None => homes
            .iter()
            .find_map(|home| manifest_for(vendor, home))
            .unwrap_or_default(),
    };
    Carrier {
        name: known.map_or_else(String::new, |k| k.name.into()),
        apn: settings
            .apn
            .clone()
            .or_else(|| known.and_then(|k| Apn::new(k.apn.0, k.apn.1, k.apn.2))),
        manifest: usable(vendor, &manifest),
    }
}

const PROFILES: &str = "vendor/firmware/carrierconfig";

/// The profile for a network's own SIMs, from the list that came with the modem's firmware.
fn manifest_for(vendor: &Path, home: &str) -> Option<String> {
    let list = vendor.join(PROFILES).join("cfg.db");
    let db = Connection::open_with_flags(list, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    let any = |c: &str| format!("coalesce(i.{c}, '%') = '%'");
    let general = ["spn", "imsi_prefix_xpattern", "gid1", "gid2"]
        .map(any)
        .join(" AND ");
    db.query_row(
        &format!(
            "SELECT m.confman FROM carrier_info i JOIN confmap m ON m.carrier_id = CAST(i.carrier_id AS TEXT)
             WHERE i.mccmnc = ?1 AND {general} LIMIT 1"
        ),
        [home],
        |r| r.get(0),
    )
    .ok()
}

/// The number as bytes, if the modem will find that profile where it looks.
fn usable(vendor: &Path, manifest: &str) -> Option<[u8; 20]> {
    let good = manifest.len() == 40 && manifest.bytes().all(|b| b.is_ascii_hexdigit());
    if !good || fs::metadata(vendor.join(PROFILES).join("manifests").join(manifest)).is_err() {
        return None;
    }
    let mut raw = [0; 20];
    for (i, b) in raw.iter_mut().enumerate() {
        *b = u8::from_str_radix(&manifest[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(raw)
}

/// The carrier's name as the SIM stores it: a flag, then letters padded with 0xff.
pub fn name_on_sim(reply: &[u8]) -> String {
    let [0x90, 0, _, _, _, name @ ..] = reply else {
        return String::new();
    };
    name.iter()
        .take(16)
        .take_while(|b| **b != 0xff)
        .filter(|b| b.is_ascii_graphic() || **b == b' ')
        .map(|b| char::from(*b))
        .collect()
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub const MANIFEST: &str = "00112233445566778899aabbccddeeff00112233";

    /// A made-up list with the columns of the real one.
    pub fn vendor(root: &Path) {
        let folder = root.join(PROFILES);
        fs::create_dir_all(folder.join("manifests")).unwrap();
        fs::write(folder.join("manifests").join(MANIFEST), "").unwrap();
        let db = Connection::open(folder.join("cfg.db")).unwrap();
        db.execute_batch(&format!(
            "CREATE TABLE carrier_info (carrier_id INTEGER, mccmnc TEXT, imsi_prefix_xpattern TEXT DEFAULT '%',
                 spn TEXT DEFAULT '%', gid1 TEXT DEFAULT '%', gid2 TEXT DEFAULT '%');
             CREATE TABLE confmap (carrier_id TEXT, parent_id TEXT, confman TEXT);
             INSERT INTO carrier_info (carrier_id, mccmnc, spn) VALUES (9, '23415', 'Other'), (28, '23415', '%');
             INSERT INTO confmap VALUES ('9', NULL, 'nothing'), ('28', NULL, '{MANIFEST}');"
        ))
        .unwrap();
    }

    #[test]
    fn the_carrier_comes_from_the_sim_unless_typed() {
        let dir = tempfile::tempdir().unwrap();
        vendor(dir.path());
        let auto = Settings::read("");
        let pick = |s: &Settings, sub: &str, name: &str| choose(s, dir.path(), sub, name);
        let lebara = pick(&auto, "234150000000000", "Lebara");
        assert_eq!(
            (lebara.name.as_str(), lebara.manifest.unwrap()[1]),
            ("Lebara", 0x11)
        );
        let apn = lebara.apn.unwrap();
        assert_eq!(
            (apn.name.as_str(), apn.user.as_str()),
            ("uk.lebara.mobi", "wap")
        );
        assert_eq!(pick(&auto, "234150000000000", "").name, "Vodafone");
        assert_eq!(pick(&auto, "234150000000000", "Ideal").name, "Vodafone");
        assert_eq!(
            pick(&auto, "234300000000000", "").apn.unwrap().name,
            "everywhere"
        );
        assert_eq!(pick(&auto, "262010000000000", ""), Carrier::default());

        let typed = Settings::read(
            "# note\napn = web.example\napn_user=u\n carrier_profile = none\ndata = off\n",
        );
        let c = pick(&typed, "234150000000000", "Lebara");
        assert_eq!(
            (c.apn.unwrap().name.as_str(), c.manifest),
            ("web.example", None)
        );
        assert!(!typed.data && !typed.roaming && typed.group == "sudo");
        let wrong = Settings::read(&format!("carrier_profile = {}", "0".repeat(40)));
        assert_eq!(pick(&wrong, "234150000000000", "").manifest, None);
    }

    #[test]
    fn the_name_on_a_sim_is_read() {
        let mut r = vec![0x90, 0, 17, 0, 1];
        r.extend(b"Lebara");
        r.extend([0xff; 10]);
        assert_eq!(name_on_sim(&r), "Lebara");
        assert_eq!(name_on_sim(&[0x6a, 0x82, 0, 0]), "");
    }

    /// Set OSMUND_TEST_VENDOR to the folder with the phone's own files to check against the real list.
    #[test]
    fn the_real_list_knows_the_uk_networks() {
        let Some(vendor) = std::env::var_os("OSMUND_TEST_VENDOR") else {
            return;
        };
        for home in ["23415", "23410", "23420", "23430"] {
            let c = choose(
                &Settings::read(""),
                Path::new(&vendor),
                &format!("{home}0000000000"),
                "",
            );
            assert!(c.manifest.is_some(), "{home}");
        }
    }
}
