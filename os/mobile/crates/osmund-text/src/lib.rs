#![forbid(unsafe_code)]
//! What a piece of text is, and what can be done with it.
//!
//! [`find`] looks for web addresses, phone numbers, email addresses, postal addresses, times, codes and
//! sums. It knows the UK's ways of writing them first. [`acts`] turns what was found into things to offer,
//! and [`choices`] keeps which map and mail service the owner picked. Nothing here uses the network, and
//! nothing here opens, calls or sends anything: it only says what could be done.

pub mod acts;
pub mod address;
pub mod choices;
pub mod codes;
pub mod find;
pub mod phone;
pub mod sums;
pub mod tokens;
pub mod web;
pub mod when;

/// The longest text that is looked at.
pub const MOST: usize = 20_000;
