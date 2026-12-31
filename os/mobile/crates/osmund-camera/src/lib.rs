//! OSmund's phone camera. The kernel hands over raw sensor frames; everything after that is here:
//! exposure, colour, JPEG, video and the live picture the camera app shows.

pub mod avi;
pub mod control;
pub mod cores;
pub mod develop;
pub mod exposure;
pub mod fit;
pub mod frame;
pub mod jpeg;
pub mod lens;
pub mod live;
pub mod media;
pub mod png;
pub mod raw;
pub mod serve;
pub mod settings;
pub mod source;
pub mod sys;
pub mod v4l2;
