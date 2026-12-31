//! The phone's lenses, and which of them this kernel can use right now.

use crate::media::{self, Graph, Link};
use crate::raw::{Bayer, Packing};
use crate::sys::Device;
use std::path::{Path, PathBuf};

/// How a lens is wired and what its sensor can do.
#[derive(Clone, Debug)]
pub struct Lens {
    /// The name the camera app uses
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
    /// Clockwise quarter turns to stand upright. To check on the phone.
    pub turns: u8,
    /// It faces you: the viewfinder shows a mirror's picture, saved photos and videos don't
    pub mirror: bool,
}

/// Pixel 6 Pro. Only lenses with a driver are here: the 4x (IMX586) and front (IMX663) sensors
/// have none yet, and the main one (GN1) waits for its own bring-up.
pub const LENSES: &[Lens] = &[Lens {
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
    turns: 3,
    mirror: false,
}];

/// A lens the kernel has now: its media device and the way its pictures go.
#[derive(Clone, Debug)]
pub struct Found {
    pub media: PathBuf,
    pub graph: Graph,
    pub route: Vec<Link>,
}

/// Looks through `/dev/media*` for a lens. None when there is no such camera; an error when there
/// is one we may not open.
pub fn find(lens: &Lens) -> Result<Option<Found>, String> {
    let mut names: Vec<PathBuf> = std::fs::read_dir("/dev")
        .map_err(|e| format!("/dev: {e}"))?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("media"))
        .map(|e| e.path())
        .collect();
    names.sort();
    let mut refused = None;
    for media in names {
        match look(&media, lens) {
            Ok(Some(f)) => return Ok(Some(f)),
            Ok(None) => {}
            Err(e) => refused = Some(format!("{}: {e}", media.display())),
        }
    }
    refused.map_or(Ok(None), Err)
}

fn look(media: &Path, lens: &Lens) -> std::io::Result<Option<Found>> {
    let d = Device::open(media)?;
    if media::driver(&d)? != lens.driver {
        return Ok(None);
    }
    let graph = Graph::read(&d)?;
    Ok(graph.route(lens.sensor, lens.video).map(|route| Found {
        media: media.to_owned(),
        graph,
        route,
    }))
}
