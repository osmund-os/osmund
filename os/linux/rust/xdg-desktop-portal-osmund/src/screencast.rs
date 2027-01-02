//! `org.freedesktop.impl.portal.ScreenCast` (v4) delegating source selection to `obuntu-share-picker`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use tokio::process::Command;
use zbus::interface;
use zbus::zvariant::{ObjectPath, OwnedValue, Value};

use crate::picker::{format_window_sharing_list, parse_picker_output, parse_target_spec, ShareTarget};
use crate::screenshot::{RESPONSE_CANCELLED, RESPONSE_OTHER, RESPONSE_SUCCESS};
use crate::session::PortalSession;

#[derive(Debug, Clone)]
pub struct CastSession {
    pub app_id: String,
    pub source_types: u32,
    pub cursor_mode: u32,
    pub persist_mode: u32,
    pub restore_token: Option<String>,
    pub selected: Option<ShareTarget>,
}

#[derive(Debug, Default)]
pub struct ScreenCastState {
    sessions: HashMap<String, CastSession>,
    restore_tokens: HashMap<String, ShareTarget>,
    next_node_id: u32,
}

impl ScreenCastState {
    pub fn create_session(&mut self, handle: String, app_id: String) {
        self.sessions.insert(
            handle,
            CastSession {
                app_id,
                source_types: 1,
                cursor_mode: 1,
                persist_mode: 0,
                restore_token: None,
                selected: None,
            },
        );
    }

    pub fn remove_session(&mut self, handle: &str) {
        self.sessions.remove(handle);
    }

    pub fn select_sources(
        &mut self,
        handle: &str,
        source_types: u32,
        cursor_mode: u32,
        persist_mode: u32,
        restore_token: Option<String>,
    ) -> bool {
        let Some(sess) = self.sessions.get_mut(handle) else {
            return false;
        };
        sess.source_types = source_types;
        sess.cursor_mode = cursor_mode;
        sess.persist_mode = persist_mode;
        sess.restore_token = restore_token;
        true
    }

    pub fn allocate_stream(&mut self, handle: &str, target: ShareTarget, allow_restore: bool) -> Option<(u32, Option<String>)> {
        let sess = self.sessions.get_mut(handle)?;
        sess.selected = Some(target.clone());
        self.next_node_id = self.next_node_id.wrapping_add(1).max(1);
        let node_id = self.next_node_id;
        let token = if allow_restore && sess.persist_mode > 0 {
            let tok = format!("osmund:{node_id}:{}", target.token_string());
            self.restore_tokens.insert(tok.clone(), target);
            Some(tok)
        } else {
            None
        };
        Some((node_id, token))
    }

    pub fn lookup_restore_token(&self, token: &str) -> Option<ShareTarget> {
        if let Some(t) = self.restore_tokens.get(token) {
            return Some(t.clone());
        }
        // Accept stateless tokens formatted as `osmund:<id>:<spec>` across restarts
        let rest = token.strip_prefix("osmund:")?;
        let (_, spec) = rest.split_once(':')?;
        parse_target_spec(spec)
    }
}

pub struct ScreenCastPortal {
    pub state: Arc<Mutex<ScreenCastState>>,
}

impl ScreenCastPortal {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(ScreenCastState::default())),
        }
    }
}

async fn query_window_list() -> String {
    // Prefer `osmund-wm ctl clients -j` when available, falling back to `hyprctl clients -j`
    if let Ok(out) = Command::new("osmund-wm").args(["ctl", "clients", "-j"]).output().await
        && out.status.success()
    {
        return format_window_sharing_list(&String::from_utf8_lossy(&out.stdout));
    }
    if let Ok(out) = Command::new("hyprctl").args(["clients", "-j"]).output().await
        && out.status.success()
    {
        return format_window_sharing_list(&String::from_utf8_lossy(&out.stdout));
    }
    String::new()
}

#[interface(name = "org.freedesktop.impl.portal.ScreenCast")]
impl ScreenCastPortal {
    #[zbus(property)]
    fn available_source_types(&self) -> u32 {
        // 1 = MONITOR, 2 = WINDOW
        3
    }

    #[zbus(property)]
    fn available_cursor_modes(&self) -> u32 {
        // 1 = HIDDEN, 2 = EMBEDDED
        3
    }

    #[zbus(property)]
    fn version(&self) -> u32 {
        4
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
        let session = PortalSession::new(
            sh,
            Some(Arc::new(move |h: &str| {
                if let Ok(mut st) = state_ref.lock() {
                    st.remove_session(h);
                }
            })),
        );
        let _ = server.at(session_handle, session).await;
        (RESPONSE_SUCCESS, HashMap::new())
    }

    async fn select_sources(
        &self,
        _handle: ObjectPath<'_>,
        session_handle: ObjectPath<'_>,
        _app_id: &str,
        options: HashMap<String, Value<'_>>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        let source_types = options
            .get("types")
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(1);
        let cursor_mode = options
            .get("cursor_mode")
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(1);
        let persist_mode = options
            .get("persist_mode")
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(0);
        let restore_token = options
            .get("restore_token")
            .and_then(|v| String::try_from(v.clone()).ok());

        let ok = self
            .state
            .lock()
            .map(|mut st| {
                st.select_sources(
                    session_handle.as_str(),
                    source_types,
                    cursor_mode,
                    persist_mode,
                    restore_token,
                )
            })
            .unwrap_or(false);

        if ok {
            (RESPONSE_SUCCESS, HashMap::new())
        } else {
            (RESPONSE_OTHER, HashMap::new())
        }
    }

    async fn start(
        &self,
        _handle: ObjectPath<'_>,
        session_handle: ObjectPath<'_>,
        app_id: &str,
        _parent_window: &str,
        _options: HashMap<String, Value<'_>>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        let (restored, stored_app_id) = self
            .state
            .lock()
            .ok()
            .map(|st| {
                let Some(sess) = st.sessions.get(session_handle.as_str()) else {
                    return (None, String::new());
                };
                let target = sess
                    .restore_token
                    .as_deref()
                    .and_then(|tok| st.lookup_restore_token(tok));
                (target, sess.app_id.clone())
            })
            .unwrap_or((None, String::new()));

        let effective_app = if !app_id.is_empty() {
            app_id
        } else {
            stored_app_id.as_str()
        };

        let (target, allow_restore) = if let Some(t) = restored {
            (t, true)
        } else {
            let win_list = query_window_list().await;
            let picker_bin = std::env::var("OSMUND_SHARE_PICKER")
                .unwrap_or_else(|_| "/usr/local/bin/obuntu-share-picker".to_string());
            let mut cmd = Command::new(&picker_bin);
            cmd.env("XDPH_WINDOW_SHARING_LIST", win_list);
            if !effective_app.is_empty() {
                cmd.env("OSMUND_SHARE_APP_ID", effective_app);
            }
            let Ok(out) = cmd.output().await else {
                return (RESPONSE_OTHER, HashMap::new());
            };
            if !out.status.success() {
                return (RESPONSE_CANCELLED, HashMap::new());
            }
            let Some(picked) = parse_picker_output(&String::from_utf8_lossy(&out.stdout)) else {
                return (RESPONSE_CANCELLED, HashMap::new());
            };
            (picked.target, picked.allow_restore)
        };

        let source_type = target.portal_source_type();
        let alloc = self
            .state
            .lock()
            .ok()
            .and_then(|mut st| st.allocate_stream(session_handle.as_str(), target, allow_restore));
        let Some((node_id, token)) = alloc else {
            return (RESPONSE_OTHER, HashMap::new());
        };

        let mut props: HashMap<String, OwnedValue> = HashMap::new();
        if let Ok(v) = OwnedValue::try_from(Value::from(source_type)) {
            props.insert("source_type".to_string(), v);
        }
        let streams: Vec<(u32, HashMap<String, OwnedValue>)> = vec![(node_id, props)];

        let mut res = HashMap::new();
        if let Ok(v) = OwnedValue::try_from(Value::from(streams)) {
            res.insert("streams".to_string(), v);
        }
        if let Some(tok) = token
            && let Ok(v) = OwnedValue::try_from(Value::from(tok))
        {
            res.insert("restore_token".to_string(), v);
        }
        (RESPONSE_SUCCESS, res)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screencast_session_and_restore_token_roundtrip() {
        let mut st = ScreenCastState::default();
        st.create_session("/s/cast".into(), "org.mozilla.firefox".into());
        assert!(st.select_sources("/s/cast", 3, 2, 2, None));
        let (node_id, tok) = st
            .allocate_stream(
                "/s/cast",
                ShareTarget::Screen { output: "eDP-1".into() },
                true,
            )
            .expect("allocated");
        assert!(node_id >= 1);
        let tok = tok.expect("restore token");
        assert_eq!(
            st.lookup_restore_token(&tok),
            Some(ShareTarget::Screen { output: "eDP-1".into() })
        );
    }
}
