//! The media graph: which sensor feeds which receiver and which video node, and the switches
//! between them.

use crate::sys::{self, Device, LinkSetup, MediaInfo, Plain};
use std::io;
use std::path::{Path, PathBuf};

const ENABLED: u32 = 1;
const IMMUTABLE: u32 = 2;
const KIND: u32 = 0xf000_0000; // MEDIA_LNK_FL_LINK_TYPE: 0 is a data link
const INTERFACE_LINK: u32 = 1 << 28;
const VIDEO_NODE: u32 = 0x200;
const PART_NODE: u32 = 0x203;

#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub id: u32,
    pub name: String,
    /// Its device file's number, if it has one
    pub node: Option<(u32, u32)>,
    pub video: bool,
}

/// A link between two parts: part id and pad number at each end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Link {
    pub from: (u32, u16),
    pub to: (u32, u16),
    pub flags: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Graph {
    pub parts: Vec<Part>,
    pub links: Vec<Link>,
}

/// Text in a fixed field, up to its first zero.
pub fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes.split(|&b| b == 0).next().unwrap_or_default()).into_owned()
}

impl Graph {
    pub fn read(device: &Device) -> io::Result<Self> {
        let sys::Parts {
            entities,
            interfaces,
            pads,
            links,
        } = device.topology()?;
        let pad = |id: u32| {
            pads.iter()
                .find(|p| p.id == id)
                .map(|p| (p.entity, p.index as u16))
        };
        let parts = entities
            .iter()
            .map(|e| {
                let node = links
                    .iter()
                    .filter(|l| l.flags & KIND == INTERFACE_LINK && l.sink == e.id)
                    .find_map(|l| {
                        interfaces
                            .iter()
                            .find(|i| i.id == l.source && [VIDEO_NODE, PART_NODE].contains(&i.kind))
                    });
                Part {
                    id: e.id,
                    name: text(&e.name),
                    node: node.map(|i| (i.major, i.minor)),
                    video: node.is_some_and(|i| i.kind == VIDEO_NODE),
                }
            })
            .collect();
        let links = links
            .iter()
            .filter(|l| l.flags & KIND == 0)
            .filter_map(|l| {
                Some(Link {
                    from: pad(l.source)?,
                    to: pad(l.sink)?,
                    flags: l.flags,
                })
            })
            .collect();
        Ok(Self { parts, links })
    }

    pub fn part(&self, id: u32) -> Option<&Part> {
        self.parts.iter().find(|p| p.id == id)
    }

    /// The shortest way from a sensor to a video node whose names start like these. `video` may be
    /// empty for any.
    pub fn route(&self, sensor: &str, video: &str) -> Option<Vec<Link>> {
        let start = self
            .parts
            .iter()
            .find(|p| !p.video && p.name.starts_with(sensor))?;
        let mut ways: Vec<Vec<Link>> = vec![Vec::new()];
        let mut seen = vec![start.id];
        while !ways.is_empty() {
            let mut longer = Vec::new();
            for way in ways {
                let here = way.last().map_or(start.id, |l| l.to.0);
                for l in self.links.iter().filter(|l| l.from.0 == here) {
                    let Some(next) = self.part(l.to.0) else {
                        continue;
                    };
                    let mut way = way.clone();
                    way.push(*l);
                    if next.video && next.name.starts_with(video) {
                        return Some(way);
                    }
                    if !next.video && !seen.contains(&next.id) {
                        seen.push(next.id);
                        longer.push(way);
                    }
                }
            }
            ways = longer;
        }
        None
    }

    /// Switches every link of a route on, and off any other that feeds the same inputs.
    pub fn connect(&self, device: &Device, route: &[Link]) -> Result<(), String> {
        let set = |l: &Link, on: bool| {
            let mut s = LinkSetup {
                source: l.from.0,
                source_pad: l.from.1,
                sink: l.to.0,
                sink_pad: l.to.1,
                flags: u32::from(on),
                ..LinkSetup::zero()
            };
            device.call(&sys::SETUP_LINK, &mut s).map_err(|e| {
                let name = |id| self.part(id).map_or("?", |p| p.name.as_str());
                format!("{} to {}: {e}", name(l.from.0), name(l.to.0))
            })
        };
        for l in route {
            let others = self
                .links
                .iter()
                .filter(|o| o.to == l.to && o.from != l.from);
            for o in others.filter(|o| o.flags & ENABLED != 0) {
                if o.flags & IMMUTABLE != 0 {
                    return Err("another sensor is wired to this receiver for good".to_owned());
                }
                set(o, false)?;
            }
            if l.flags & ENABLED == 0 {
                set(l, true)?;
            }
        }
        Ok(())
    }
}

/// The driver's name.
pub fn driver(device: &Device) -> io::Result<String> {
    let mut i = MediaInfo::zero();
    device.call(&sys::MEDIA_INFO, &mut i)?;
    Ok(text(&i.driver))
}

/// The file in `/dev` of a device number.
pub fn node_file(sys: &Path, dev: &Path, (major, minor): (u32, u32)) -> Result<PathBuf, String> {
    let path = sys.join(format!("dev/char/{major}:{minor}/uevent"));
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let name = text
        .lines()
        .find_map(|l| l.strip_prefix("DEVNAME="))
        .ok_or("a device without a name")?;
    if name.is_empty() || name.split('/').any(|p| p == ".." || p.is_empty()) {
        return Err(format!("{name} isn't a device name"));
    }
    Ok(dev.join(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(id: u32, name: &str, video: bool) -> Part {
        Part {
            id,
            name: name.into(),
            node: Some((81, id)),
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
    fn the_shortest_way_to_the_right_video_node() {
        let g = Graph {
            parts: vec![
                part(1, "imx386 0-001a", false),
                part(2, "gs201-csis link 1", false),
                part(3, "scaler", false),
                part(4, "gs201-csis-wdma0", true),
                part(5, "scaled", true),
                part(6, "imx586 3-001a", false),
            ],
            // A loop too: it must not hang
            links: vec![
                link(1, 3),
                link(3, 1),
                link(3, 5),
                link(1, 2),
                link(2, 3),
                link(2, 4),
            ],
        };
        assert_eq!(
            g.route("imx386", "gs201-csis-wdma"),
            Some(vec![link(1, 2), link(2, 4)])
        );
        assert_eq!(
            g.route("imx386", "scaled"),
            Some(vec![link(1, 3), link(3, 5)])
        );
        assert_eq!(g.route("imx586", ""), None);
        assert_eq!(g.route("gn1", ""), None);
    }

    #[test]
    fn device_names_stay_inside_dev() {
        let d = std::env::temp_dir().join(format!("osmund-media-{}", std::process::id()));
        for (n, name) in [(1, "v4l-subdev3"), (2, "../etc/passwd"), (3, "/etc/passwd")] {
            let at = d.join(format!("dev/char/81:{n}"));
            std::fs::create_dir_all(&at).unwrap();
            std::fs::write(
                at.join("uevent"),
                format!("MAJOR=81\nMINOR={n}\nDEVNAME={name}\n"),
            )
            .unwrap();
        }
        let file = |n| node_file(&d, "/dev".as_ref(), (81, n));
        assert_eq!(file(1), Ok("/dev/v4l-subdev3".into()));
        assert!(file(2).is_err() && file(3).is_err() && file(4).is_err());
        std::fs::remove_dir_all(d).unwrap();
    }
}
