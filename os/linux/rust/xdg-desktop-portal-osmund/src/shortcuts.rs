//! `org.freedesktop.impl.portal.GlobalShortcuts` (v1) + `hyprland_global_shortcuts_manager_v1` wire encoder.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use zbus::interface;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{ObjectPath, OwnedValue, Value};

use crate::screenshot::{RESPONSE_OTHER, RESPONSE_SUCCESS};
use crate::session::PortalSession;
use crate::wayland::WaylandBridge;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundShortcut {
    pub id: String,
    pub description: String,
    pub trigger_description: String,
}

#[derive(Debug, Default)]
pub struct ShortcutsState {
    sessions: HashMap<String, (String, Vec<BoundShortcut>)>, // session_handle -> (app_id, shortcuts)
}

impl ShortcutsState {
    pub fn create_session(&mut self, handle: String, app_id: String) {
        self.sessions.entry(handle).or_insert_with(|| (app_id, Vec::new()));
    }

    pub fn remove_session(&mut self, handle: &str) {
        self.sessions.remove(handle);
    }

    pub fn bind(&mut self, handle: &str, items: Vec<BoundShortcut>) -> Option<Vec<BoundShortcut>> {
        let entry = self.sessions.get_mut(handle)?;
        entry.1 = items.clone();
        Some(items)
    }

    pub fn list(&self, handle: &str) -> Option<Vec<BoundShortcut>> {
        self.sessions.get(handle).map(|(_, s)| s.clone())
    }
}

/// Encode a Wayland `hyprland_global_shortcuts_manager_v1::register_shortcut` (opcode 0) message.
///
/// Arguments: `shortcut: new_id, id: string, app_id: string, description: string, trigger_description: string`.
pub fn encode_wl_register_shortcut(
    mgr_obj_id: u32,
    new_shortcut_id: u32,
    id: &str,
    app_id: &str,
    description: &str,
    trigger_description: &str,
) -> Vec<u8> {
    let mut payload = Vec::new();
    payload.extend_from_slice(&new_shortcut_id.to_le_bytes());
    for s in [id, app_id, description, trigger_description] {
        let bytes = s.as_bytes();
        let len_with_nul = (bytes.len() + 1) as u32;
        payload.extend_from_slice(&len_with_nul.to_le_bytes());
        payload.extend_from_slice(bytes);
        payload.push(0);
        let pad = (4 - (payload.len() % 4)) % 4;
        payload.resize(payload.len() + pad, 0);
    }
    let total_size = (8 + payload.len()) as u32;
    let mut msg = Vec::with_capacity(total_size as usize);
    msg.extend_from_slice(&mgr_obj_id.to_le_bytes());
    msg.extend_from_slice(&(total_size << 16).to_le_bytes()); // opcode 0
    msg.extend_from_slice(&payload);
    msg
}

fn shortcuts_to_value(items: &[BoundShortcut]) -> Vec<(String, HashMap<String, OwnedValue>)> {
    items
        .iter()
        .map(|s| {
            let mut m = HashMap::new();
            if let Ok(v) = OwnedValue::try_from(Value::from(s.description.clone())) {
                m.insert("description".to_string(), v);
            }
            if !s.trigger_description.is_empty()
                && let Ok(v) = OwnedValue::try_from(Value::from(s.trigger_description.clone()))
            {
                m.insert("trigger_description".to_string(), v);
            }
            (s.id.clone(), m)
        })
        .collect()
}

pub struct GlobalShortcutsPortal {
    pub state: Arc<Mutex<ShortcutsState>>,
    wayland: Option<WaylandBridge>,
}

impl GlobalShortcutsPortal {
    pub fn new(wayland: Option<WaylandBridge>) -> Self {
        Self {
            state: Arc::new(Mutex::new(ShortcutsState::default())),
            wayland,
        }
    }
}

#[interface(name = "org.freedesktop.impl.portal.GlobalShortcuts")]
impl GlobalShortcutsPortal {
    #[zbus(property)]
    fn version(&self) -> u32 {
        1
    }

    async fn create_session(
        &self,
        #[zbus(object_server)] server: &zbus::ObjectServer,
        _handle: ObjectPath<'_>,
        session_handle: ObjectPath<'_>,
        app_id: &str,
        _options: HashMap<String, Value<'_>>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        let sh = session_handle.as_str().to_string();
        if let Ok(mut st) = self.state.lock() {
            st.create_session(sh.clone(), app_id.to_string());
        }
        let state_ref = Arc::clone(&self.state);
        let wl_ref = self.wayland.clone();
        let session = PortalSession::new(
            sh,
            Some(Arc::new(move |h: &str| {
                if let Ok(mut st) = state_ref.lock() {
                    st.remove_session(h);
                }
                if let Some(wl) = &wl_ref {
                    wl.unbind_session(h.to_string());
                }
            })),
        );
        let _ = server.at(session_handle, session).await;
        (RESPONSE_SUCCESS, HashMap::new())
    }

    async fn bind_shortcuts(
        &self,
        _handle: ObjectPath<'_>,
        session_handle: ObjectPath<'_>,
        shortcuts: Vec<(String, HashMap<String, Value<'_>>)>,
        _parent_window: &str,
        _options: HashMap<String, Value<'_>>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        let parsed: Vec<BoundShortcut> = shortcuts
            .into_iter()
            .map(|(id, opts)| {
                let description = opts
                    .get("description")
                    .and_then(|v| String::try_from(v.clone()).ok())
                    .unwrap_or_default();
                let trigger_description = opts
                    .get("preferred_trigger")
                    .and_then(|v| String::try_from(v.clone()).ok())
                    .unwrap_or_default();
                BoundShortcut {
                    id,
                    description,
                    trigger_description,
                }
            })
            .collect();

        let bound = self.state.lock().ok().and_then(|mut st| {
            let app_id = st.sessions.get(session_handle.as_str()).map(|(a, _)| a.clone())?;
            let items = st.bind(session_handle.as_str(), parsed)?;
            Some((app_id, items))
        });

        let Some((app_id, bound)) = bound else {
            return (RESPONSE_OTHER, HashMap::new());
        };

        if let Some(wl) = &self.wayland {
            wl.unbind_session(session_handle.as_str().to_string());
            for sc in &bound {
                wl.register_shortcut(
                    session_handle.as_str().to_string(),
                    app_id.clone(),
                    sc.id.clone(),
                    sc.description.clone(),
                    sc.trigger_description.clone(),
                );
            }
        }

        let mut res = HashMap::new();
        if let Ok(val) = OwnedValue::try_from(Value::from(shortcuts_to_value(&bound))) {
            res.insert("shortcuts".to_string(), val);
        }
        (RESPONSE_SUCCESS, res)
    }

    async fn list_shortcuts(
        &self,
        _handle: ObjectPath<'_>,
        session_handle: ObjectPath<'_>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        let list = self
            .state
            .lock()
            .ok()
            .and_then(|st| st.list(session_handle.as_str()));
        let Some(list) = list else {
            return (RESPONSE_OTHER, HashMap::new());
        };
        let mut res = HashMap::new();
        if let Ok(val) = OwnedValue::try_from(Value::from(shortcuts_to_value(&list))) {
            res.insert("shortcuts".to_string(), val);
        }
        (RESPONSE_SUCCESS, res)
    }

    #[zbus(signal)]
    pub async fn activated(
        emitter: &SignalEmitter<'_>,
        session_handle: ObjectPath<'_>,
        shortcut_id: &str,
        timestamp: u64,
        options: HashMap<String, OwnedValue>,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    pub async fn deactivated(
        emitter: &SignalEmitter<'_>,
        session_handle: ObjectPath<'_>,
        shortcut_id: &str,
        timestamp: u64,
        options: HashMap<String, OwnedValue>,
    ) -> zbus::Result<()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_bind_list_and_remove() {
        let mut st = ShortcutsState::default();
        st.create_session("/s/1".into(), "org.example.App".into());
        let bound = st
            .bind(
                "/s/1",
                vec![BoundShortcut {
                    id: "ptt".into(),
                    description: "Push to talk".into(),
                    trigger_description: "SUPER+M".into(),
                }],
            )
            .expect("bound");
        assert_eq!(bound.len(), 1);
        assert_eq!(st.list("/s/1").expect("list")[0].id, "ptt");
        st.remove_session("/s/1");
        assert!(st.list("/s/1").is_none());
    }

    #[test]
    fn encodes_aligned_wayland_register_shortcut_message() {
        let msg = encode_wl_register_shortcut(9, 10, "ptt", "app", "Push to talk", "SUPER+M");
        assert_eq!(msg.len() % 4, 0);
        let obj_id = u32::from_le_bytes(msg[0..4].try_into().unwrap());
        let size_op = u32::from_le_bytes(msg[4..8].try_into().unwrap());
        assert_eq!(obj_id, 9);
        assert_eq!(size_op & 0xFFFF, 0);
        assert_eq!((size_op >> 16) as usize, msg.len());
    }
}
