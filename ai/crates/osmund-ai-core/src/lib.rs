//! obuntu-ai-core: the Rust side of the Obuntu AI threads contract
//! (ai/docs/AI-THREADS-API.md).
//!
//! Pure data + std only (no UI, no async runtime), so it can back both the
//! native `obuntu-ai-studio` front end and, later, Rust ports of backend
//! pieces that must keep printing exactly the same JSON.
//!
//! - [`model`]: threads, events, accounts, diffs (Serialize + Deserialize, tolerant).
//! - [`stream`]: the `obuntu-ai threads watch --jsonl` line reader.
//! - [`usage`]: `obuntu-ai-usage --json --paid` snapshot -> one chip per account.
//! - `cli` (feature `cli`): spawns the backend commands and maps failures to plain-English errors.
//! - `link` (feature `link`): the same contract over the network, for a paired phone
//!   (ai/docs/HUB-LINK.md).
//! - [`theme`]: the Obuntu palette (~/.config/obuntu/current/shell.json) and fonts.

#![cfg_attr(not(feature = "cli"), forbid(unsafe_code))]

#[cfg(feature = "cli")]
pub mod cli;
#[cfg(feature = "link")]
pub mod link;
pub mod model;
pub mod stream;
pub mod theme;
pub mod usage;

pub use model::*;
