//! Pacing: deciding how many bits and frames a second the encoder aims for, and whether
//! anything is sent at all, from what is known of how the stream is faring.
//!
//! There is more than one way to decide, and none is best on every network, so the ways are
//! exchangeable. Each is a [`Pacer`]: it is told what happens to the stream (a frame handed
//! to the connection, a frame arrived at the client or not, a frame shown there, a frame
//! left out, time passing) and says what to aim for. It is told the time instead of asking for it, so the same events give the
//! same decisions whenever they are played, which is what lets a recorded stream be played
//! back against another pacer.
//!
//! The ones there are describe themselves in [`strategies`]: `steps`, made by hand for this
//! project; `gcc`, Google Congestion Control from its draft; and `fixed`. To add one: implement
//! [`Pacer`], enter it in [`strategies`] with what it does, when to choose it, where it
//! comes from and what can be set on it, and make it in [`pacer`]. Nothing outside this
//! module has to change.
//!
//! A session keeps a record of what its pacer is told and says ([`recording`]), and a
//! record can be played back to any pacer ([`replay`]): the way to see what another one
//! would have made of a stream that went badly.

mod controller;
mod gcc;
mod probing;
mod recording;
mod steps;

pub use recording::{recording, replay};

use std::time::{Duration, Instant};

use yonda_protocol::strategy::{Choice, Layer, Parameter, Strategy, chosen};

use controller::{FRUGAL, GENEROUS, MAX_BITRATE, MIN_BITRATE, MOST_HELD, RateController, START_BITRATE};
use gcc::Gcc;
use steps::Steps;

/// What the encoder should aim for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rate {
    /// Bits per second.
    pub bitrate: u32,
    pub frames_per_second: u32,
}

/// What a moment's look at the stream led to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Turn {
    Same,
    /// Nothing more is to be sent until told otherwise: what was sent is not arriving.
    Stopped,
    /// Sending again, at this rate if it changed.
    Resumed(Option<Rate>),
}

/// What a pacer has measured of the stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Measured {
    /// How long frames are taking to be shown.
    pub delay: Duration,
    /// Bits a second actually handed to the connection lately.
    pub sending: u32,
}

/// Datagrams that carry nothing, which a pacer asks to have sent to find out whether the
/// path carries more than the video is making use of: at least `bytes` of them, in at
/// least `packets`, at `bitrate`. `cluster` is the pacer's number for it, by which it is
/// told when each was sent and when each arrived.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Probe {
    pub cluster: u32,
    pub bitrate: u32,
    pub bytes: u32,
    pub packets: u16,
}

/// One way of pacing a stream. See the module.
///
/// Every method that may change what to aim for returns the new [`Rate`] when it does.
///
/// Seam (strategy): several to choose from, on any platform; entered in [`strategies`].
pub trait Pacer: Send {
    fn rate(&self) -> Rate;
    /// The frame stamped `timestamp_us`, of `bytes`, was handed to the connection.
    fn sent(&mut self, timestamp_us: u64, bytes: usize, now: Instant) -> Option<Rate>;
    /// The client says it has shown the frame stamped `timestamp_us`.
    fn shown(&mut self, timestamp_us: u64, now: Instant) -> Option<Rate>;
    /// A frame was left out because the connection had not taken the ones before it.
    fn left_out(&mut self, now: Instant) -> Option<Rate>;
    /// The client says the frame stamped `timestamp_us` arrived whole when its own clock
    /// read `client_us` microseconds. That clock starts anywhere: what it tells is the time
    /// between two arrivals, to set against the time between the two frames being sent.
    /// A client that does not say this is one a pacer has to do without.
    fn arrived(&mut self, timestamp_us: u64, client_us: u64, now: Instant) -> Option<Rate> {
        let _ = (timestamp_us, client_us, now);
        None
    }
    /// The client says a frame will not arrive whole: `received` of its `pieces` did, or
    /// nothing of it at all, and then both are 0 and which frame it was is not known.
    fn incomplete(&mut self, timestamp_us: Option<u64>, received: u16, pieces: u16, now: Instant) -> Option<Rate> {
        let _ = (timestamp_us, received, pieces, now);
        None
    }
    /// Time has passed, whatever else has or has not happened: whether sending has to stop,
    /// or can start again. Called at least four times a second.
    fn turn(&mut self, now: Instant) -> Turn;
    /// There is a direct connection to the client from now on, or there is none any more:
    /// the one thing that carries datagrams, and so probes. Told when a stream starts and
    /// whenever it changes.
    fn direct(&mut self, connected: bool, now: Instant) -> Option<Rate> {
        let _ = (connected, now);
        None
    }
    /// Probes to send now, asked after every [`turn`](Pacer::turn). They are sent only
    /// where datagrams can be: on a direct connection. A pacer that asks for none is told
    /// nothing of probes.
    fn probes(&mut self, now: Instant) -> Vec<Probe> {
        let _ = now;
        Vec::new()
    }
    /// The `index`th datagram of probe `cluster`, of `bytes`, was handed to the connection.
    fn probe_sent(&mut self, cluster: u32, index: u16, bytes: u32, now: Instant) {
        let _ = (cluster, index, bytes, now);
    }
    /// The client says that datagram arrived when its own clock read `client_us`: the
    /// clock of [`arrived`](Pacer::arrived).
    fn probe_arrived(&mut self, cluster: u32, index: u16, client_us: u64, now: Instant) -> Option<Rate> {
        let _ = (cluster, index, client_us, now);
        None
    }
    /// Whether sending is stopped.
    fn stopped(&self) -> bool;
    /// What has been measured, once there is something: `None` until a client reports.
    fn measured(&self, now: Instant) -> Option<Measured>;
}

/// The pacing strategies there are, each saying what it does, when to choose it, where it
/// comes from and what can be set on it.
pub fn strategies() -> Vec<Strategy> {
    let parameter = |name: &str, description: &str, unit: &str, default: f64, least: f64, most: f64| Parameter {
        name: name.to_string(),
        description: description.to_string(),
        unit: unit.to_string(),
        default,
        least,
        most,
    };
    vec![
        Strategy {
            name: "steps".to_string(),
            layer: Layer::Pacing,
            summary: "Sends less when frames arrive later than the path itself takes, and more, a step at a time, while they \
                      arrive on time."
                .to_string(),
            description: "The default. Takes the least delay of the last half minute \
                          for the path's own, begins afresh at 16 Mbit/s where that says the network is a local one, lowers the rate to 0.85 of what is arriving when lateness keeps growing, and \
                          raises it by half each second while nothing has objected, by 8% every few seconds once \
                          something has. Gives up \
                          sharpness first and frames second, and sends more than thirty frames a second only where \
                          each still has 0.05 bits a pixel. Known to do badly: it was shaped by hand on one wireless and \
                          one mobile link, and several of its rules can fire on the same hold-up, so one second of a \
                          stalled path has been seen to take it from 10 Mbit/s to 0.6 in three seconds; and it is slow to \
                          come back from that when little on screen is changing. It knows nothing of what the direct \
                          connection measures."
                .to_string(),
            source: "This project, by hand from traces of real connections (December 2026); not a published algorithm. It \
                     borrows the least-delay baseline of LEDBAT (RFC 6817) and the decrease to 0.85 of the receive rate and \
                     the 8% increase of Google Congestion Control (draft-ietf-rmcat-gcc-02)."
                .to_string(),
            default: true,
            experimental: false,
            parameters: vec![
                parameter(
                    "start",
                    "Where a stream begins, before anything is known of the connection. Higher is sharp sooner on a fast \
                     network and overruns a slow one at the start.",
                    "bit/s",
                    f64::from(START_BITRATE),
                    f64::from(MIN_BITRATE),
                    f64::from(MAX_BITRATE),
                ),
                parameter(
                    "most-per-pixel",
                    "The most worth sending, in bits per pixel per frame: the ceiling for a picture of a given size. A \
                     screen of text needs about 0.1, a video or a game twice that.",
                    "bits",
                    GENEROUS,
                    0.02,
                    1.0,
                ),
                parameter(
                    "least-per-pixel",
                    "The least that keeps a frame readable, in bits per pixel. Below this many per frame, fewer frames \
                     are sent instead. Higher favours sharpness over motion.",
                    "bits",
                    FRUGAL,
                    0.005,
                    0.2,
                ),
            ],
        },
        Strategy {
            name: "gcc".to_string(),
            layer: Layer::Pacing,
            summary: "Google Congestion Control: sends less when frames arrive further apart than they were sent, or \
                      when more than a tenth is lost, and 8% more each second otherwise."
                .to_string(),
            description: "The estimator WebRTC runs under every video call, here for comparing with `steps`. It needs a \
                          client that says when each frame arrived; with an older one it holds where it starts. It \
                          tells a queue building from a path that held everything up for a moment, which `steps` does \
                          not, and it keeps what it found while the screen is still. Known to do badly: it climbs 8% a \
                          second, so from 2 Mbit/s it takes twenty seconds to reach 10; and when it oversteps while \
                          little is being sent it comes down to 0.85 of that little, and may not climb past one \
                          and a half times what arrives. WebRTC covers both with probing, which `probing=1` turns \
                          on here; without it this is the estimator of the draft alone. It was made for a path with \
                          no other controller under it: over a transport that limits by itself the two are not told \
                          of each other. It sends every frame it is given and never stops a stream, and while it hears \
                          nothing of arrivals it changes nothing. On a mobile relay with `bbr`, `gcc` without \
                          probing spent less time stalled than `steps` but produced fewer pictures per second. The two \
                          relay trials with probing lasted only 15 and 20 seconds (docs/streaming.md)."
                .to_string(),
            source: "draft-ietf-rmcat-gcc-02 (Holmer, Lundin, Carlucci, De Cicco, Mascolo; July 2016, expired), sections \
                     5 and 6; and where that gives no value or is not what is deployed, libwebrtc's \
                     modules/remote_bitrate_estimator (overuse_estimator, overuse_detector, aimd_rate_control) and \
                     goog_cc/link_capacity_estimator as of December 2026. Every such place is listed at the top of \
                     crates/core/yonda-host/src/pacing/gcc.rs. Probing is libwebrtc's (goog_cc/alr_detector, \
                     probe_controller, probe_bitrate_estimator), for which there is no draft: \
                     crates/core/yonda-host/src/pacing/probing.rs."
                .to_string(),
            default: false,
            experimental: true,
            parameters: vec![
                parameter(
                    "start",
                    "Where a stream begins. It climbs 8% a second from here, so this decides how long a fast \
                     network takes to look good.",
                    "bit/s",
                    f64::from(START_BITRATE),
                    f64::from(MIN_BITRATE),
                    f64::from(MAX_BITRATE),
                ),
                parameter(
                    "most-per-pixel",
                    "The most worth sending, in bits per pixel per frame: the ceiling for a picture of a given size.",
                    "bits",
                    GENEROUS,
                    0.02,
                    1.0,
                ),
                parameter(
                    "backoff",
                    "What share of the arriving rate it comes down to on over-use: the draft's beta.",
                    "",
                    0.85,
                    0.8,
                    0.95,
                ),
                parameter(
                    "threshold-up",
                    "How fast the over-use threshold rises to meet delay it keeps seeing, per millisecond: the \
                     draft's K_u. libwebrtc's value; the draft recommends 0.01.",
                    "",
                    0.0087,
                    0.0001,
                    0.1,
                ),
                parameter(
                    "threshold-down",
                    "How fast it falls back, per millisecond: the draft's K_d. libwebrtc's value; the draft \
                     recommends 0.00018, which keeps a raised threshold for minutes.",
                    "",
                    0.039,
                    0.00001,
                    0.1,
                ),
                parameter(
                    "probing",
                    "1 to probe as WebRTC does beside this estimator: a few datagrams that carry nothing, sent \
                     faster than the video is, when a stream starts, every five seconds while less is sent than \
                     may be, and after a large fall, with the rate they arrive at taken as what the path carries. \
                     It is what finds a rate again that was given up while the screen was still. It needs the \
                     direct connection and a client that says when probes arrive; without either this changes \
                     nothing. 0 is the estimator of the draft alone.",
                    "",
                    0.0,
                    0.0,
                    1.0,
                ),
            ],
        },
        Strategy {
            name: "fixed".to_string(),
            layer: Layer::Pacing,
            summary: "Holds one rate whatever the connection does.".to_string(),
            description: "What the Custom setting uses, with the rate and frames a second the person chose there. On a \
                          connection that cannot carry it the picture stops and starts instead of adjusting. Also the way \
                          to see what a connection does to a known stream, which is what any other strategy has to be \
                          measured against."
                .to_string(),
            source: "This project. Nothing to it.".to_string(),
            default: false,
            experimental: false,
            parameters: vec![parameter(
                "rate",
                "Bits a second to hold to, when it is chosen by name instead of through the Custom setting.",
                "bit/s",
                8_000_000.0,
                f64::from(MIN_BITRATE),
                f64::from(MOST_HELD),
            )],
        },
    ]
}

/// Makes the pacer `choice` names, with what it sets, for a picture of `width` × `height`
/// at up to `frames` a second; the default one for no choice. An error says what is wrong
/// with the choice.
pub fn pacer(
    choice: Option<&Choice>,
    width: u32,
    height: u32,
    frames: u32,
    now: Instant,
) -> Result<Box<dyn Pacer>, String> {
    let strategies = strategies();
    let default = Choice {
        name: "steps".to_string(),
        ..Choice::default()
    };
    let (strategy, settings) = chosen(&strategies, choice.unwrap_or(&default))?;
    Ok(match strategy.name.as_str() {
        "fixed" => fixed(settings["rate"] as u32, frames, now),
        "gcc" => {
            let frames = frames.clamp(1, 60);
            let pixels = f64::from(width) * f64::from(height);
            let most = (pixels * f64::from(frames) * settings["most-per-pixel"]) as u32;
            Box::new(Gcc::new(
                frames,
                settings["start"] as u32,
                most.clamp(MIN_BITRATE * 4, MAX_BITRATE),
                settings["backoff"],
                settings["threshold-up"],
                settings["threshold-down"],
                settings["probing"] >= 0.5,
                now,
            ))
        }
        _ => Box::new(Steps::new(RateController::tuned(
            width,
            height,
            frames,
            settings["start"] as u32,
            settings["most-per-pixel"],
            settings["least-per-pixel"],
            now,
        ))),
    })
}

/// The `fixed` pacer at `bitrate`: what a client that names a rate is given.
pub fn fixed(bitrate: u32, frames: u32, now: Instant) -> Box<dyn Pacer> {
    Box::new(Steps::new(RateController::holding(bitrate, frames, now)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pacer_says_what_it_is_and_can_be_made() {
        let now = Instant::now();
        let pacers = strategies();
        assert_eq!(pacers.iter().filter(|pacer| pacer.default).count(), 1);
        for about in &pacers {
            assert!(
                about
                    .name
                    .chars()
                    .all(|letter| letter.is_ascii_lowercase() || letter == '-'),
                "{}",
                about.name
            );
            assert!(
                about.summary.len() > 20 && about.description.len() > 60 && about.source.len() > 10,
                "{}",
                about.name
            );
            assert!(
                about
                    .parameters
                    .iter()
                    .all(|parameter| (parameter.least..=parameter.most).contains(&parameter.default))
            );
            let choice = Choice {
                name: about.name.clone(),
                ..Choice::default()
            };
            pacer(Some(&choice), 1280, 800, 30, now).unwrap();
        }
        // No choice is the default; what is set on a choice is what it does.
        assert_eq!(
            pacer(None, 2560, 1600, 30, now).unwrap().rate(),
            Rate {
                bitrate: 2_000_000,
                frames_per_second: 20
            }
        );
        let slow = pacer(Some(&Choice::parse("steps:start=500000").unwrap()), 1280, 800, 30, now).unwrap();
        assert_eq!(slow.rate().bitrate, 500_000);
        let found = pacer(Some(&Choice::parse("gcc:start=1000000").unwrap()), 1280, 800, 30, now).unwrap();
        assert_eq!(
            found.rate(),
            Rate {
                bitrate: 1_000_000,
                frames_per_second: 30
            }
        );
        let held = pacer(Some(&Choice::parse("fixed:rate=3000000").unwrap()), 1280, 800, 60, now).unwrap();
        assert_eq!(
            held.rate(),
            Rate {
                bitrate: 3_000_000,
                frames_per_second: 60
            }
        );
        assert!(pacer(Some(&Choice::parse("steps:start=5").unwrap()), 1280, 800, 30, now).is_err());
        assert!(pacer(Some(&Choice::parse("nothing").unwrap()), 1280, 800, 30, now).is_err());
    }
}
