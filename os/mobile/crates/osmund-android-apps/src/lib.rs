//! Android apps on the phone: reading, installing and keeping them, their permissions and their files.
//! What can be asked is in `os/mobile/docs/ANDROID-APPS-API.md`.

pub mod android;
pub mod apk;
pub mod bytes;
pub mod network;
pub mod permissions;
pub mod res;
pub mod serve_files;
pub mod service;
pub mod share;
pub mod sign;
pub mod zip;

/// Why something was not done: a word for the program, and a sentence for the person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub error: &'static str,
    pub message: String,
}

pub type Result<T> = std::result::Result<T, Problem>;

pub fn problem<T>(error: &'static str, message: impl Into<String>) -> Result<T> {
    Err(Problem {
        error,
        message: message.into(),
    })
}

pub(crate) fn bad(message: &str) -> Problem {
    Problem {
        error: "bad-apk",
        message: message.into(),
    }
}
