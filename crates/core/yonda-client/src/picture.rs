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
    Fit,
    Full,
    Hd1080,
    Hd720,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PictureRate {
    /// The most there may be. The host sends fewer when each would no longer be readable.
    pub frames_per_second: u32,
    /// Held to whatever the connection does; `None` is what the connection carries.
    pub megabits: Option<f64>,
}

const FRAME_RATES: [u32; 3] = [15, 30, 60];
const MIN_MEGABITS: f64 = 1.0;
const MAX_MEGABITS: f64 = 50.0;
const MEGABITS: [f64; 4] = [5.0, 10.0, 20.0, 40.0];
const DEFAULT_RATE: PictureRate = PictureRate {
    frames_per_second: 60,
    megabits: None,
};

/// Choices offered by a viewer. The CLI probe accepts explicit capture
/// options for measurements and is independent of these preferences.
pub struct PictureControls {
    pub frame_rates: Vec<u32>,
    /// The rates to offer beside leaving it to the connection.
    pub megabits: Vec<f64>,
    pub default_rate: PictureRate,
}

pub fn picture_controls() -> PictureControls {
    PictureControls {
        frame_rates: FRAME_RATES.to_vec(),
        megabits: MEGABITS.to_vec(),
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
            megabits: (self.megabits)
                .filter(|megabits| *megabits > 0.0)
                .map(|megabits| megabits.clamp(MIN_MEGABITS, MAX_MEGABITS)),
        }
    }
}

impl PicturePreset {
    pub fn follows_room(self) -> bool {
        self == Self::Fit
    }

    /// Seam (entry): the viewer supplies the available pixels and the rate it has saved.
    pub fn options(self, room: PixelSize, rate: PictureRate) -> CaptureOptions {
        let (max_width, max_height) = match self {
            Self::Fit => (Some(room.width), Some(room.height)),
            Self::Full => (None, None),
            Self::Hd1080 => (Some(1920), Some(1080)),
            Self::Hd720 => (Some(1280), Some(720)),
        };
        let rate = rate.normalized();
        CaptureOptions {
            max_width,
            max_height,
            frames_per_second: Some(rate.frames_per_second),
            bitrate: rate.megabits.map(|megabits| (megabits * 1_000_000.0) as u32),
        }
    }

    /// Whether the picture would come out at a noticeably different size in the new room.
    /// A room that only took the picture's shape, or grew where the picture is not what fills
    /// it, changes nothing; nor does more room than the host has a picture for.
    ///
    /// Seam (entry): the caller reports the last request, the actual picture and the new room.
    pub fn should_resize(self, requested: PixelSize, picture: PixelSize, room: PixelSize) -> bool {
        if !self.follows_room() || requested == PixelSize::default() || picture.width == 0 || picture.height == 0 {
            return false;
        }
        let fits = |room: u32, picture: u32| f64::from(room) / f64::from(picture);
        let scale = fits(room.width, picture.width).min(fits(room.height, picture.height));
        let limited = picture.width.abs_diff(requested.width) <= 2 || picture.height.abs_diff(requested.height) <= 2;
        // A change of exactly five percent is still within tolerance.
        scale < 0.95 || (scale > 1.05 && limited)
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
    fn the_rate_is_left_to_the_connection_unless_one_is_chosen() {
        let room = pixels(1440, 900);
        let mut rate = picture_controls().default_rate;
        assert_eq!(
            Fit.options(room, rate),
            CaptureOptions {
                max_width: Some(1440),
                max_height: Some(900),
                frames_per_second: Some(60),
                bitrate: None,
            }
        );
        // How large, how often and at what rate are chosen apart from each other.
        rate.frames_per_second = 30;
        assert_eq!(Fit.options(room, rate).bitrate, None);
        rate.megabits = Some(7.5);
        for (preset, width, height) in [
            (Fit, Some(1440), Some(900)),
            (Full, None, None),
            (Hd1080, Some(1920), Some(1080)),
            (Hd720, Some(1280), Some(720)),
        ] {
            let options = preset.options(room, rate);
            assert_eq!((options.max_width, options.max_height), (width, height));
            assert_eq!(options.frames_per_second, Some(30));
            assert_eq!(options.bitrate, Some(7_500_000));
        }
    }

    #[test]
    fn what_is_saved_and_cannot_be_used_is_the_default() {
        let controls = picture_controls();
        assert_eq!(controls.frame_rates, [15, 30, 60]);
        for (value, expected) in [
            (None, None),
            (Some(0.0), None),
            (Some(-1.0), None),
            (Some(f64::NAN), None),
            (Some(0.5), Some(1.0)),
            (Some(99.0), Some(50.0)),
        ] {
            let rate = PictureRate {
                frames_per_second: 24,
                megabits: value,
            }
            .normalized();
            assert_eq!(rate.frames_per_second, 60);
            assert_eq!(rate.megabits, expected);
        }
        for frames_per_second in controls.frame_rates {
            for megabits in &controls.megabits {
                let rate = PictureRate {
                    frames_per_second,
                    megabits: Some(*megabits),
                };
                assert_eq!(rate.normalized(), rate);
            }
        }
    }

    #[test]
    fn a_picture_is_asked_for_again_when_it_would_come_out_another_size() {
        let requested = pixels(2360, 1416);
        // A screen of 16:9, as wide as the room.
        let picture = pixels(2360, 1326);
        assert!(!Fit.should_resize(PixelSize::default(), picture, requested));
        assert!(
            !Fit.should_resize(requested, picture, pixels(2360, 1328)),
            "the room took its shape"
        );
        assert!(
            !Fit.should_resize(requested, picture, pixels(2360, 2000)),
            "room above and below"
        );
        assert!(
            !Fit.should_resize(requested, picture, pixels(2478, 1393)),
            "five percent"
        );
        assert!(Fit.should_resize(requested, picture, pixels(2600, 1500)));
        assert!(Fit.should_resize(requested, picture, pixels(2000, 1416)));
        assert!(Fit.should_resize(requested, picture, pixels(2360, 1200)));
        // The host sent all it has: more room does not make it more.
        let small = pixels(640, 480);
        assert!(!Fit.should_resize(requested, small, pixels(2800, 1700)));
        assert!(!Fit.should_resize(requested, small, pixels(1000, 800)));
        assert!(Fit.should_resize(requested, small, pixels(600, 440)));
        for fixed in [Full, Hd1080, Hd720] {
            assert!(!fixed.should_resize(requested, picture, pixels(1000, 800)));
        }
    }
}
