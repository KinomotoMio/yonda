//! What a client that lost frames is sent on its way with.
//!
//! A frame builds on the frames before it, so one that is lost takes those after it with
//! it, until the client is sent something it can go on from. What that is can be chosen,
//! like the strategies for pacing and transport, because none is best on every path and
//! which is better is for records of real streams to say.

use yonda_protocol::strategy::{Choice, Layer, Strategy, chosen};

/// What a host answers a loss with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Repair {
    /// A keyframe: a picture that builds on nothing.
    Keyframe,
    /// A frame built only on frames the client said it decoded, where the encoder can make
    /// one and the client says what it decodes; a keyframe where not.
    Ltr,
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
            parameters: Vec::new(),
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
            parameters: Vec::new(),
        },
    ]
}

/// The repair `choice` names, or the default one for `None`. An error says why not.
pub fn repair(choice: Option<&Choice>) -> Result<Repair, String> {
    let Some(choice) = choice else {
        return Ok(Repair::Keyframe);
    };
    let strategies = strategies();
    let (strategy, _) = chosen(&strategies, choice)?;
    Ok(match strategy.name.as_str() {
        "ltr" => Repair::Ltr,
        _ => Repair::Keyframe,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repair_is_chosen_by_name_and_the_default_needs_no_choosing() {
        assert_eq!(repair(None), Ok(Repair::Keyframe));
        assert_eq!(repair(Some(&Choice::parse("keyframe").unwrap())), Ok(Repair::Keyframe));
        assert_eq!(repair(Some(&Choice::parse("ltr").unwrap())), Ok(Repair::Ltr));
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
}
