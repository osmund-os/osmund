//! The phone's lenses, and which of them this kernel can use right now.

use crate::exposure::GainCurve;
use crate::media::{self, Graph, Link};
use crate::raw::{Bayer, Packing};
use crate::sys::Device;
use std::path::{Path, PathBuf};

/// How a lens is wired and what its sensor can do.
#[derive(Clone, Debug)]
pub struct Lens {
    /// The name the camera app uses (`0.7x`, `1x`, `4x`, `front`)
    pub name: &'static str,
    /// The camera receiver's kernel driver
    pub driver: &'static str,
    /// The start of the sensor's name in the kernel, and of the video node's
    pub sensor: &'static str,
    pub video: &'static str,
    pub bayer: Bayer,
    pub packing: Packing,
    /// The picture on the wire (a MEDIA_BUS_FMT number) and in memory (a V4L2 fourcc)
    pub bus_code: u32,
    pub fourcc: [u8; 4],
    pub photo: (usize, usize),
    pub live: (usize, usize),
    pub black: u16,
    /// Clockwise quarter turns to stand upright
    pub turns: u8,
    /// It faces you: the viewfinder shows a mirror's picture, saved photos and videos don't
    pub mirror: bool,
    /// Analogue gain code mapping for this sensor family
    pub gain: GainCurve,
}

/// Pixel 6 Pro (`raven`) cameras:
/// - `0.7x`: Sony IMX386 ultrawide (`hsi2c_3` 0x1a, CSIS link 1, 4-lane D-PHY)
/// - `1x`: Samsung S5KGN1 50 MP main (`hsi2c_1` 0x3d, CSIS link 0, 3-trio C-PHY, 12.5 MP tetracell)
/// - `4x`: Sony IMX586 48 MP periscope telephoto (`hsi2c_4` 0x1a, CSIS link 2, 4-lane D-PHY)
/// - `front`: Sony IMX663 11.1 MP selfie (`hsi2c_2` 0x1a, CSIS link 4, 4-lane D-PHY)
pub const LENSES: &[Lens] = &[
    Lens {
        name: "0.7x",
        driver: "gs201-csis",
        sensor: "imx386",
        video: "gs201-csis-wdma",
        bayer: Bayer::Rggb,
        packing: Packing::Ten,
        bus_code: 0x300f,
        fourcc: *b"pRAA",
        photo: (4032, 3016),
        live: (2016, 1508),
        black: 64,
        turns: 1,
        mirror: false,
        gain: GainCurve::Sony512,
    },
    Lens {
        name: "1x",
        driver: "gs201-csis",
        sensor: "s5kgn1",
        video: "gs201-csis-wdma",
        bayer: Bayer::Grbg,
        packing: Packing::Ten,
        bus_code: 0x300a,
        fourcc: *b"pGAA",
        photo: (4080, 3072),
        live: (2032, 1536),
        black: 64,
        turns: 1,
        mirror: false,
        gain: GainCurve::Linear32,
    },
    Lens {
        name: "4x",
        driver: "gs201-csis",
        sensor: "imx586",
        video: "gs201-csis-wdma",
        bayer: Bayer::Rggb,
        packing: Packing::Ten,
        bus_code: 0x300f,
        fourcc: *b"pRAA",
        photo: (4000, 3000),
        live: (2000, 1500),
        black: 64,
        turns: 1,
        mirror: false,
        gain: GainCurve::Sony512,
    },
    Lens {
        name: "front",
        driver: "gs201-csis",
        sensor: "imx663",
        video: "gs201-csis-wdma",
        bayer: Bayer::Rggb,
        packing: Packing::Ten,
        bus_code: 0x300f,
        fourcc: *b"pRAA",
        photo: (3840, 2880),
        live: (1920, 1440),
        black: 64,
        turns: 3,
        mirror: true,
        gain: GainCurve::Sony512,
    },
];

/// A lens the kernel has now: its media device and the way its pictures go.
#[derive(Clone, Debug)]
pub struct Found {
    pub media: PathBuf,
    pub graph: Graph,
    pub route: Vec<Link>,
}

/// One known lens and whether the running kernel currently exposes a complete media route for it.
#[derive(Clone, Debug)]
pub struct Discovered {
    pub lens: &'static Lens,
    pub found: Option<Found>,
}

/// Finds a known lens definition by its app-facing name (`0.7x`, `1x`, `4x`, `front`).
pub fn by_name(name: &str) -> Option<&'static Lens> {
    LENSES.iter().find(|l| l.name == name)
}

/// `"front"` for self-facing lenses, `"rear"` otherwise.
pub fn facing(lens: &Lens) -> &'static str {
    if lens.mirror {
        "front"
    } else {
        "rear"
    }
}

/// Chooses the target lens when flipping between front and rear cameras.
///
/// From `"front"`, prefers the rear `"1x"` main lens, then `"0.7x"`, then `"4x"`, then any other
/// ready rear lens. From a rear lens, switches to `"front"` if ready, or cycles to the next ready
/// lens when multiple rear lenses are available.
pub fn flip_target<'a>(current: &str, ready: &[&'a str]) -> Option<&'a str> {
    if current == "front" {
        for pref in ["1x", "0.7x", "4x"] {
            if let Some(&l) = ready.iter().find(|&&l| l == pref) {
                return Some(l);
            }
        }
        return ready.iter().copied().find(|&l| l != "front");
    }
    if let Some(&front) = ready.iter().find(|&&l| l == "front") {
        return Some(front);
    }
    let pos = ready.iter().position(|&l| l == current)?;
    if ready.len() > 1 {
        Some(ready[(pos + 1) % ready.len()])
    } else {
        None
    }
}

fn media_devices() -> Result<Vec<PathBuf>, String> {
    let mut names: Vec<PathBuf> = std::fs::read_dir("/dev")
        .map_err(|e| format!("/dev: {e}"))?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("media"))
        .map(|e| e.path())
        .collect();
    names.sort();
    Ok(names)
}

fn read_media(media: &Path) -> std::io::Result<(String, Graph)> {
    let d = Device::open(media)?;
    let driver = media::driver(&d)?;
    let graph = Graph::read(&d)?;
    Ok((driver, graph))
}

/// Scans a list of media devices once and resolves every known lens against them.
pub fn discover_from<F>(media_paths: &[PathBuf], mut read: F) -> (Vec<Discovered>, Option<String>)
where
    F: FnMut(&Path) -> std::io::Result<(String, Graph)>,
{
    let mut opened: Vec<(PathBuf, String, Graph)> = Vec::new();
    let mut refused = None;
    for media in media_paths {
        match read(media) {
            Ok((driver, graph)) => opened.push((media.clone(), driver, graph)),
            Err(e) => refused = Some(format!("{}: {e}", media.display())),
        }
    }
    let discovered = LENSES
        .iter()
        .map(|lens| {
            let found = opened.iter().find_map(|(media, driver, graph)| {
                if driver != lens.driver {
                    return None;
                }
                graph.route(lens.sensor, lens.video).map(|route| Found {
                    media: media.clone(),
                    graph: graph.clone(),
                    route,
                })
            });
            Discovered { lens, found }
        })
        .collect();
    (discovered, refused)
}

/// Scans `/dev/media*` once and returns availability for every known lens.
pub fn discover() -> (Vec<Discovered>, Option<String>) {
    match media_devices() {
        Ok(paths) => discover_from(&paths, read_media),
        Err(e) => (
            LENSES
                .iter()
                .map(|lens| Discovered { lens, found: None })
                .collect(),
            Some(e),
        ),
    }
}

/// Looks through `/dev/media*` for a single lens. None when there is no such camera; an error when
/// there is one we may not open.
pub fn find(lens: &Lens) -> Result<Option<Found>, String> {
    let names = media_devices()?;
    let mut refused = None;
    for media in names {
        match read_media(&media) {
            Ok((driver, graph)) if driver == lens.driver => {
                if let Some(route) = graph.route(lens.sensor, lens.video) {
                    return Ok(Some(Found {
                        media,
                        graph,
                        route,
                    }));
                }
            }
            Ok(_) => {}
            Err(e) => refused = Some(format!("{}: {e}", media.display())),
        }
    }
    refused.map_or(Ok(None), Err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::Part;

    fn part(id: u32, name: &str, minor: u32, video: bool) -> Part {
        Part {
            id,
            name: name.into(),
            node: Some((81, minor)),
            video,
        }
    }

    fn link(from: u32, to: u32) -> Link {
        Link {
            from: (from, 0),
            to: (to, 0),
            flags: 0,
        }
    }

    #[test]
    fn discovers_multiple_lenses_across_separate_media_devices() {
        let paths: Vec<PathBuf> = ["/dev/media0", "/dev/media1", "/dev/media2", "/dev/media3"]
            .into_iter()
            .map(PathBuf::from)
            .collect();

        let (found, err) = discover_from(&paths, |p| {
            let graph = match p.to_str().unwrap() {
                "/dev/media0" => Graph {
                    parts: vec![
                        part(1, "s5kgn1 0-003d", 0, false),
                        part(2, "gs201-csis link 0", 1, false),
                        part(3, "gs201-csis-wdma0", 0, true),
                    ],
                    links: vec![link(1, 2), link(2, 3)],
                },
                "/dev/media1" => Graph {
                    parts: vec![
                        part(1, "imx386 2-001a", 2, false),
                        part(2, "gs201-csis link 1", 3, false),
                        part(3, "gs201-csis-wdma0", 1, true),
                    ],
                    links: vec![link(1, 2), link(2, 3)],
                },
                "/dev/media2" => Graph {
                    parts: vec![
                        part(1, "imx586 3-001a", 4, false),
                        part(2, "gs201-csis link 2", 5, false),
                        part(3, "gs201-csis-wdma0", 2, true),
                    ],
                    links: vec![link(1, 2), link(2, 3)],
                },
                "/dev/media3" => Graph {
                    parts: vec![
                        part(1, "imx663 1-001a", 6, false),
                        part(2, "gs201-csis link 4", 7, false),
                        part(3, "gs201-csis-wdma0", 3, true),
                    ],
                    links: vec![link(1, 2), link(2, 3)],
                },
                _ => unreachable!(),
            };
            Ok(("gs201-csis".to_owned(), graph))
        });

        assert!(err.is_none());
        assert_eq!(found.len(), 4);
        let ready: Vec<(&str, &str, &Path)> = found
            .iter()
            .filter_map(|d| {
                d.found
                    .as_ref()
                    .map(|f| (d.lens.name, facing(d.lens), f.media.as_path()))
            })
            .collect();
        assert_eq!(
            ready,
            vec![
                ("0.7x", "rear", Path::new("/dev/media1")),
                ("1x", "rear", Path::new("/dev/media0")),
                ("4x", "rear", Path::new("/dev/media2")),
                ("front", "front", Path::new("/dev/media3")),
            ]
        );
    }

    #[test]
    fn partial_bringup_reports_only_loaded_lenses_ready() {
        let paths = vec![PathBuf::from("/dev/media0")];
        let (found, err) = discover_from(&paths, |_| {
            Ok((
                "gs201-csis".to_owned(),
                Graph {
                    parts: vec![
                        part(1, "imx386 0-001a", 0, false),
                        part(2, "gs201-csis link 1", 1, false),
                        part(3, "gs201-csis-wdma0", 0, true),
                    ],
                    links: vec![link(1, 2), link(2, 3)],
                },
            ))
        });
        assert!(err.is_none());
        let ready: Vec<&str> = found
            .iter()
            .filter(|d| d.found.is_some())
            .map(|d| d.lens.name)
            .collect();
        assert_eq!(ready, vec!["0.7x"]);
    }

    #[test]
    fn flip_switches_between_front_and_preferred_rear() {
        let all = ["0.7x", "1x", "4x", "front"];
        assert_eq!(flip_target("0.7x", &all), Some("front"));
        assert_eq!(flip_target("1x", &all), Some("front"));
        assert_eq!(flip_target("front", &all), Some("1x"));

        // Without 1x, flipping back from front picks 0.7x
        assert_eq!(flip_target("front", &["0.7x", "front"]), Some("0.7x"));
        // Without front, flipping cycles across ready rear lenses
        assert_eq!(flip_target("0.7x", &["0.7x", "1x"]), Some("1x"));
        assert_eq!(flip_target("1x", &["0.7x", "1x"]), Some("0.7x"));
        // Single lens cannot flip
        assert_eq!(flip_target("0.7x", &["0.7x"]), None);
    }
}
