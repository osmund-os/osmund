//! Runs a phone maker's own hardware services (HALs) in a closed box, with a bridge for each kind.
//! See `os/mobile/docs/ANDROID-DRIVERS.md`.

pub mod binder;
pub mod boxed;
pub mod manager;
pub mod parcel;
pub mod power;
pub mod profile;
pub mod props;

pub type Result<T> = std::result::Result<T, String>;

/// Says what could not be done, with the reason.
pub fn doing<T, E: std::fmt::Display>(
    what: impl std::fmt::Display,
    r: std::result::Result<T, E>,
) -> Result<T> {
    r.map_err(|e| format!("{what}: {e}"))
}
