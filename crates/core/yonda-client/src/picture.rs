//! What to request from a window stream. Devices report whole pixels after
//! applying their own display scale and decide when a resize has settled.

use yonda_protocol::attach::CaptureOptions;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PixelSize {
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PicturePreset {
    Automatic,
    Fit,
    Full,
    Hd1080,
    Hd720,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PictureRate {
    pub frames_per_second: u32,
    pub megabits: f64,
}

const FRAME_RATES: [u32; 3] = [15, 30, 60];
const MIN_MEGABITS: f64 = 1.0;
const MAX_MEGABITS: f64 = 50.0;
const DEFAULT_RATE: PictureRate = PictureRate {
    frames_per_second: 30,
    megabits: 10.0,
};

/// Choices offered by a viewer. The CLI probe accepts explicit capture
/// options for measurements and is independent of these preferences.
pub struct PictureControls {
    pub frame_rates: Vec<u32>,
    pub min_megabits: f64,
    pub max_megabits: f64,
    pub default_rate: PictureRate,
}

pub fn picture_controls() -> PictureControls {
    PictureControls {
        frame_rates: FRAME_RATES.to_vec(),
        min_megabits: MIN_MEGABITS,
        max_megabits: MAX_MEGABITS,
        default_rate: DEFAULT_RATE,
    }
}

impl PictureRate {
    /// Missing or unusable values fall back to the viewer defaults.
    pub fn normalized(self) -> Self {
        Self {
            frames_per_second: if FRAME_RATES.contains(&self.frames_per_second) {
                self.frames_per_second
            } else {
                DEFAULT_RATE.frames_per_second
            },
            megabits: if self.megabits > 0.0 {
                self.megabits.clamp(MIN_MEGABITS, MAX_MEGABITS)
            } else {
                DEFAULT_RATE.megabits
            },
        }
    }
}

impl PicturePreset {
    pub fn follows_room(self) -> bool {
        matches!(self, Self::Automatic | Self::Fit)
    }

    /// Seam (entry): the viewer supplies the available pixels and its saved custom rate.
    pub fn options(self, room: PixelSize, custom: PictureRate) -> CaptureOptions {
        let (max_width, max_height) = match self {
            Self::Automatic | Self::Fit => (Some(room.width), Some(room.height)),
            Self::Full => (None, None),
            Self::Hd1080 => (Some(1920), Some(1080)),
            Self::Hd720 => (Some(1280), Some(720)),
        };
        let (fps, bitrate) = if self == Self::Automatic {
            (DEFAULT_RATE.frames_per_second, None)
        } else {
            let rate = custom.normalized();
            (rate.frames_per_second, Some((rate.megabits * 1_000_000.0) as u32))
        };
        CaptureOptions {
            max_width,
            max_height,
            frames_per_second: Some(fps),
            bitrate,
        }
    }

    /// Avoid asking for a larger picture when the host already sent all it has.
    ///
    /// Seam (entry): the caller reports the last request, the actual picture and the new room.
    pub fn should_resize(self, requested: PixelSize, picture: PixelSize, room: PixelSize) -> bool {
        if !self.follows_room() || requested == PixelSize::default() {
            return false;
        }
        // A change of exactly five percent is still within tolerance.
        let changed = |old: u32, new: u32| u64::from(old.abs_diff(new)) * 20 > u64::from(old);
        let changed = changed(requested.width, room.width) || changed(requested.height, room.height);
        let limited = picture.width.abs_diff(requested.width) <= 2 || picture.height.abs_diff(requested.height) <= 2;
        let too_big = picture.width.saturating_sub(room.width) > 2 || picture.height.saturating_sub(room.height) > 2;
        changed && (limited || too_big)
    }
}

#[cfg(test)]
mod tests {
    use super::PicturePreset::*;
    use super::*;

    fn pixels(width: u32, height: u32) -> PixelSize {
        PixelSize { width, height }
    }

    #[test]
    fn automatic_leaves_bitrate_to_the_host_and_ignores_the_custom_rate() {
        let room = pixels(1440, 900);
        let rate = PictureRate {
            frames_per_second: 60,
            megabits: 7.5,
        };
        assert_eq!(
            Automatic.options(room, rate),
            CaptureOptions {
                max_width: Some(1440),
                max_height: Some(900),
                frames_per_second: Some(30),
                bitrate: None,
            }
        );
        for (preset, width, height) in [
            (Fit, Some(1440), Some(900)),
            (Full, None, None),
            (Hd1080, Some(1920), Some(1080)),
            (Hd720, Some(1280), Some(720)),
        ] {
            let options = preset.options(room, rate);
            assert_eq!((options.max_width, options.max_height), (width, height));
            assert_eq!(options.frames_per_second, Some(60));
            assert_eq!(options.bitrate, Some(7_500_000));
        }
    }

    #[test]
    fn the_controls_and_storage_use_the_same_rate_limits() {
        let controls = picture_controls();
        assert_eq!(controls.frame_rates, [15, 30, 60]);
        assert_eq!(
            controls.default_rate,
            PictureRate {
                frames_per_second: 30,
                megabits: 10.0
            }
        );
        for (value, expected) in [(0.0, 10.0), (-1.0, 10.0), (f64::NAN, 10.0), (0.5, 1.0), (99.0, 50.0)] {
            let rate = PictureRate {
                frames_per_second: 24,
                megabits: value,
            }
            .normalized();
            assert_eq!(rate.frames_per_second, 30);
            assert_eq!(rate.megabits, expected);
        }
        for fps in controls.frame_rates {
            let rate = PictureRate {
                frames_per_second: fps,
                megabits: 5.0,
            };
            assert_eq!(rate.normalized(), rate);
        }
    }

    #[test]
    fn only_the_room_following_presets_resize_after_a_significant_change() {
        let requested = pixels(1000, 800);
        let larger = pixels(1200, 900);
        for preset in [Automatic, Fit] {
            assert!(!preset.should_resize(PixelSize::default(), requested, larger));
            assert!(!preset.should_resize(requested, requested, pixels(1050, 840)));
            assert!(preset.should_resize(requested, pixels(998, 600), pixels(1051, 800)));
            assert!(preset.should_resize(requested, pixels(700, 802), pixels(1000, 841)));
            assert!(!preset.should_resize(requested, pixels(997, 797), larger));
            let small = pixels(640, 480);
            assert!(!preset.should_resize(requested, small, pixels(638, 478)));
            assert!(preset.should_resize(requested, small, pixels(637, 480)));
            assert!(preset.should_resize(requested, small, pixels(640, 477)));
        }
        for preset in [Full, Hd1080, Hd720] {
            assert!(!preset.should_resize(requested, requested, larger));
        }
    }
}
