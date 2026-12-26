//! Sharing this machine's windows: what a client may ask for, and how the answers and the
//! video get back to it.
//!
//! Capturing windows and injecting input is per platform and sits behind [`WindowProvider`].
//! How much to send is decided by a [`Pacer`](crate::pacing::Pacer). Everything here is the
//! same on every platform and for every pacer: one client's session ([`serve`]), over
//! whatever carries its two directions, with a direct connection beside it for the video
//! when the client takes the offer of one.

mod copying;
mod deeds;
mod direct;
mod held;
mod sound;

use copying::Copying;
use deeds::{Deed, Deeds};
pub use direct::{Link, NotSent, Offers, PathState, Sent, Span};
use held::Held;
use sound::{Sounding, Waiting};

use std::io::{BufWriter, Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use crate::connection::Connection;
use crate::pacing::{self, Measured, Pacer, Probe, Rate, Turn};
use crate::record::{Record, Records};
use crate::repair::{self, Repair, Spares};
use crate::trace::trace;
use yonda_protocol::PROTOCOL_VERSION;
use yonda_protocol::attach::{
    ActCame, CaptureOptions, ClientMessage, Clipboard, FRAME_CONTROL, FRAME_SOUND, FRAME_VIDEO, InputEvent,
    ServerMessage, VideoFrame, WindowInfo, read_frame, write_frame,
};
use yonda_protocol::record::{About, Event};
use yonda_protocol::sound::{OPUS, SoundPacket};
use yonda_protocol::strategy::Choice;

/// What the provider will send for a window it agreed to capture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    /// In pixels.
    pub width: u32,
    pub height: u32,
    /// `h264` is the one clients are expected to decode.
    pub codec: String,
}

/// Where a provider delivers one capture. May be called from any thread.
///
/// Seam (entry): the core implements it, and a platform's capture calls it with each frame,
/// and with each packet of sound.
pub trait FrameSink: Send + Sync {
    fn frame(&self, frame: VideoFrame);
    /// The sound of the capture, while [`WindowProvider::hear`] has it wanted: every packet,
    /// also of silence, with the loudest there is in it before encoding, from 0 to 1. What
    /// is worth sending is decided here.
    fn sound(&self, packet: SoundPacket, peak: f32) {
        let _ = (packet, peak);
    }
    /// There is no more sound, or none came, and nobody stopped it. The pictures go on.
    fn sound_ended(&self, reason: String) {
        let _ = reason;
    }
    /// The capture is over and was not stopped by us: the window closed, or capturing failed.
    fn ended(&self, reason: String);
}

/// Why something was not done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub message: String,
    /// One of those in `yonda_protocol::attach::refusal`, where a person has to change something
    /// at this machine first. The client then finds the words, since it is not there.
    pub code: Option<String>,
}

impl Refusal {
    fn said(self) -> ServerMessage {
        ServerMessage::Error {
            message: self.message,
            code: self.code,
        }
    }
}

impl From<String> for Refusal {
    fn from(message: String) -> Self {
        Refusal { message, code: None }
    }
}

/// A platform's way of showing windows to a client and acting on them.
///
/// `capture` is a number the server picks for one `start`; later calls name the capture by
/// it. A provider must stop calling the sink once `stop` returns.
///
/// Seam (platform): capturing, encoding and input, implemented once for each platform.
pub trait WindowProvider: Send + Sync {
    fn list_windows(&self) -> Result<Vec<WindowInfo>, Refusal>;
    /// Whether the screen is locked, or shows another person's session, so that the windows
    /// cannot be used until somebody unlocks it. `None` where that cannot be told. Asked each
    /// time a client asks for the windows.
    fn is_locked(&self) -> Option<bool> {
        None
    }
    fn start(
        &self,
        capture: u64,
        window: u32,
        options: CaptureOptions,
        sink: Arc<dyn FrameSink>,
    ) -> Result<Picture, Refusal>;
    /// Bring the window of a capture to the front, so that what is done in it reaches it. Said
    /// once a client has opened one, and not when it opens the one it has open again, as it
    /// does for another size: a person at this machine may be in another window by then. Not
    /// waited for.
    fn come_forward(&self, capture: u64) {
        let _ = capture;
    }
    /// Also called for a capture that ended by itself, for what is still kept for it.
    fn stop(&self, capture: u64);
    fn input(&self, capture: u64, event: InputEvent) -> Result<(), Refusal>;
    /// Make the next frame one a decoder can start from.
    fn request_keyframe(&self, capture: u64);
    /// A loss on this capture will be answered by asking to mend (`request_mend`): an
    /// encoder that can should begin keeping frames for long now, so that frames the
    /// client decodes while nothing is lost can be built on once something is. Told as a
    /// capture starts, and when mending is chosen for one that runs.
    fn will_mend(&self, capture: u64) {
        let _ = capture;
    }
    /// The client decoded the frame with this timestamp: frames after it may be built on
    /// it. For an encoder that can mend, which is told nothing else of what arrived.
    fn decoded(&self, capture: u64, timestamp_us: u64) {
        let _ = (capture, timestamp_us);
    }
    /// Make the next frame one that a client which could not use the frames before it can
    /// go on from: built only on frames it was said to have decoded, and saying so
    /// ([`VideoFrame::mends`]). A keyframe where the encoder cannot do that or has not been
    /// told of a frame to build on; as it is for a provider that knows nothing of this.
    fn request_mend(&self, capture: u64) {
        self.request_keyframe(capture);
    }
    /// Aim for this many bits and frames a second from now on. Called when a capture starts
    /// and whenever the connection turns out to carry more or less than was being sent.
    fn set_rate(&self, capture: u64, bitrate: u32, frames_per_second: u32) {
        let _ = (capture, bitrate, frames_per_second);
    }
    /// Begin handing over what sounds in this capture, as Opus of about so many bits a
    /// second (see `yonda_protocol::sound`), or go on at that rate; with `None`, stop. To
    /// return at once: what turns out later not to be possible is told to the sink
    /// ([`FrameSink::sound_ended`]). An error says why there will be none.
    fn hear(&self, capture: u64, bitrate: Option<u32>) -> Result<(), String> {
        let _ = capture;
        bitrate.map_or(Ok(()), |_| Err("this host cannot send sound".to_string()))
    }
    /// Do to a window what it was listed with ([`WindowInfo::deeds`]), and say what came of
    /// it. May take some seconds; other calls go on meanwhile. A client may ask for anything,
    /// so whether this is one it may be done to is decided again: `app` is the application the
    /// window is to belong to ([`WindowInfo::application`]). Unless `sure`, nothing is touched
    /// where an agent is at work in that application ([`ActCame::Agent`]).
    ///
    /// An error is why it was not done. Not asked while [`is_locked`](Self::is_locked).
    fn act(&self, window: u32, app: &str, what: &str, sure: bool) -> Result<(ActCame, Option<String>), String> {
        let _ = (window, app, sure);
        Err(format!("this host cannot {what} a window"))
    }
    /// A number that is another one whenever something was put on this machine's clipboard.
    /// `None` where the clipboard cannot be read. Putting something there is an
    /// [`InputEvent::Clipboard`].
    fn clipboard_changes(&self) -> Option<u64> {
        None
    }
    /// What is on it.
    fn clipboard(&self) -> Clipboard {
        Clipboard::default()
    }
}

/// Video frames allowed to wait for a slow connection before newer ones replace them.
const QUEUED_FRAMES_LIMIT: usize = 6;
/// A keyframe asked for because frames were left out is not asked for again sooner than
/// this. A connection that will not take a frame will not take the keyframe either, a
/// keyframe is the largest frame there is, and an encoder makes one at once when asked: so
/// asking each time one is left out makes dozens in the half second a path is held up.
const KEYFRAME_AGAIN: Duration = Duration::from_millis(250);
/// A provider asked this many times in a row for a frame that mends, with neither one nor
/// a keyframe coming of it, is asked for a keyframe: a client must not wait on an encoder
/// that will not do what it said it could.
const MENDS_BEFORE_A_KEYFRAME: u32 = 3;

/// How long after a key or a click something new on the clipboard is taken to have come of
/// it. A program there may copy at any time, and that is not to replace what the person has
/// on their own.
const COPYING_TAKES: Duration = Duration::from_secs(2);

static NEXT_CAPTURE: AtomicU64 = AtomicU64::new(1);

enum Outgoing {
    Control(ServerMessage),
    Video(VideoFrame),
    /// There is sound waiting ([`Outbox::sound`]).
    Sound,
}

/// Everything that goes back to one client, in order, written by one thread.
struct Outbox {
    /// `None` once the client is gone, whoever still holds on to this.
    queue: Mutex<Option<Sender<Outgoing>>>,
    queued_frames: Arc<AtomicUsize>,
    /// Sound for the writing thread, which sends it before each picture.
    sound: Arc<Waiting>,
    /// The direct connection to the client, once it has taken the offer of one. Video goes
    /// over it instead, where one lost packet does not hold up everything after it.
    direct: Mutex<Option<Arc<dyn Link>>>,
}

impl Outbox {
    fn send(&self, outgoing: Outgoing) {
        if let Some(queue) = self.queue.lock().unwrap().as_ref() {
            let _ = queue.send(outgoing);
        }
    }

    fn control(&self, message: ServerMessage) {
        self.send(Outgoing::Control(message));
    }

    /// Nothing reaches the client any more.
    fn is_closed(&self) -> bool {
        self.queue.lock().unwrap().is_none()
    }

    /// Lets the writing thread finish, even if a provider has not let go of its sink yet.
    fn close(&self) {
        self.queue.lock().unwrap().take();
    }
}

/// The sink a provider gets for one capture. Frames are let through only while that capture
/// is the connection's current one, starting at a keyframe; when the connection cannot keep
/// up, frames are dropped and a fresh keyframe is asked for, so the client sees the present
/// a little later instead of the past in full.
struct CaptureSink {
    capture: u64,
    window: u32,
    current: Arc<AtomicU64>,
    /// Whether the client says nobody can see its picture (see [`Session::rest`]).
    resting: Arc<AtomicBool>,
    /// A ceiling shared with this connection's automatic captures. Zero means none.
    background: Option<Arc<AtomicU32>>,
    outbox: Arc<Outbox>,
    provider: Arc<dyn WindowProvider>,
    waiting_for_keyframe: AtomicBool,
    /// When a keyframe was last asked for because frames were left out.
    asked_for_keyframe: Mutex<Option<Instant>>,
    /// Whether a loss is answered with a frame that mends where one can be had
    /// ([`Repair::mends`]), whether the client has said what it decodes, without which it is
    /// never sent one, and how many were asked for in a row with nothing coming of it.
    mends: AtomicBool,
    hears_what_is_decoded: AtomicBool,
    mends_asked: AtomicU32,
    /// The spare pieces frames are sent with, and the share of the rate the encoder was
    /// last left with because of them.
    spares: Mutex<(Spares, f64)>,
    sound: Mutex<Sounding>,
    /// Set once the capture has started and its picture is known.
    pacing: Mutex<Option<Paced>>,
    /// This sink, for the thread that sends a probe to hold on to.
    me: Weak<CaptureSink>,
}

/// What a capture is asked for while nobody can see it: it goes on, so that the display it
/// is on stays awake and the picture is a recent one when somebody looks again.
const RESTING_FRAMES_PER_SECOND: u32 = 1;

/// The size of a probe's datagrams: what leaves in this long at the probe's rate, within
/// what a datagram holds and what is worth sending. WebRTC's values.
const PROBE_PACKET_EVERY: Duration = Duration::from_millis(2);
const PROBE_PACKET: std::ops::RangeInclusive<usize> = 200..=1200;

/// A capture's pacer, when the client was last told how the stream is doing, and the
/// record of the stream, in which the pacer's part is kept by the pacer.
struct Paced {
    pacer: Box<dyn Pacer>,
    told_client: Instant,
    record: Arc<Record>,
    /// Which of the host's choices the stream began or last began afresh under (see
    /// [`Chosen`]), and whether the person watching holds the rate, which no choice of a
    /// pacing strategy undoes.
    choice: u64,
    held: bool,
}

impl Paced {
    fn new(pacer: Box<dyn Pacer>, record: Arc<Record>, choice: u64, held: bool, now: Instant) -> Self {
        // Long enough ago that the first report is answered at once.
        Paced {
            pacer: pacing::recording(pacer, Arc::clone(&record), now),
            told_client: now.checked_sub(Duration::from_secs(1)).unwrap_or(now),
            record,
            choice,
            held,
        }
    }

    /// Something to tell the client about the stream, once a second: once there is
    /// something, and at rest in any case. A window opened then has sent nothing yet, and
    /// the client must not take that for a connection that carries nothing.
    fn stats(&mut self, resting: bool, background: u32, now: Instant) -> Option<ServerMessage> {
        if now.duration_since(self.told_client) < Duration::from_secs(1) {
            return None;
        }
        let nothing = Measured {
            delay: Duration::ZERO,
            sending: 0,
        };
        let measured = self.pacer.measured(now).or(resting.then_some(nothing))?;
        self.told_client = now;
        let rate = limited(self.pacer.rate(), background);
        Some(ServerMessage::Stats {
            steady: true,
            delay_ms: measured.delay.as_millis().min(u128::from(u32::MAX)) as u32,
            bitrate: rate.bitrate,
            sent_bitrate: measured.sending,
            frames_per_second: rate.frames_per_second,
        })
    }
}

/// Keep the pacer's own estimate for when this picture comes to the front. Spend
/// fewer frames on a background picture so a small allowance still buys legible text.
fn limited(mut rate: Rate, background: u32) -> Rate {
    if background != 0 {
        rate.bitrate = rate.bitrate.min(background);
        rate.frames_per_second = rate.frames_per_second.min((rate.bitrate / 50_000).clamp(1, 15));
    }
    rate
}

impl CaptureSink {
    fn background(&self) -> u32 {
        self.background.as_ref().map_or(0, |limit| limit.load(Ordering::SeqCst))
    }

    fn record_background(&self) {
        let bitrate = self.background();
        if bitrate != 0 {
            self.note(Event::Background { bitrate });
        }
    }

    /// The rate is for everything that is sent. What the spares and the sound take is not
    /// the encoder's.
    fn aim_for(&self, rate: Rate) {
        let left = {
            let mut spares = self.spares.lock().unwrap();
            spares.1 = spares.0.left();
            spares.1
        };
        // A visibility or focus change can race the provider call. Repeat with the
        // new limits if it did, without holding a lock across the callback.
        loop {
            let resting = self.is_resting();
            let background = self.background();
            let rate = limited(rate, background);
            let sound = self.sound.lock().unwrap().take(rate.bitrate, Instant::now());
            let bitrate = ((f64::from(rate.bitrate) * left) as u32).saturating_sub(sound);
            let frames_per_second = if resting {
                RESTING_FRAMES_PER_SECOND
            } else {
                rate.frames_per_second
            };
            self.provider.set_rate(self.capture, bitrate, frames_per_second);
            if resting == self.is_resting() && background == self.background() {
                return;
            }
        }
    }

    /// For what has changed beside the rate.
    fn aim_again(&self) {
        let rate = self.pacing.lock().unwrap().as_ref().map(|paced| paced.pacer.rate());
        if let Some(rate) = rate {
            self.aim_for(rate);
        }
    }

    fn is_resting(&self) -> bool {
        self.resting.load(Ordering::SeqCst)
    }

    /// Sends a frame over the direct connection, with the spares its path calls for.
    fn send_directly(&self, link: &dyn Link, frame: &VideoFrame, most_waiting: usize) -> Result<(), NotSent> {
        let path = link.path();
        let sent = {
            let mut spares = self.spares.lock().unwrap();
            spares.0.path(path.lost_packets, path.sent_packets, Instant::now());
            let sent = link.send(self.capture as u8, frame, most_waiting, &|pieces| {
                spares.0.for_pieces(pieces)
            })?;
            spares.0.went(sent.pieces, sent.spares);
            sent
        };
        let bytes = frame.data.len();
        self.note_sent(frame, bytes + bytes * sent.spares / sent.pieces.max(1));
        Ok(())
    }

    /// The record of this capture's stream, once it has started.
    fn record(&self) -> Option<Arc<Record>> {
        let paced = self.pacing.lock().unwrap();
        paced.as_ref().map(|paced| Arc::clone(&paced.record))
    }

    /// Puts something that happened to the stream, and was not the pacer's doing, on record.
    fn note(&self, event: Event) {
        if let Some(record) = self.record() {
            record.note(Instant::now(), event);
        }
    }

    /// Tells the pacer that there is a direct connection from now on, or none any more,
    /// which goes on the record with it.
    fn direct(&self, connected: bool) {
        self.settle(|pacer, now| pacer.direct(connected, now));
    }

    /// Brings the pacing up to date, after letting `event` tell it what happened, and acts
    /// on what follows from that. Returns whether sending is stopped.
    fn settle(&self, event: impl FnOnce(&mut dyn Pacer, Instant) -> Option<Rate>) -> bool {
        let probes;
        let (change, turn, stats, stopped) = {
            let mut paced = self.pacing.lock().unwrap();
            let Some(paced) = paced.as_mut() else { return false };
            // Looked at only once the pacer is this thread's to tell: it, and the record
            // of what it is told, must not be told things out of the order they came in.
            let now = Instant::now();
            let change = event(paced.pacer.as_mut(), now);
            let turn = paced.pacer.turn(now);
            probes = paced.pacer.probes(now);
            (
                change,
                turn,
                paced.stats(self.is_resting(), self.background(), now),
                paced.pacer.stopped(),
            )
        };
        if !probes.is_empty() {
            self.probe(probes);
        }
        // The lock is let go of before the provider is called: it may call back in here.
        if let Some(rate) = change {
            self.aim_for(rate);
        }
        match turn {
            Turn::Same => {}
            Turn::Stopped => {}
            Turn::Resumed(rate) => {
                if let Some(rate) = rate {
                    self.aim_for(rate);
                }
                // If frames were left out meanwhile, what follows them cannot be decoded, and
                // a picture that is not changing would send nothing by itself.
                if self.waiting_for_keyframe.load(Ordering::SeqCst) {
                    self.ask_to_go_on();
                }
            }
        }
        if let Some(stats) = stats {
            self.outbox.control(stats);
        }
        stopped
    }
}

impl CaptureSink {
    /// Sends the probes a pacer asked for, one after the other, each datagram when what
    /// went before it would have left at the probe's rate, and tells the pacer of each.
    /// Only a direct connection carries datagrams: without one nothing is sent, and the
    /// pacer hears nothing, as it does of a probe that is lost.
    fn probe(&self, probes: Vec<Probe>) {
        if self.is_resting() || self.background() != 0 {
            return;
        }
        let link = self.outbox.direct.lock().unwrap().clone();
        let (Some(link), Some(sink)) = (link, self.me.upgrade()) else {
            return;
        };
        std::thread::spawn(move || {
            for probe in probes {
                let rate = f64::from(probe.bitrate.max(1));
                let size = ((rate / 8.0 * PROBE_PACKET_EVERY.as_secs_f64()) as usize)
                    .clamp(*PROBE_PACKET.start(), *PROBE_PACKET.end());
                let began = Instant::now();
                let (mut sent, mut index) = (0usize, 0u16);
                while sent < probe.bytes as usize || index < probe.packets {
                    if sink.current.load(Ordering::SeqCst) != sink.capture
                        || sink.is_resting()
                        || sink.background() != 0
                    {
                        return;
                    }
                    let due = began + Duration::from_secs_f64(sent as f64 * 8.0 / rate);
                    if let Some(wait) = due.checked_duration_since(Instant::now()) {
                        std::thread::sleep(wait);
                    }
                    let Ok(bytes) = link.pad(sink.capture as u8, probe.cluster, index, size) else {
                        return;
                    };
                    sink.settle(|pacer, now| {
                        pacer.probe_sent(probe.cluster, index, bytes as u32, now);
                        None
                    });
                    sent += bytes.max(1);
                    index = index.saturating_add(1);
                    if index == u16::MAX {
                        break;
                    }
                }
            }
        });
    }

    fn note_sent(&self, frame: &VideoFrame, bytes: usize) {
        // The lock is let go of before the provider is called: it may call back in here.
        let change = self.pacing.lock().unwrap().as_mut().and_then(|paced| {
            let now = Instant::now();
            let change = paced.pacer.sent(frame.timestamp_us, bytes, now);
            let timestamp_us = frame.timestamp_us;
            if frame.keyframe {
                paced.record.note(now, Event::Keyframe { timestamp_us });
            } else if frame.mends {
                paced.record.note(now, Event::Mend { timestamp_us });
            }
            // Spares that take more or less than they did leave the encoder with another rate.
            let spares = self.spares.lock().unwrap();
            change.or_else(|| ((spares.0.left() - spares.1).abs() > 0.03).then(|| paced.pacer.rate()))
        });
        if let Some(rate) = change {
            self.aim_for(rate);
        }
    }

    /// The connection has not taken what it was given: this frame is left out, less is
    /// sent, and the stream goes on from a keyframe.
    fn fell_behind(&self) {
        self.waiting_for_keyframe.store(true, Ordering::SeqCst);
        let change = self
            .pacing
            .lock()
            .unwrap()
            .as_mut()
            .and_then(|paced| paced.pacer.left_out(Instant::now()));
        if let Some(rate) = change {
            self.aim_for(rate);
        }
        self.ask_for_keyframe();
    }

    /// Asks for the keyframe the stream is waiting for, unless that was done a moment ago.
    /// Called when a frame is left out, and again every so often for as long as the stream
    /// waits: a picture that is not changing would not send the keyframe by itself.
    fn ask_for_keyframe(&self) {
        if self.is_resting() {
            return;
        }
        let now = Instant::now();
        {
            let mut asked = self.asked_for_keyframe.lock().unwrap();
            if asked.is_some_and(|when| now.duration_since(when) < KEYFRAME_AGAIN) {
                return;
            }
            *asked = Some(now);
        }
        self.ask_to_go_on();
    }

    /// Asks the provider for a frame the client can go on from without the frames before
    /// it: one that mends, where that is how a loss is answered and the client has said
    /// what it decodes, and a keyframe otherwise, or when asking to be mended has brought
    /// nothing.
    fn ask_to_go_on(&self) {
        if self.is_resting() {
            return;
        }
        let mend = self.mends.load(Ordering::SeqCst)
            && self.hears_what_is_decoded.load(Ordering::SeqCst)
            && self.mends_asked.fetch_add(1, Ordering::SeqCst) < MENDS_BEFORE_A_KEYFRAME;
        if mend {
            self.provider.request_mend(self.capture);
        } else {
            self.provider.request_keyframe(self.capture);
        }
    }

    /// The client decoded the frame with this timestamp, which the encoder is told where a
    /// loss is answered with a frame built on such a frame.
    fn decoded(&self, timestamp_us: u64) {
        if self.mends.load(Ordering::SeqCst) {
            self.hears_what_is_decoded.store(true, Ordering::SeqCst);
            self.provider.decoded(self.capture, timestamp_us);
        }
    }
}

impl FrameSink for CaptureSink {
    fn frame(&self, frame: VideoFrame) {
        if self.current.load(Ordering::SeqCst) != self.capture {
            return;
        }
        // To the pacer this is a screen that does not change: it hears of no frame, and the
        // connection is not held to have refused one.
        if self.is_resting() {
            self.waiting_for_keyframe.store(true, Ordering::SeqCst);
            return;
        }
        // While what was sent is not arriving, more would only wait behind it.
        if self.settle(|_, _| None) {
            self.waiting_for_keyframe.store(true, Ordering::SeqCst);
            return;
        }
        // A frame that mends is only ever asked for of a client that says what it decodes,
        // and can be gone on from as a keyframe can.
        if frame.keyframe || frame.mends {
            self.mends_asked.store(0, Ordering::SeqCst);
        }
        if self.waiting_for_keyframe.load(Ordering::SeqCst) {
            if !(frame.keyframe || frame.mends) {
                return;
            }
            self.waiting_for_keyframe.store(false, Ordering::SeqCst);
        }
        let link = self.outbox.direct.lock().unwrap().clone();
        if let Some(link) = link {
            // What has not left yet is late already. More than a sixth of a second of it, at
            // the rate being sent, and frames are left out instead of added behind it.
            let bitrate = self
                .pacing
                .lock()
                .unwrap()
                .as_ref()
                .map_or(0, |paced| limited(paced.pacer.rate(), self.background()).bitrate);
            let most_waiting = (bitrate as usize / 8 / 6).max(16_000);
            match self.send_directly(link.as_ref(), &frame, most_waiting) {
                Ok(()) => {}
                Err(NotSent::Waiting) => self.fell_behind(),
                Err(NotSent::Gone) => {
                    // Back to the connection the client came in on, from a frame that does
                    // not build on any that may not have arrived.
                    self.outbox.direct.lock().unwrap().take();
                    self.direct(false);
                    self.waiting_for_keyframe.store(true, Ordering::SeqCst);
                    self.provider.request_keyframe(self.capture);
                }
            }
            return;
        }
        if self.outbox.queued_frames.load(Ordering::SeqCst) >= QUEUED_FRAMES_LIMIT {
            self.fell_behind();
            return;
        }
        self.note_sent(&frame, frame.data.len());
        self.outbox.queued_frames.fetch_add(1, Ordering::SeqCst);
        self.outbox.send(Outgoing::Video(frame));
    }

    fn ended(&self, reason: String) {
        if self
            .current
            .compare_exchange(self.capture, 0, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
        {
            self.outbox.control(ServerMessage::Closed { reason });
        }
    }

    fn sound(&self, packet: SoundPacket, peak: f32) {
        self.send_sound(packet, peak);
    }

    fn sound_ended(&self, reason: String) {
        self.end_sound(reason);
    }
}

/// One client: what it has open, and where what is said to it goes.
struct Session {
    provider: Arc<dyn WindowProvider>,
    outbox: Arc<Outbox>,
    /// The capture being sent. 0 means no window is open.
    current: Arc<AtomicU64>,
    current_sink: Mutex<Option<Arc<CaptureSink>>>,
    /// Whether anybody is still at the other end.
    connection: Mutex<Connection>,
    /// Whether the client says nobody can see its picture, which holds for the connection.
    resting: Arc<AtomicBool>,
    /// A ceiling shared with this connection's automatic captures. Zero means none.
    background: Arc<AtomicU32>,
    /// Whether the client would hear the window it has open, which holds for the connection.
    /// None if it never said: it may not know of sound, and is told nothing of it.
    hears: Mutex<Option<bool>>,
    /// What the client says can come over two connections. It is acted on one at a time.
    turn: Mutex<()>,
    /// The pacing strategy to use instead of the default one, and where another is chosen.
    pacing: Arc<Chosen>,
    /// Where direct connections are offered, which is also where their transport
    /// strategy is chosen.
    offers: Option<Arc<dyn Offers>>,
    /// Where the record of each stream is kept.
    records: Arc<Records>,
    copying: Arc<Copying>,
    /// What the client holds down in the window it has open.
    held: Mutex<Held>,
    /// What the client has done to windows, which does not wait for its turn.
    deeds: Deeds,
}

impl Session {
    /// The pacer for a picture, what it is chosen by, and which of the host's choices
    /// that was: the one chosen, or the default one, also when what was chosen cannot be
    /// had, which the trace then says.
    fn pacer(&self, width: u32, height: u32, frames_per_second: u32, now: Instant) -> (Box<dyn Pacer>, String, u64) {
        let (choice, which) = self.pacing.current();
        let default = || {
            let pacer = pacing::pacer(None, width, height, frames_per_second, now);
            (
                pacer.expect("the default can always be made"),
                DEFAULT_PACING.to_string(),
                which,
            )
        };
        let Some(choice) = choice else { return default() };
        match pacing::pacer(Some(&choice), width, height, frames_per_second, now) {
            Ok(pacer) => (pacer, choice.to_string(), which),
            Err(error) => {
                trace!("pacing: {error}; using the default");
                default()
            }
        }
    }

    /// Has the stream being sent begin afresh under what the host has chosen since it
    /// last did: with the pacer chosen, from where that pacer starts, and a record of its
    /// own from here on that says what it is paced by and carried with. So two
    /// combinations can be set beside each other on one path, minutes apart, without
    /// anyone opening a window again. A rate the person watching holds stays held.
    fn follow_choice(&self, sink: &CaptureSink) {
        let (_, which) = self.pacing.current();
        let (about, held) = {
            let paced = sink.pacing.lock().unwrap();
            match paced.as_ref() {
                Some(paced) if paced.choice != which => (paced.record.about().clone(), paced.held),
                _ => return,
            }
        };
        let now = Instant::now();
        let (width, height, frames_per_second) = (about.width, about.height, about.frames_per_second);
        let again = held
            .then(|| Choice::parse(&about.pacing).ok())
            .flatten()
            .and_then(|choice| pacing::pacer(Some(&choice), width, height, frames_per_second, now).ok());
        let (pacer, chosen) = match again {
            Some(pacer) => (pacer, about.pacing.clone()),
            None => {
                let (pacer, chosen, _) = self.pacer(width, height, frames_per_second, now);
                (pacer, chosen)
            }
        };
        trace!("pacing: the stream goes on paced by {chosen}");
        let rate = pacer.rate();
        let (repair, repaired_by) = self.repair();
        sink.mends.store(repair.mends, Ordering::SeqCst);
        *sink.spares.lock().unwrap() = (Spares::new(repair.spare), 1.0);
        if repair.mends {
            self.provider.will_mend(sink.capture);
        }
        let record = self.records.begin(
            About {
                pacing: chosen,
                transport: self.transport(),
                repair: Some(repaired_by),
                ..about
            },
            now,
        );
        *sink.pacing.lock().unwrap() = Some(Paced::new(pacer, record, which, held, now));
        sink.record_background();
        sink.aim_for(rate);
        // Looked up first, and let go of: the pacer may answer with probes, and sending
        // those looks the connection up again.
        let connected = self.outbox.direct.lock().unwrap().is_some();
        sink.direct(connected);
        // The pacer that went may have had the stream stopped, with frames left out.
        if sink.waiting_for_keyframe.load(Ordering::SeqCst) {
            sink.ask_to_go_on();
        }
    }

    /// Puts something that happened on the record of the stream being sent, if one is.
    fn note(&self, event: Event) {
        if let Some(sink) = self.sink() {
            sink.note(event);
        }
    }

    /// The one way a capture ends, with `turn` held: also one that ended by itself, which
    /// is not the current one any more but which the provider still keeps. Taking the sink
    /// out is what makes it happen once. Returns whether a window was open until now.
    fn stop_current(&self) -> bool {
        let was_open = self.current.swap(0, Ordering::SeqCst) != 0;
        let sink = self.current_sink.lock().unwrap().take();
        if let Some(sink) = sink {
            self.let_go(&sink);
        }
        was_open
    }

    /// Whether the client is being sent a window, is there, and says nothing of it being out
    /// of sight.
    fn is_streaming(&self, now: Instant) -> bool {
        self.current.load(Ordering::SeqCst) != 0 && !self.is_resting() && self.connection.lock().unwrap().is_there(now)
    }

    /// Lets go of a capture that ended by itself. Not done where that is heard of, which is
    /// on the provider's own thread: stopping may wait for that thread. Nor does it wait for
    /// its turn, which opening a window can take for seconds; it is called again soon.
    fn stop_ended(&self) {
        let Ok(_turn) = self.turn.try_lock() else { return };
        let current = self.current.load(Ordering::SeqCst);
        let has_ended = |sink: &Arc<CaptureSink>| sink.capture != current;
        if self.current_sink.lock().unwrap().as_ref().is_some_and(has_ended) {
            self.stop_current();
        }
    }

    /// The client is done with a capture: what it held down there comes up, while the
    /// provider still knows where that is, and then the capture stops.
    fn let_go(&self, sink: &CaptureSink) {
        self.release(sink);
        sink.stop_sound();
        self.provider.stop(sink.capture);
    }

    /// What the client holds down in a capture comes up.
    fn release(&self, sink: &CaptureSink) {
        let owed = self.held.lock().unwrap().owed();
        for event in owed {
            let _ = self.provider.input(sink.capture, event);
        }
    }

    /// A client that fell silent cannot say any more that a key came up, and its connection
    /// may last for minutes yet. The capture goes on: the client may come back to it. Not
    /// while something else has its turn; it is called again soon.
    fn release_if_gone(&self, now: Instant) {
        let Ok(_turn) = self.turn.try_lock() else { return };
        if self.connection.lock().unwrap().is_there(now) {
            return;
        }
        if let Some(sink) = self.sink() {
            self.release(&sink);
        }
    }

    /// What changes of the sound without anything being said. Not while something else has
    /// its turn, which may be stopping it; it is called again soon.
    fn keep_sound(&self) {
        let Ok(_turn) = self.turn.try_lock() else { return };
        if let Some(sink) = self.sink() {
            sink.keep_sound();
        }
    }

    /// Nobody can see what the client is sent, or somebody can again. The capture goes on:
    /// stopping it would let this machine's display sleep and lock, and starting it again
    /// would bring its window to the front here.
    fn rest(&self, resting: bool) {
        if self.resting.load(Ordering::SeqCst) == resting {
            return;
        }
        let sink = self.sink();
        // Before frames are let through again, so that none is that builds on one left out.
        if let Some(sink) = sink.as_ref().filter(|_| !resting) {
            sink.waiting_for_keyframe.store(true, Ordering::SeqCst);
        }
        self.resting.store(resting, Ordering::SeqCst);
        let Some(sink) = sink else { return };
        sink.aim_again();
        if !resting {
            // Asked for as after a frame that was left out, so that it is asked for again if
            // the answer is left out too, and now, however lately one was asked for before.
            *sink.asked_for_keyframe.lock().unwrap() = None;
            sink.ask_for_keyframe();
        }
    }

    fn is_resting(&self) -> bool {
        self.resting.load(Ordering::SeqCst)
    }

    /// The sink of the capture being sent, if there is one.
    fn sink(&self) -> Option<Arc<CaptureSink>> {
        let sink = self.current_sink.lock().unwrap().clone();
        sink.filter(|sink| sink.capture == self.current.load(Ordering::SeqCst))
    }

    /// Video starts going another way to the client, so what it has from the old way may
    /// not join up with what comes next: the stream goes on from a keyframe.
    /// Tells the pacer of the stream being sent, if one is, whether there is a direct
    /// connection.
    fn direct(&self, connected: bool) {
        if let Some(sink) = self.sink() {
            sink.direct(connected);
        }
    }

    /// What a loss is answered with, and what that is chosen by: the one chosen, or the
    /// default, also when what was chosen cannot be had.
    fn repair(&self) -> (Repair, String) {
        let chosen = self.pacing.repair();
        let chosen = chosen.and_then(|choice| Some((repair::repair(Some(&choice)).ok()?, choice.to_string())));
        chosen.unwrap_or_else(|| (repair::repair(None).expect("the default"), repair::DEFAULT.to_string()))
    }

    /// The transport strategy direct connections are carried with, where there are any.
    fn transport(&self) -> Option<String> {
        self.offers.as_ref().map(|offers| offers.transport())
    }

    fn start_afresh(&self) {
        if let Some(sink) = self.sink() {
            sink.waiting_for_keyframe.store(true, Ordering::SeqCst);
            if !self.is_resting() {
                self.provider.request_keyframe(sink.capture);
            }
        }
    }

    fn handle(&self, message: ClientMessage) {
        // Before it is its turn, which opening a window can take for seconds.
        self.connection.lock().unwrap().heard_otherwise(Instant::now());
        let _turn = self.turn.lock().unwrap();
        let (provider, outbox, current) = (&self.provider, &self.outbox, &self.current);
        match message {
            ClientMessage::List => outbox.control(deeds::list(provider.as_ref()).unwrap_or_else(Refusal::said)),
            ClientMessage::Act {
                window,
                app,
                what,
                sure,
            } => {
                let deed = Deed {
                    window,
                    app,
                    what,
                    sure,
                };
                self.deeds.ask(deed, provider, outbox);
            }
            ClientMessage::Open { window, options } => {
                let is_open = self.sink().is_some_and(|sink| sink.window == window);
                self.stop_current();
                let capture = NEXT_CAPTURE.fetch_add(1, Ordering::SeqCst);
                let (repair, repaired_by) = self.repair();
                let sink = Arc::new_cyclic(|me| CaptureSink {
                    capture,
                    window,
                    current: Arc::clone(current),
                    resting: Arc::clone(&self.resting),
                    // The viewer's manual bitrate takes precedence for this capture.
                    background: options.bitrate.is_none().then(|| Arc::clone(&self.background)),
                    outbox: Arc::clone(outbox),
                    provider: Arc::clone(provider),
                    waiting_for_keyframe: AtomicBool::new(true),
                    asked_for_keyframe: Mutex::new(None),
                    mends: AtomicBool::new(repair.mends),
                    spares: Mutex::new((Spares::new(repair.spare), 1.0)),
                    sound: Mutex::default(),
                    hears_what_is_decoded: AtomicBool::new(false),
                    mends_asked: AtomicU32::new(0),
                    pacing: Mutex::new(None),
                    me: me.clone(),
                });
                let frames_per_second = options.frames_per_second.unwrap_or(30);
                let bitrate = options.bitrate;
                match provider.start(capture, window, options, Arc::clone(&sink) as Arc<dyn FrameSink>) {
                    Ok(picture) => {
                        // As soon as it can be: frames decoded while nothing is lost are
                        // what a loss can be mended from, and the path may never again
                        // carry the keyframe that beginning later would take.
                        if repair.mends {
                            provider.will_mend(capture);
                        }
                        let now = Instant::now();
                        // With a rate the person chose, it is held; without, it is found.
                        let (pacer, chosen, choice) = match bitrate {
                            Some(bitrate) => (
                                pacing::fixed(bitrate, frames_per_second, now),
                                format!("fixed:rate={bitrate}"),
                                self.pacing.current().1,
                            ),
                            None => self.pacer(picture.width, picture.height, frames_per_second, now),
                        };
                        let record = self.records.begin(
                            About {
                                yonda_record: yonda_protocol::record::VERSION,
                                yonda: env!("CARGO_PKG_VERSION").to_string(),
                                pacing: chosen,
                                transport: self.transport(),
                                repair: Some(repaired_by),
                                width: picture.width,
                                height: picture.height,
                                frames_per_second,
                            },
                            now,
                        );
                        sink.aim_for(pacer.rate());
                        *sink.pacing.lock().unwrap() = Some(Paced::new(pacer, record, choice, bitrate.is_some(), now));
                        sink.record_background();
                        *self.current_sink.lock().unwrap() = Some(Arc::clone(&sink));
                        // Announce the stream before letting its frames through, then ask for
                        // a keyframe in case the first one was produced before that.
                        outbox.control(ServerMessage::Opened {
                            window,
                            width: picture.width,
                            height: picture.height,
                            codec: picture.codec,
                            stream: Some(capture as u8),
                        });
                        current.store(capture, Ordering::SeqCst);
                        // Once the stream is the current one: a pacer may answer with
                        // probes, which are sent only for the stream that is.
                        let connected = outbox.direct.lock().unwrap().is_some();
                        sink.direct(connected);
                        if !self.is_resting() {
                            provider.request_keyframe(capture);
                        }
                        if let Some(wanted) = *self.hears.lock().unwrap() {
                            sink.hear(wanted);
                        }
                        if !is_open {
                            provider.come_forward(capture);
                        }
                    }
                    Err(refusal) => outbox.control(refusal.said()),
                }
            }
            ClientMessage::Close => {
                if self.stop_current() {
                    outbox.control(ServerMessage::Closed {
                        reason: "closed".to_string(),
                    });
                }
            }
            ClientMessage::Here => self.connection.lock().unwrap().heard(Instant::now()),
            ClientMessage::Input { event } => {
                let capture = current.load(Ordering::SeqCst);
                if capture == 0 {
                    return;
                }
                let (copies, pastes) = (copying::may_copy(&event), matches!(event, InputEvent::Clipboard { .. }));
                if copies {
                    self.copying.begin(provider.as_ref());
                }
                // A clipboard can be large, and nothing of it is held.
                let done = (!pastes).then(|| event.clone());
                match provider.input(capture, event) {
                    Ok(()) => {
                        if let Some(done) = done {
                            self.held.lock().unwrap().saw(&done);
                        }
                    }
                    Err(refusal) => outbox.control(refusal.said()),
                }
                if copies {
                    copying::watch(&self.copying, provider, outbox);
                }
                if pastes {
                    self.copying.seen(provider.as_ref());
                }
            }
            ClientMessage::Keyframe { mend } => {
                let capture = current.load(Ordering::SeqCst);
                // At rest there is nothing to go on with, and waking begins with one.
                if capture != 0 && !self.is_resting() {
                    self.note(Event::KeyframeAsked {});
                    // Frames lost on the way can be mended; a decoder that could make
                    // nothing of what it was given needs a keyframe and no less.
                    match self.sink().filter(|_| mend) {
                        Some(sink) => sink.ask_to_go_on(),
                        None => provider.request_keyframe(capture),
                    }
                }
            }
            ClientMessage::Shown { timestamp_us } => {
                if let Some(sink) = self.sink() {
                    sink.settle(|pacer, now| pacer.shown(timestamp_us, now));
                }
            }
            ClientMessage::Rest { resting } => self.rest(resting),
            ClientMessage::Background { bitrate } => {
                let limit = bitrate.map_or(0, |bits| bits.clamp(250_000, 4_000_000));
                if self.background.swap(limit, Ordering::SeqCst) != limit
                    && let Some(sink) = self.sink()
                    && sink.background.is_some()
                {
                    sink.note(Event::Background { bitrate: limit });
                    sink.aim_again();
                }
            }
            ClientMessage::Hear { codecs } => {
                let wanted = codecs.iter().any(|codec| codec == OPUS);
                *self.hears.lock().unwrap() = Some(wanted);
                if let Some(sink) = self.sink() {
                    sink.hear(wanted);
                }
            }
            // Only the first thing said on a direct connection, where it is dealt with.
            ClientMessage::Direct { .. } => {}
            ClientMessage::Arrived {
                timestamp_us,
                at_us,
                decoded,
            } => {
                if let Some(sink) = self.sink() {
                    if decoded {
                        sink.decoded(timestamp_us);
                    }
                    sink.settle(|pacer, now| pacer.arrived(timestamp_us, at_us, now));
                }
            }
            ClientMessage::Incomplete {
                timestamp_us,
                received,
                pieces,
                gaps,
            } => {
                if let Some(sink) = self.sink() {
                    if received > 0 {
                        sink.spares.lock().unwrap().0.failed();
                    }
                    sink.settle(|pacer, now| pacer.incomplete(timestamp_us, received, pieces, now));
                    // Which pieces, for the record: no pacer goes by it.
                    if let (Some(timestamp_us), false) = (timestamp_us, gaps.is_empty()) {
                        sink.note(Event::Gaps {
                            timestamp_us,
                            runs: gaps,
                        });
                    }
                }
            }
            ClientMessage::Probed { cluster, index, at_us } => {
                if let Some(sink) = self.sink() {
                    sink.settle(|pacer, now| pacer.probe_arrived(cluster, index, at_us, now));
                }
            }
            ClientMessage::Report { back } => outbox.control(ServerMessage::Report {
                record: self.records.text(back as usize),
            }),
            ClientMessage::Choose {
                pacing,
                transport,
                repair,
            } => {
                let mut problems = Vec::new();
                if let Some(pacing) = pacing {
                    let chosen = Choice::parse(&pacing).and_then(|choice| self.pacing.choose(choice));
                    trace!("pacing: asked for {pacing}: {chosen:?}");
                    problems.extend(chosen.err());
                }
                if let Some(transport) = transport {
                    let chosen = match &self.offers {
                        Some(offers) => Choice::parse(&transport).and_then(|choice| offers.choose(&choice)),
                        None => Err("this host offers no direct connection, so there is no transport to choose".into()),
                    };
                    trace!("transport: asked for {transport}: {chosen:?}");
                    match chosen {
                        // Streams begin afresh, so that a record is of one combination.
                        Ok(()) => self.pacing.again(),
                        Err(problem) => problems.push(problem),
                    }
                }
                if let Some(repair) = repair {
                    let chosen = Choice::parse(&repair).and_then(|choice| self.pacing.choose_repair(choice));
                    trace!("repair: asked for {repair}: {chosen:?}");
                    problems.extend(chosen.err());
                }
                let pacing = self.pacing.current().0;
                outbox.control(ServerMessage::Chosen {
                    pacing: pacing.map_or_else(|| DEFAULT_PACING.to_string(), |choice| choice.to_string()),
                    transport: self.transport(),
                    repair: Some(self.repair().1),
                    problem: (!problems.is_empty()).then(|| problems.join("; ")),
                });
            }
        }
    }
}

/// What a stream is paced by when nothing was chosen.
const DEFAULT_PACING: &str = "steps";

/// The pacing strategy a host's streams use, which can be chosen again while it runs.
///
/// Sessions given the same one follow the same choice: a stream begun before a choice is
/// given the new pacer where it stands, unless the person watching it holds its rate.
/// It also counts the times a transport strategy was chosen, which a stream answers in
/// the same way: by beginning afresh.
/// Nothing keeps a choice past the program: started again, a host paces by what it is
/// started with.
#[derive(Default)]
pub struct Chosen {
    /// The choice, none for the default, and how many have been made.
    made: Mutex<(Option<Choice>, u64)>,
    /// What a loss is answered with (see [`repair::strategies`]), none for the default.
    /// Chosen again, streams begin afresh for it as for the others.
    repair: Mutex<Option<Choice>>,
}

impl Chosen {
    pub fn new(choice: Option<Choice>) -> Arc<Self> {
        Self::with(choice, None)
    }

    /// With the pacing strategy and the repair to use instead of the default ones.
    pub fn with(pacing: Option<Choice>, repair: Option<Choice>) -> Arc<Self> {
        Arc::new(Chosen {
            made: Mutex::new((pacing, 0)),
            repair: Mutex::new(repair),
        })
    }

    fn repair(&self) -> Option<Choice> {
        self.repair.lock().unwrap().clone()
    }

    /// Chooses what a loss is answered with, if there is such a strategy.
    fn choose_repair(&self, choice: Choice) -> Result<(), String> {
        repair::repair(Some(&choice))?;
        *self.repair.lock().unwrap() = Some(choice);
        self.again();
        Ok(())
    }

    fn current(&self) -> (Option<Choice>, u64) {
        self.made.lock().unwrap().clone()
    }

    /// Something else was chosen that streams are to begin afresh for.
    fn again(&self) {
        self.made.lock().unwrap().1 += 1;
    }

    /// Chooses `choice`, if there is such a strategy and it can be set so.
    fn choose(&self, choice: Choice) -> Result<(), String> {
        pacing::pacer(Some(&choice), 1280, 800, 30, Instant::now())?;
        let mut made = self.made.lock().unwrap();
        *made = (Some(choice), made.1 + 1);
        Ok(())
    }
}

/// What one client's session is served with, beyond the provider.
#[derive(Clone, Default)]
pub struct Serving {
    /// Where the client is offered a direct connection for the video, and for what it says
    /// about the video and does to the window. Without one, everything stays on the
    /// connection it came in on.
    pub direct: Option<Arc<dyn Offers>>,
    /// The pacing strategy to use instead of the default one (see [`pacing::strategies`]),
    /// and where a client's choice of another is kept. One for every client of a host, so
    /// that a choice made on one connection reaches the streams of the others.
    pub pacing: Arc<Chosen>,
    /// This machine's name, for the greeting a client sees.
    pub hostname: Option<String>,
    /// Where the record of each stream is kept. Sessions given the same one can each ask
    /// for what the others' streams did, which is how a record is fetched while its stream
    /// still runs.
    pub records: Arc<Records>,
    /// Told when this client begins to be sent a window, and when that is over, however it
    /// ends, or nobody can see it there. Up to a quarter of a second late. One that is
    /// [no longer heard](Connection) is taken to look at nothing.
    pub on_streaming: Option<Arc<dyn Fn(bool) + Send + Sync>>,
}

/// Serves one client until it disconnects. `reader` and `writer` are the two directions of
/// its connection, whatever carries them.
///
/// Seam (entry): a platform hands over each client's connection as a reader and a writer, with what
/// the session is to be served with ([`Serving`]).
pub fn serve(
    provider: Arc<dyn WindowProvider>,
    mut reader: impl Read,
    writer: impl Write + Send + 'static,
    serving: Serving,
) {
    let listener = serving.direct;
    let (sender, receiver) = channel();
    let queued_frames = Arc::new(AtomicUsize::new(0));
    let sound = Arc::new(Waiting::default());
    let outbox = Arc::new(Outbox {
        queue: Mutex::new(Some(sender)),
        queued_frames: Arc::clone(&queued_frames),
        sound: Arc::clone(&sound),
        direct: Mutex::new(None),
    });
    // The writing thread must not hold the queue's sending end, or it would wait for itself.
    let writing = std::thread::spawn(move || write_all(receiver, writer, &queued_frames, &sound));
    outbox.control(ServerMessage::Hello {
        version: PROTOCOL_VERSION,
        hostname: serving.hostname,
    });

    let session = Arc::new(Session {
        provider,
        outbox: Arc::clone(&outbox),
        current: Arc::new(AtomicU64::new(0)),
        current_sink: Mutex::new(None),
        connection: Mutex::default(),
        resting: Arc::default(),
        background: Arc::default(),
        hears: Mutex::default(),
        turn: Mutex::new(()),
        pacing: serving.pacing,
        offers: listener.clone(),
        records: serving.records,
        copying: Arc::default(),
        held: Mutex::default(),
        deeds: Deeds::default(),
    });
    // Pacing has to go on when nothing else happens: no frames, because the picture is not
    // changing or sending is stopped, and no reports, because nothing is arriving.
    let finished = Arc::new(AtomicBool::new(false));
    let pulse = {
        let (session, finished) = (Arc::clone(&session), Arc::clone(&finished));
        // Looked at here, and not said where a window is opened and closed: it also ends
        // without the client, and whatever ends it has to count.
        let mut was_streaming = false;
        let mut tell_streaming = move |is_streaming| {
            if was_streaming != is_streaming
                && let Some(on_streaming) = &serving.on_streaming
            {
                on_streaming(is_streaming);
            }
            was_streaming = is_streaming;
        };
        std::thread::spawn(move || {
            let mut beats = 0u32;
            // Which direct connection's record has been written out, and up to where.
            let mut written: (usize, Option<u64>) = (0, None);
            while !finished.load(Ordering::SeqCst) {
                std::thread::park_timeout(Duration::from_millis(250));
                tell_streaming(session.is_streaming(Instant::now()));
                session.stop_ended();
                session.release_if_gone(Instant::now());
                let Some(sink) = session.sink() else { continue };
                session.follow_choice(&sink);
                let stopped = sink.settle(|_, _| None);
                session.keep_sound();
                // A keyframe that was left out too has to be asked for again, once there
                // has been time for the connection to take it.
                if !stopped
                    && sink.waiting_for_keyframe.load(Ordering::SeqCst)
                    && sink.asked_for_keyframe.lock().unwrap().is_some()
                {
                    sink.ask_for_keyframe();
                }
                beats += 1;
                let link = session.outbox.direct.lock().unwrap().clone();
                if let Some(link) = link.filter(|_| beats.is_multiple_of(4)) {
                    let path = link.path();
                    trace!(
                        "direct: round trip {:?}, window {} bytes, lost {} of {} packets",
                        path.round_trip, path.window, path.lost_packets, path.sent_packets
                    );
                    // What the path did since, a twentieth of a second at a time: bytes
                    // sent, acknowledged and lost, and how long acknowledgement took.
                    let which = Arc::as_ptr(&link).cast::<()>() as usize;
                    if written.0 != which {
                        written = (which, None);
                    }
                    // When the link's times count from, on the stream's clock: before the
                    // stream began, if the link is the older of the two.
                    let record = sink.record();
                    let link_began_us = record.as_ref().map(|record| {
                        record.us(Instant::now()) as i128 - link.age().as_micros().min(i64::MAX as u128) as i128
                    });
                    for span in link.record(written.1) {
                        trace!(
                            "link: at {} sent {} acknowledged {} lost {} took {} to {} us, window {} in flight {}",
                            span.at_ms,
                            span.sent,
                            span.acknowledged,
                            span.lost,
                            span.quickest_us,
                            span.slowest_us,
                            span.window,
                            span.in_flight
                        );
                        written.1 = Some(span.at_ms);
                        if let (Some(record), Some(began_us)) = (&record, link_began_us)
                            && let Ok(us) = u64::try_from(began_us + i128::from(span.at_ms) * 1000)
                        {
                            record.note_at(us, Event::Path(span));
                        }
                    }
                }
            }
            tell_streaming(false);
        })
    };

    let offer = listener
        .as_ref()
        .and_then(|listener| Some((listener, listener.offer().ok()?)));
    let mut token = None;
    let mut direct = None;
    if let Some((listener, (offered, links))) = offer {
        outbox.control(ServerMessage::Direct {
            port: listener.port(),
            certificate: listener.certificate(),
            token: offered.clone(),
        });
        token = Some(offered);
        let session = Arc::clone(&session);
        direct = Some(std::thread::spawn(move || {
            // Each time the client takes the offer, until the offer is withdrawn. It takes
            // it again when the connection it had is lost, and that one may not have been
            // found out to be gone here yet: the newer one is the one to use.
            for link in links {
                let Some(messages) = link.messages() else { continue };
                trace!("direct: connected");
                if let Some(before) = session.outbox.direct.lock().unwrap().replace(Arc::clone(&link)) {
                    before.close();
                }
                session.direct(true);
                session.start_afresh();
                let session = Arc::clone(&session);
                std::thread::spawn(move || {
                    for message in messages {
                        session.handle(message);
                    }
                    trace!("direct: ended");
                    let mut current = session.outbox.direct.lock().unwrap();
                    if current
                        .as_ref()
                        .is_some_and(|current| std::ptr::addr_eq(Arc::as_ptr(current), Arc::as_ptr(&link)))
                    {
                        current.take();
                        drop(current);
                        session.direct(false);
                        session.start_afresh();
                    }
                });
            }
        }));
    }

    while let Ok(Some((kind, payload))) = read_frame(&mut reader) {
        if kind == FRAME_CONTROL
            && let Some(message) = ClientMessage::decode(&payload)
        {
            session.handle(message);
        }
    }

    {
        // The direct connection may still be handing over something the client said.
        let _turn = session.turn.lock().unwrap();
        session.stop_current();
    }
    finished.store(true, Ordering::SeqCst);
    pulse.thread().unpark();
    let _ = pulse.join();
    if let (Some(listener), Some(token)) = (&listener, &token) {
        listener.withdraw(token);
    }
    if let Some(link) = outbox.direct.lock().unwrap().take() {
        link.close();
    }
    if let Some(direct) = direct {
        let _ = direct.join();
    }
    outbox.close();
    let _ = writing.join();
}

fn write_all(receiver: Receiver<Outgoing>, writer: impl Write, queued_frames: &AtomicUsize, sound: &Waiting) {
    let mut writer = BufWriter::with_capacity(256 * 1024, writer);
    let write_sound = |writer: &mut BufWriter<_>, told: bool| {
        let mut packets = sound.take(told).into_iter();
        packets.try_for_each(|(stream, packet)| write_frame(writer, FRAME_SOUND, &packet.encode(stream)))
    };
    for outgoing in receiver {
        let written = match outgoing {
            Outgoing::Control(message) => write_frame(&mut writer, FRAME_CONTROL, &message.encode()),
            Outgoing::Sound => write_sound(&mut writer, true),
            Outgoing::Video(frame) => {
                let result = write_sound(&mut writer, false)
                    .and_then(|()| write_frame(&mut writer, FRAME_VIDEO, &frame.encode()));
                queued_frames.fetch_sub(1, Ordering::SeqCst);
                result
            }
        };
        if written.and_then(|()| writer.flush()).is_err() {
            return;
        }
    }
}

#[cfg(all(test, unix))]
mod tests;
