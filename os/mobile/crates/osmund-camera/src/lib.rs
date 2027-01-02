//! OSmund's phone camera. The kernel hands over raw sensor frames; everything after that is here:
//! exposure, colour, JPEG, video and the live picture the camera app shows.

pub mod avi;
pub mod computational;
pub mod control;
pub mod cores;
pub mod develop;
pub mod dng;
pub mod exposure;
pub mod film;
pub mod fine;
pub mod fit;
pub mod frame;
pub mod jpeg;
pub mod lens;
pub mod level;
pub mod live;
pub mod media;
pub mod panorama;
pub mod png;
pub mod raw;
pub mod scan;
pub mod serve;
pub mod settings;
pub mod shots;
pub mod source;
pub mod sys;
pub mod torch;
pub mod v4l2;
pub mod wish;
