//! The viewer's picture settings and pixel sizes, independent of the native UI.

use crate::CaptureOptions;
pub use yonda_client::picture::{PictureControls, PicturePreset, PictureRate, PixelSize};

#[uniffi::remote(Record)]
pub struct PixelSize {
    pub width: u32,
    pub height: u32,
}

#[uniffi::remote(Enum)]
pub enum PicturePreset {
    Automatic,
    Fit,
    Full,
    Hd1080,
    Hd720,
}

#[uniffi::remote(Record)]
pub struct PictureRate {
    pub frames_per_second: u32,
    pub megabits: f64,
}

#[uniffi::remote(Record)]
pub struct PictureControls {
    pub frame_rates: Vec<u32>,
    pub min_megabits: f64,
    pub max_megabits: f64,
    pub default_rate: PictureRate,
}

#[uniffi::export]
pub fn picture_controls() -> PictureControls {
    yonda_client::picture::picture_controls()
}

#[uniffi::export]
pub fn normalized_picture_rate(rate: PictureRate) -> PictureRate {
    rate.normalized()
}

#[uniffi::export]
pub fn viewer_follows_room(preset: PicturePreset) -> bool {
    preset.follows_room()
}

#[uniffi::export]
pub fn viewer_capture_options(preset: PicturePreset, room: PixelSize, custom: PictureRate) -> CaptureOptions {
    preset.options(room, custom).into()
}

#[uniffi::export]
pub fn viewer_should_resize(preset: PicturePreset, requested: PixelSize, picture: PixelSize, room: PixelSize) -> bool {
    preset.should_resize(requested, picture, room)
}
