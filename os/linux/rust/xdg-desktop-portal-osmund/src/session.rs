//! `org.freedesktop.impl.portal.Session` object shared by ScreenCast and GlobalShortcuts.

use std::collections::HashMap;
use std::sync::Arc;

use tokio::sync::Mutex;
use zbus::interface;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::OwnedValue;

pub type CloseHook = Arc<dyn Fn(&str) + Send + Sync>;

pub struct PortalSession {
    pub handle: String,
    closed: Arc<Mutex<bool>>,
    on_close: Option<CloseHook>,
}

impl PortalSession {
    pub fn new(handle: String, on_close: Option<CloseHook>) -> Self {
        Self {
            handle,
            closed: Arc::new(Mutex::new(false)),
            on_close,
        }
    }
}

#[interface(name = "org.freedesktop.impl.portal.Session")]
impl PortalSession {
    #[zbus(property)]
    fn version(&self) -> u32 {
        1
    }

    async fn close(&self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) {
        let mut closed = self.closed.lock().await;
        if *closed {
            return;
        }
        *closed = true;
        drop(closed);
        if let Some(hook) = &self.on_close {
            hook(&self.handle);
        }
        let _ = Self::closed(&emitter, HashMap::new()).await;
    }

    #[zbus(signal)]
    async fn closed(
        emitter: &SignalEmitter<'_>,
        details: HashMap<String, OwnedValue>,
    ) -> zbus::Result<()>;
}
