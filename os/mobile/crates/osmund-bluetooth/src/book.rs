//! What BlueZ has said, kept small: only what the phone shows or decides by, and not more devices than a room holds.

use std::collections::{BTreeMap, HashMap};

use osmund_bus::V;

use crate::names;

pub const ADAPTER: &str = "org.bluez.Adapter1";
pub const DEVICE: &str = "org.bluez.Device1";
const BATTERY: &str = "org.bluez.Battery1";
const TRANSPORT: &str = "org.bluez.MediaTransport1";
const FACES: [&str; 4] = [ADAPTER, DEVICE, BATTERY, TRANSPORT];
const KEPT: [&str; 19] = [
    "Address",
    "Alias",
    "Appearance",
    "Class",
    "Connected",
    "Device",
    "Discoverable",
    "DiscoverableTimeout",
    "Icon",
    "Name",
    "Pairable",
    "PairableTimeout",
    "Paired",
    "Percentage",
    "Powered",
    "State",
    "Trusted",
    "UUID",
    "Discovering",
];
/// A crowd, or someone who makes devices up, must not fill the memory.
const MOST: usize = 400;

type Props = HashMap<String, V>;

#[derive(Default)]
pub struct Book {
    things: BTreeMap<String, HashMap<String, Props>>,
    /// In which order they came, so that a list doesn't move under a finger
    order: HashMap<String, u64>,
    came: u64,
}

/// A device, as the phone sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub path: String,
    pub address: String,
    pub name: String,
    pub kind: &'static str,
    /// Paired with this phone
    pub known: bool,
    pub trusted: bool,
    pub connected: bool,
    pub battery: Option<u32>,
    /// Music can go to it now
    pub sound: bool,
    /// And does
    pub playing: bool,
}

impl Device {
    /// Short, and safe anywhere: dev_ and the address.
    pub fn id(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or("")
    }
}

impl Book {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// The answer to `GetManagedObjects`.
    pub fn take_all(&mut self, all: &V) {
        self.clear();
        for thing in all.list() {
            if let [path, faces] = thing.list() {
                self.add(path.str(), faces);
            }
        }
    }

    /// `InterfacesAdded`
    pub fn add(&mut self, path: &str, faces: &V) {
        for face in faces.list() {
            let [name, props] = face.list() else { continue };
            if !FACES.contains(&name.str()) {
                continue;
            }
            if !self.things.contains_key(path) {
                if self.things.len() >= MOST {
                    return;
                }
                self.came += 1;
                self.order.insert(path.into(), self.came);
                self.things.insert(path.into(), HashMap::new());
            }
            self.set(path, name.str(), props);
        }
    }

    fn set(&mut self, path: &str, face: &str, props: &V) {
        let Some(thing) = self.things.get_mut(path) else {
            return;
        };
        let kept = thing.entry(face.into()).or_default();
        for p in props.list() {
            if let [name, V::Var(_, v)] = p.list() {
                if KEPT.contains(&name.str()) {
                    kept.insert(name.str().into(), (**v).clone());
                }
            }
        }
    }

    /// `InterfacesRemoved`
    pub fn remove(&mut self, path: &str, faces: &V) {
        if let Some(thing) = self.things.get_mut(path) {
            for f in faces.list() {
                thing.remove(f.str());
            }
            if thing.is_empty() {
                self.things.remove(path);
                self.order.remove(path);
            }
        }
    }

    /// `PropertiesChanged`
    pub fn change(&mut self, path: &str, face: &str, props: &V, gone: &V) {
        if !self.things.get(path).is_some_and(|t| t.contains_key(face)) {
            return;
        }
        self.set(path, face, props);
        if let Some(kept) = self.things.get_mut(path).and_then(|t| t.get_mut(face)) {
            for name in gone.list() {
                kept.remove(name.str());
            }
        }
    }

    fn get(&self, path: &str, face: &str, name: &str) -> Option<&V> {
        self.things.get(path)?.get(face)?.get(name)
    }

    pub fn adapter(&self) -> Option<String> {
        self.things
            .iter()
            .find(|(_, t)| t.contains_key(ADAPTER))
            .map(|(p, _)| p.clone())
    }

    /// Whether something about the phone's own Bluetooth is so.
    pub fn is(&self, adapter: &str, name: &str) -> bool {
        self.get(adapter, ADAPTER, name).is_some_and(V::is)
    }

    /// What others see this phone as.
    pub fn own_name(&self, adapter: &str) -> String {
        names::device(self.get(adapter, ADAPTER, "Alias").map_or("", V::str))
    }

    pub fn device(&self, path: &str) -> Option<Device> {
        self.things.get(path)?.get(DEVICE)?;
        let of = |name| self.get(path, DEVICE, name);
        let text = |name| of(name).map_or("", V::str);
        let yes = |name| of(name).is_some_and(V::is);
        // BlueZ makes an alias from the address when there is no name
        let name = if text("Name").is_empty() && !yes("Paired") {
            ""
        } else {
            text("Alias")
        };
        let mut sound = false;
        let mut playing = false;
        for t in self.things.values().filter_map(|t| t.get(TRANSPORT)) {
            if t.get("Device").map(V::str) == Some(path) {
                sound = true;
                playing |= t.get("State").map(V::str) == Some("active");
            }
        }
        Some(Device {
            path: path.into(),
            address: names::clean(text("Address"), 17),
            name: names::device(if name.is_empty() { text("Name") } else { name }),
            kind: names::kind(
                of("Class").map_or(0, V::u32),
                of("Appearance").map_or(0, V::u32),
                text("Icon"),
            ),
            known: yes("Paired"),
            trusted: yes("Trusted"),
            connected: yes("Connected"),
            battery: self
                .get(path, BATTERY, "Percentage")
                .map(|v| v.u32().min(100)),
            sound,
            playing,
        })
    }

    /// Every device that is paired or says its name, in the order they came.
    pub fn devices(&self) -> Vec<Device> {
        let mut all: Vec<(u64, Device)> = self
            .things
            .iter()
            .filter(|(_, t)| {
                t.get(DEVICE).is_some_and(|d| {
                    d.get("Paired").is_some_and(V::is)
                        || d.get("Name")
                            .is_some_and(|n| !names::clean(n.str(), 1).is_empty())
                })
            })
            .filter_map(|(p, _)| Some((*self.order.get(p)?, self.device(p)?)))
            .collect();
        all.sort_by_key(|(n, _)| *n);
        all.into_iter().map(|(_, d)| d).collect()
    }

    /// A device by its short name.
    pub fn find(&self, id: &str) -> Option<Device> {
        let path = self
            .things
            .iter()
            .find(|(p, t)| t.contains_key(DEVICE) && p.rsplit('/').next() == Some(id))?
            .0;
        self.device(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(t: &str) -> V {
        V::Str(t.into())
    }
    fn face(name: &str, props: &[(&str, V)]) -> V {
        let props = props
            .iter()
            .map(|(k, v)| V::List(vec![s(k), V::Var("?".into(), Box::new(v.clone()))]));
        V::List(vec![V::List(vec![s(name), V::List(props.collect())])])
    }

    #[test]
    fn it_keeps_up_and_stays_small() {
        let mut b = Book::default();
        b.add(
            "/org/bluez/hci0",
            &face(ADAPTER, &[("Powered", V::Bool(true))]),
        );
        let d = "/org/bluez/hci0/dev_1";
        b.add(
            d,
            &face(
                DEVICE,
                &[
                    ("Name", s("Buds\u{202e}")),
                    ("Alias", s("Buds\u{202e}")),
                    ("ManufacturerData", s("x")),
                ],
            ),
        );
        b.add(
            "/org/bluez/hci0/dev_2",
            &face(DEVICE, &[("Alias", s("00-00"))]),
        );
        assert_eq!(b.devices().len(), 1, "one without a name isn't shown");
        assert_eq!(b.find("dev_1").unwrap().name, "Buds");
        assert!(b.get(d, DEVICE, "ManufacturerData").is_none());
        let t = "/org/bluez/hci0/dev_1/fd0";
        b.add(
            t,
            &face(TRANSPORT, &[("Device", s(d)), ("State", s("idle"))]),
        );
        let changed =
            |k: &str, v: V| V::List(vec![V::List(vec![s(k), V::Var("?".into(), Box::new(v))])]);
        assert!(b.find("dev_1").is_some_and(|d| d.sound && !d.playing));
        b.change(
            t,
            TRANSPORT,
            &changed("State", s("active")),
            &V::List(vec![]),
        );
        assert!(b.find("dev_1").unwrap().playing);
        b.remove(t, &V::List(vec![s(TRANSPORT)]));
        assert!(!b.find("dev_1").unwrap().sound);
        for i in 0..2000 {
            b.add(
                &format!("/org/bluez/hci0/dev_x{i}"),
                &face(DEVICE, &[("Name", s("x"))]),
            );
        }
        assert!(b.things.len() <= MOST);
        b.change("/nowhere", DEVICE, &changed("Name", s("x")), &V::U32(0));
        assert!(b.find("nowhere").is_none());
    }
}
