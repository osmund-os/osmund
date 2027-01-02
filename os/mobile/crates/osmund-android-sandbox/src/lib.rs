//! The container Android runs in on OSmund Mobile. See `os/mobile/docs/ANDROID-SANDBOX.md`.
//!
//! This is only the outer wall: namespaces, a separate user range, a private binder, a system call
//! filter and a control group. It does not contain Android, a window bridge or a network.

pub mod cgroup;
pub mod filter;
pub mod launch;
pub mod policy;
pub mod sys;
