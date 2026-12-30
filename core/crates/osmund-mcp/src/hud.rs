#![forbid(unsafe_code)]
//! Shared HUD overlay state machine & `hud.json` serializer matching
//! `core/ui/quickshell/overlays/ComputerOverlay.qml` 1:1 across Linux and Windows.

use crate::{CancelReason, MAX_TAKEOVER_GRACE_MS};
use osmund_core::{push_json_string, redact_pii_cow};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HudStatus {
    Idle,
    Active,
    Guide,
    Paused,
    Confirm,
    Done,
    Aborted,
}

impl HudStatus {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            HudStatus::Idle => "idle",
            HudStatus::Active => "active",
            HudStatus::Guide => "guide",
            HudStatus::Paused => "paused",
            HudStatus::Confirm => "confirm",
            HudStatus::Done => "done",
            HudStatus::Aborted => "aborted",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HudPausedReason {
    Takeover,
    User,
    Locked,
    NeedsForeground,
    Question,
    Handoff,
}

impl HudPausedReason {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            HudPausedReason::Takeover => "takeover",
            HudPausedReason::User => "user",
            HudPausedReason::Locked => "locked",
            HudPausedReason::NeedsForeground => "needs_foreground",
            HudPausedReason::Question => "question",
            HudPausedReason::Handoff => "handoff",
        }
    }
}

impl From<CancelReason> for HudPausedReason {
    #[inline]
    fn from(reason: CancelReason) -> Self {
        match reason {
            CancelReason::MouseMoved => HudPausedReason::Takeover,
            CancelReason::EscapeDoublePress | CancelReason::HudStopClicked => HudPausedReason::User,
            CancelReason::ScreenLocked => HudPausedReason::Locked,
        }
    }
}

/// Millisecond-precision pre-takeover grace countdown timer shared by Linux & Windows.
///
/// Fails safe if the monotonic clock rolls backwards (`now_ms < started_at_ms`), never
/// prematurely completing a countdown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TakeoverCountdown {
    started_at_ms: u64,
    duration_ms: u64,
    cancelled: Option<CancelReason>,
}

impl TakeoverCountdown {
    #[inline]
    pub fn start(now_ms: u64, duration_ms: u64) -> Self {
        Self {
            started_at_ms: now_ms,
            duration_ms: duration_ms.min(MAX_TAKEOVER_GRACE_MS),
            cancelled: None,
        }
    }

    #[inline]
    pub const fn duration_ms(&self) -> u64 {
        self.duration_ms
    }

    #[inline]
    pub const fn cancelled_reason(&self) -> Option<CancelReason> {
        self.cancelled
    }

    #[inline]
    pub fn cancel(&mut self, reason: CancelReason) {
        self.cancelled = Some(reason);
    }

    /// Remaining grace time in milliseconds. Returns `duration_ms` on clock rollback.
    #[inline]
    pub const fn remaining_ms(&self, now_ms: u64) -> u64 {
        if self.cancelled.is_some() {
            return self.duration_ms;
        }
        if now_ms < self.started_at_ms {
            return self.duration_ms;
        }
        let elapsed = now_ms - self.started_at_ms;
        self.duration_ms.saturating_sub(elapsed)
    }

    /// Returns `true` when the full grace countdown elapsed cleanly without cancellation.
    #[inline]
    pub const fn is_complete(&self, now_ms: u64) -> bool {
        self.cancelled.is_none() && now_ms >= self.started_at_ms && self.remaining_ms(now_ms) == 0
    }
}

/// Canonical `hud.json` payload consumed by `core/ui/quickshell/overlays/ComputerOverlay.qml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HudSnapshot {
    pub active: bool,
    pub capturing: bool,
    pub status: HudStatus,
    pub model: String,
    pub caption: String,
    pub step: u32,
    pub max_steps: u32,
    pub paused_reason: Option<HudPausedReason>,
    pub control: String,
    pub owner: String,
    pub owner_label: String,
    pub mouse_free: bool,
    pub pid: u32,
    pub ts: u64,
    pub grace_remaining_ms: u64,
    pub grace_total_ms: u64,
}

impl HudSnapshot {
    /// Clean idle state emitted when automation stops (`hud_clear_on_stop = true`).
    pub fn idle() -> Self {
        Self {
            active: false,
            capturing: false,
            status: HudStatus::Idle,
            model: String::new(),
            caption: String::new(),
            step: 0,
            max_steps: 0,
            paused_reason: None,
            control: String::new(),
            owner: "pilot".into(),
            owner_label: String::new(),
            mouse_free: false,
            pid: 0,
            ts: 0,
            grace_remaining_ms: 0,
            grace_total_ms: 0,
        }
    }

    /// Visible pre-takeover grace countdown banner shown before physical input begins.
    pub fn countdown(
        remaining_ms: u64,
        total_ms: u64,
        caption: impl Into<String>,
        owner_label: impl Into<String>,
        pid: u32,
        ts: u64,
    ) -> Self {
        Self {
            active: true,
            capturing: false,
            status: HudStatus::Paused,
            model: String::new(),
            caption: caption.into(),
            step: 0,
            max_steps: 0,
            paused_reason: Some(HudPausedReason::Takeover),
            control: "user".into(),
            owner: "mcp".into(),
            owner_label: owner_label.into(),
            mouse_free: false,
            pid,
            ts,
            grace_remaining_ms: remaining_ms,
            grace_total_ms: total_ms,
        }
    }

    /// Active driving HUD state.
    pub fn active(
        caption: impl Into<String>,
        owner_label: impl Into<String>,
        step: u32,
        max_steps: u32,
        pid: u32,
        ts: u64,
    ) -> Self {
        Self {
            active: true,
            capturing: false,
            status: HudStatus::Active,
            model: String::new(),
            caption: caption.into(),
            step,
            max_steps,
            paused_reason: None,
            control: "pilot".into(),
            owner: "mcp".into(),
            owner_label: owner_label.into(),
            mouse_free: false,
            pid,
            ts,
            grace_remaining_ms: 0,
            grace_total_ms: 0,
        }
    }

    /// Paused state (e.g. screen locked, user takeover, or handoff).
    pub fn paused(
        reason: HudPausedReason,
        caption: impl Into<String>,
        owner_label: impl Into<String>,
        pid: u32,
        ts: u64,
    ) -> Self {
        Self {
            active: true,
            capturing: false,
            status: HudStatus::Paused,
            model: String::new(),
            caption: caption.into(),
            step: 0,
            max_steps: 0,
            paused_reason: Some(reason),
            control: "user".into(),
            owner: "mcp".into(),
            owner_label: owner_label.into(),
            mouse_free: false,
            pid,
            ts,
            grace_remaining_ms: 0,
            grace_total_ms: 0,
        }
    }

    /// Aborted state after physical mouse-yank, `Esc Esc`, or HUD Stop click.
    pub fn aborted(
        reason: CancelReason,
        owner_label: impl Into<String>,
        pid: u32,
        ts: u64,
    ) -> Self {
        Self {
            active: false,
            capturing: false,
            status: HudStatus::Aborted,
            model: String::new(),
            caption: format!("Stopped ({reason:?})"),
            step: 0,
            max_steps: 0,
            paused_reason: Some(HudPausedReason::from(reason)),
            control: "user".into(),
            owner: "mcp".into(),
            owner_label: owner_label.into(),
            mouse_free: false,
            pid,
            ts,
            grace_remaining_ms: 0,
            grace_total_ms: 0,
        }
    }

    /// Serializes a PII-redacted `hud.json` string matching `ComputerOverlay.qml`.
    pub fn to_json(&self) -> String {
        let mut out = String::with_capacity(280);
        out.push_str(&format!(
            "{{\"active\":{},\"capturing\":{},\"status\":",
            self.active, self.capturing
        ));
        push_json_string(&mut out, self.status.as_str());
        out.push_str(",\"model\":");
        push_json_string(&mut out, &redact_pii_cow(&self.model));
        out.push_str(",\"caption\":");
        push_json_string(&mut out, &redact_pii_cow(&self.caption));
        out.push_str(&format!(
            ",\"step\":{},\"max_steps\":{},\"paused_reason\":",
            self.step, self.max_steps
        ));
        push_json_string(
            &mut out,
            self.paused_reason.map(HudPausedReason::as_str).unwrap_or(""),
        );
        out.push_str(",\"control\":");
        push_json_string(&mut out, &self.control);
        out.push_str(",\"owner\":");
        push_json_string(&mut out, &self.owner);
        out.push_str(",\"owner_label\":");
        push_json_string(&mut out, &redact_pii_cow(&self.owner_label));
        out.push_str(&format!(
            ",\"mouse_free\":{},\"pid\":{},\"ts\":{},\"grace_remaining_ms\":{},\"grace_total_ms\":{}}}",
            self.mouse_free, self.pid, self.ts, self.grace_remaining_ms, self.grace_total_ms
        ));
        out
    }
}

/// Origin channel that resolved a Computer Use safety confirmation prompt (first-responder wins).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ApprovalChannel {
    Desktop,
    Keyboard,
    MobileCompanion,
}

impl ApprovalChannel {
    #[inline(always)]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Desktop => "desktop",
            Self::Keyboard => "keyboard",
            Self::MobileCompanion => "phone",
        }
    }
}

/// Decision returned by desktop overlay, keyboard confirm flow, or OSmund Companion mobile app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ApprovalDecision {
    Approve,
    Deny,
    Abort,
}

impl ApprovalDecision {
    #[inline(always)]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Approve => "approve",
            Self::Deny => "deny",
            Self::Abort => "abort",
        }
    }
}

/// Canonical `confirm.resp.json` payload shared across Desktop HUD, keyboard confirmation, and
/// OSmund Companion mobile push approvals (first valid response for `nonce` wins).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteApprovalResponse {
    pub nonce: String,
    pub decision: ApprovalDecision,
    pub via: ApprovalChannel,
    pub device_name: Option<String>,
    pub ts: u64,
}

impl RemoteApprovalResponse {
    pub fn to_json(&self) -> String {
        let mut out = String::with_capacity(160);
        out.push_str("{\"nonce\":");
        push_json_string(&mut out, &self.nonce);
        out.push_str(",\"decision\":");
        push_json_string(&mut out, self.decision.as_str());
        out.push_str(&format!(",\"ts\":{},\"via\":", self.ts));
        push_json_string(&mut out, self.via.as_str());
        if let Some(dev) = &self.device_name {
            out.push_str(",\"device\":");
            push_json_string(&mut out, &redact_pii_cow(dev));
        }
        out.push('}');
        out
    }
}
