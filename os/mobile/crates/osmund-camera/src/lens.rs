//! The phone's lenses, and which of them this kernel can use right now.

use crate::raw::Bayer;
use std::path::{Path, PathBuf};

/// How a lens is wired and what its sensor can do.
#[derive(Debug)]
pub struct Lens {
    /// The name the camera app uses
    pub name: &'static str,
    /// The start of the sensor's name in the kernel
    pub sensor: &'static str,
    /// The camera receiver it is wired to
    pub link: u32,
    pub bayer: Bayer,
    pub bus_code: u32,
    pub fourcc: &'static str,
    pub photo: (usize, usize),
    pub live: (usize, usize),
    pub black: u16,
    /// Clockwise quarter turns to stand upright. To check on the phone.
    pub turns: u8,
}

/// Pixel 6 Pro. Only lenses with a driver are here: the 4x (IMX586) and front (IMX663) sensors
/// have none yet, and the main one (GN1) waits for its own bring-up.
pub const LENSES: &[Lens] = &[Lens {
    name: "0.7x",
    sensor: "imx386",
    link: 1,
    bayer: Bayer::Rggb,
    bus_code: 0x300f,
    fourcc: "pRAA",
    photo: (4032, 3016),
    live: (2016, 1508),
    black: 64,
    turns: 3,
}];

/// The device files of a lens.
#[derive(Clone, Debug)]
pub struct Nodes {
    pub sensor: PathBuf,
    pub receiver: PathBuf,
    pub video: PathBuf,
}

/// Looks a lens up under `/sys/class/video4linux`.
pub fn find(sys: &Path, dev: &Path, lens: &Lens) -> Option<Nodes> {
    let mut nodes: Vec<(String, String, PathBuf)> = Vec::new();
    for e in std::fs::read_dir(sys).ok()?.flatten() {
        let node = e.file_name().to_string_lossy().into_owned();
        let name = std::fs::read_to_string(e.path().join("name"))
            .unwrap_or_default()
            .trim()
            .to_owned();
        let parent = std::fs::canonicalize(e.path().join("device")).unwrap_or_default();
        nodes.push((node, name, parent));
    }
    let receiver_name = format!("gs201-csis link {}", lens.link);
    let sensor = nodes
        .iter()
        .find(|n| n.0.starts_with("v4l-subdev") && n.1.split(' ').next() == Some(lens.sensor))?;
    let receiver = nodes
        .iter()
        .find(|n| n.0.starts_with("v4l-subdev") && n.1 == receiver_name)?;
    // The video node of the same receiver
    let video = nodes.iter().find(|n| {
        n.0.starts_with("video") && n.1.starts_with("gs201-csis-wdma") && n.2 == receiver.2
    })?;
    Some(Nodes {
        sensor: dev.join(&sensor.0),
        receiver: dev.join(&receiver.0),
        video: dev.join(&video.0),
    })
}
