//! What a client that lost frames is sent on its way with.
//!
//! A frame builds on the frames before it, so one that is lost takes those after it with
//! it, until the client is sent something it can go on from. What that is can be chosen,
//! like the strategies for pacing and transport, because none is best on every path and
//! which is better is for records of real streams to say.

use std::time::Instant;

use yonda_protocol::strategy::{Choice, Layer, Parameter, Strategy, chosen};

/// What a host does about loss.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Repair {
    /// Whether a loss is answered with a frame built only on frames the client said it
    /// decoded, where the encoder can make one and the client says what it decodes. A
    /// keyframe, a picture that builds on nothing, answers it where not.
    pub mends: bool,
    /// The most spare pieces a frame is sent with, as a share of its own. None at 0.
    pub spare: f64,
}

/// The repair strategy used when none is chosen.
pub const DEFAULT: &str = "keyframe";

/// The repair strategies there are, each saying what it does, when to choose it and where
/// it comes from.
pub fn strategies() -> Vec<Strategy> {
    vec![
        Strategy {
            name: DEFAULT.to_string(),
            layer: Layer::Repair,
            summary: "After a loss, sends a keyframe: a picture that builds on nothing.".to_string(),
            description: "The default, and what every client and every encoder can do. A keyframe is many times the \
                          size of another frame, so on a path that loses a few datagrams in a hundred keyframes have \
                          been seen to take a quarter to nearly half of all bytes, and one in seven to ten of them to \
                          be lost itself, which costs another round trip with the picture standing still. At a low \
                          rate one keyframe is most of a second's bits."
                .to_string(),
            source: "This project; what H.264 calls an IDR picture.".to_string(),
            default: true,
            experimental: false,
            parameters: vec![spare()],
        },
        Strategy {
            name: "ltr".to_string(),
            layer: Layer::Repair,
            summary: "After a loss, sends one frame built only on frames the client said it decoded.".to_string(),
            description: "The encoder keeps frames for long (long-term references), is told which of them the client \
                          decoded, and after a loss builds one frame on such a frame. That frame is the size of any \
                          other, so it is lost again far less often than a keyframe and takes none of the picture's \
                          bits. The wait is the same: the client has to say it lost something, and that takes a round \
                          trip. Needs an encoder that can do it (the Mac's can) and a client that says what it \
                          decoded; with either missing, and until the client has decoded something since the last \
                          keyframe, a loss is answered with a keyframe. The encoder keeps frames from the start of a \
                          stream when this is chosen before it; chosen for a stream that runs, it begins with a \
                          keyframe, and on a path that keyframes no longer cross whole nothing can be mended until \
                          one does, which is what a phone's hotspot losing half its packets did to it. Asked three \
                          times in a row without a frame that mends coming of it, a keyframe is asked for instead."
                .to_string(),
            source: "Long-term reference frames of H.264 (ITU-T H.264, 8.2.5), as VideoToolbox's low-latency encoder \
                     offers them; the reference picture selection of RFC 4585 is the same idea."
                .to_string(),
            default: false,
            experimental: true,
            parameters: vec![spare()],
        },
    ]
}

fn spare() -> Parameter {
    Parameter {
        name: "spare".to_string(),
        description: "The most spare pieces a frame may be sent with, as a share of its own pieces. Any spare stands \
                      in for any piece that is lost, so a frame arrives whole without a round trip. How many are \
                      sent goes by what the path loses: none where nothing is lost. They come out of the bits the \
                      picture has. A client from before spares passes them over. (Reed and Solomon's code; \
                      crates/core/yonda-protocol/src/spare.rs.)"
            .to_string(),
        unit: "of a frame".to_string(),
        default: 0.0,
        least: 0.0,
        most: 1.0,
    }
}

/// The repair `choice` names, or the default one for `None`. An error says why not.
pub fn repair(choice: Option<&Choice>) -> Result<Repair, String> {
    let default = Choice::parse(DEFAULT).expect("a name");
    let strategies = strategies();
    let (strategy, settings) = chosen(&strategies, choice.unwrap_or(&default))?;
    Ok(Repair {
        mends: strategy.name == "ltr",
        spare: settings["spare"],
    })
}

/// How many spare pieces the frames of a stream are sent with, from what its path loses.
pub struct Spares {
    most: f64,
    /// The share of packets the path loses, lately.
    loss: f64,
    /// How many times that is reckoned with. A path that loses packets in runs takes more
    /// than one that loses as many here and there, which shows in frames that did not
    /// arrive whole for all their spares.
    caution: f64,
    /// When the path was last asked, and what it had lost and sent by then.
    asked: Option<(Instant, u64, u64)>,
    /// The share of what is sent that is not spare, lately.
    left: f64,
}

/// One frame in this many may still not arrive whole. Fewer would take more spares than the
/// round trip saved is worth.
const FAILING: f64 = 1.0 / 300.0;
/// Too few packets to go by.
const TELLING: u64 = 40;

impl Spares {
    pub fn new(most: f64) -> Self {
        Spares {
            most,
            loss: 0.0,
            caution: 1.0,
            asked: None,
            left: 1.0,
        }
    }

    /// What the path has lost and sent, in packets, since it began.
    pub fn path(&mut self, lost: u64, sent: u64, now: Instant) {
        let Some((_, lost_before, sent_before)) = self.asked else {
            self.asked = Some((now, lost, sent));
            return;
        };
        // Less than before is another path, of which nothing is known yet.
        let (Some(newly_lost), Some(newly_sent)) = (lost.checked_sub(lost_before), sent.checked_sub(sent_before))
        else {
            self.asked = Some((now, lost, sent));
            return;
        };
        if newly_sent < TELLING {
            return;
        }
        // The last few hundred packets count for most.
        let weight = (newly_sent as f64 / 400.0).min(1.0);
        let share = (newly_lost as f64 / newly_sent as f64).min(1.0);
        self.loss += (share - self.loss) * weight;
        self.caution = 1.0 + (self.caution - 1.0) * (1.0 - weight * 0.05);
        self.asked = Some((now, lost, sent));
    }

    /// A frame did not arrive whole, though some of it did.
    pub fn failed(&mut self) {
        self.caution = (self.caution * 1.2).min(4.0);
    }

    /// How many spares a frame of so many pieces is sent with: the fewest that leave it
    /// whole all but once in a long while, if what is lost is lost by chance.
    pub fn for_pieces(&self, pieces: usize) -> usize {
        let loss = (self.loss * self.caution).min(0.5);
        let most = (pieces as f64 * self.most).ceil() as usize;
        if loss < 0.001 {
            return 0;
        }
        (0..most)
            .find(|&spares| more_lost_than(spares, pieces + spares, loss) <= FAILING)
            .unwrap_or(most)
    }

    /// A frame was sent with this many.
    pub fn went(&mut self, pieces: usize, spares: usize) {
        let left = pieces as f64 / (pieces + spares).max(1) as f64;
        self.left += (left - self.left) * 0.1;
    }

    /// The share of the bits to be sent that is there for the picture.
    pub fn left(&self) -> f64 {
        self.left
    }
}

/// How likely it is that more than `spares` of `sent` are lost, at `loss` each.
fn more_lost_than(spares: usize, sent: usize, loss: f64) -> f64 {
    let mut exactly = (1.0 - loss).powi(sent as i32);
    let mut so_far = exactly;
    for lost in 1..=spares {
        exactly *= (sent + 1 - lost) as f64 / lost as f64 * loss / (1.0 - loss);
        so_far += exactly;
    }
    (1.0 - so_far).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repair_is_chosen_by_name_and_the_default_needs_no_choosing() {
        let of = |text: &str| repair(Some(&Choice::parse(text).unwrap()));
        let plain = Repair {
            mends: false,
            spare: 0.0,
        };
        assert_eq!(repair(None), Ok(plain));
        assert_eq!(of("keyframe"), Ok(plain));
        assert_eq!(
            of("ltr"),
            Ok(Repair {
                mends: true,
                spare: 0.0
            })
        );
        assert_eq!(
            of("ltr:spare=0.5"),
            Ok(Repair {
                mends: true,
                spare: 0.5
            })
        );
        assert!(of("ltr:spare=2").is_err());
        assert!(repair(Some(&Choice::parse("fec").unwrap())).is_err());
        assert!(repair(Some(&Choice::parse("ltr:often=2").unwrap())).is_err());
        let strategies = strategies();
        assert_eq!(strategies.iter().filter(|strategy| strategy.default).count(), 1);
        assert!(strategies.iter().all(|strategy| strategy.layer == Layer::Repair));
        assert!(
            strategies
                .iter()
                .any(|strategy| strategy.default && strategy.name == DEFAULT)
        );
    }

    #[test]
    fn spares_go_by_what_the_path_loses() {
        let now = Instant::now();
        let mut spares = Spares::new(0.5);
        spares.path(0, 0, now);
        spares.path(0, 1000, now);
        assert_eq!(spares.for_pieces(20), 0, "nothing is lost, so nothing is spent on it");

        spares.path(35, 2000, now);
        let at_first = spares.for_pieces(20);
        assert!((3..=5).contains(&at_first), "{at_first}");
        assert_eq!(
            spares.for_pieces(1),
            1,
            "no more than the share allowed, but one of one"
        );
        assert!(
            spares.for_pieces(200) < 200 * at_first / 20,
            "a large frame takes a smaller share"
        );

        // Frames that fail for all their spares: what is lost is lost in runs.
        (0..5).for_each(|_| spares.failed());
        assert!(spares.for_pieces(20) > at_first);
        assert!(spares.for_pieces(20) <= 10);

        // Another path, that loses nothing.
        spares.path(0, 10, now);
        (1..200).for_each(|packets| spares.path(0, 10 + packets * 200, now));
        assert_eq!(spares.for_pieces(20), 0);
    }

    #[test]
    fn what_spares_take_is_taken_from_the_picture() {
        let mut spares = Spares::new(0.5);
        assert_eq!(spares.left(), 1.0);
        (0..100).for_each(|_| spares.went(20, 5));
        assert!((spares.left() - 0.8).abs() < 0.01);
    }

    #[test]
    fn the_chance_of_losing_too_many_is_reckoned_right() {
        assert!((more_lost_than(0, 1, 0.25) - 0.25).abs() < 1e-9);
        assert!((more_lost_than(1, 2, 0.5) - 0.25).abs() < 1e-9);
        assert!((more_lost_than(1, 3, 0.5) - 0.5).abs() < 1e-9);
    }
}
