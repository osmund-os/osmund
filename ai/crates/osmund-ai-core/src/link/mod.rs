//! The threads contract over the network: what a paired phone and `osmund-hub-link`
//! on the desktop say to each other. ai/docs/HUB-LINK.md is the written version.
//!
//! - [`proto`]: requests, answers, permissions and limits. Shared by both sides.
//! - [`auth`]: signatures, pairing and frames. Shared by both sides.
//! - [`client`]: the phone's side. Blocking, std only.

pub mod auth;
pub mod client;
pub mod proto;

pub use client::{Client, PairLink, Pairer, Pairing, Watch, WatchItem};
pub use proto::*;
