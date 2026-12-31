//! OSmund's phone camera. The kernel hands over raw sensor frames; everything after that is here:
//! exposure, colour, JPEG, video and the live picture the camera app shows.

pub mod avi;
pub mod develop;
pub mod exposure;
pub mod jpeg;
pub mod lens;
pub mod raw;
pub mod serve;
pub mod source;
pub mod v4l2;
