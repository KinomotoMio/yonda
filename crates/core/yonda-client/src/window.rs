//! The client side of the window channel: one connection to a host, over which windows are
//! listed, one is watched, and input is sent back.
//!
//! Decoding and showing the video, and turning a person's gestures into [`InputEvent`]s, is
//! the app's part. This is everything between the app and the host, whatever carries it:
//! a two-way byte stream, and beside it a [`Shortcut`] for what must not wait, when there
//! is one. Making those is a transport's part (see `connect`).

use std::convert::Infallible;
use std::io::{self, Read, Write};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use yonda_protocol::attach::{
    ActCame, CaptureOptions, ClientMessage, Clipboard, FRAME_CONTROL, FRAME_SOUND, FRAME_VIDEO, InputEvent,
    ServerMessage, VideoFrame, WindowInfo, read_frame, refusal, write_frame,
};
use yonda_protocol::datagram::Arrival;
pub use yonda_protocol::playout::Turn;
use yonda_protocol::sound::{OPUS, SoundPacket};

use crate::hearing::Hearing;

use crate::session::SIGN_OF_LIFE_EVERY;
use crate::trouble::Trouble;

/// The evidence available when a window channel ends unexpectedly.
/// The display message is kept separately so callers never need to parse it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionFailureKind {
    /// The remote command could not be run. The app may still be installed.
    HelperUnavailable,
    Transport,
    ChannelRead,
    HostClosed,
    /// The host answered that it will not show its windows, and says why.
    Refused,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionFailure {
    pub kind: ConnectionFailureKind,
    pub message: String,
    /// What stood in the way, if whoever carries the connection can tell.
    pub trouble: Option<Trouble>,
    /// What the host said with it, as with [`WindowObserver::failed`].
    pub code: Option<String>,
}

impl ConnectionFailure {
    fn at_end(ended_here: bool, transport: Option<Self>, end: End) -> Option<Self> {
        if ended_here {
            return None;
        }
        // The transport only knows that the host's side ended with an error.
        if let Some((message, code)) = end.refused {
            return Some(Self {
                kind: ConnectionFailureKind::Refused,
                message,
                trouble: None,
                code,
            });
        }
        // A transport can report the cause of a truncated final frame.
        if transport.is_some() {
            return transport;
        }
        Some(match end.broken {
            Some(message) => Self {
                kind: ConnectionFailureKind::ChannelRead,
                message,
                trouble: None,
                code: None,
            },
            None => Self {
                kind: ConnectionFailureKind::HostClosed,
                message: "the host closed the connection".to_string(),
                trouble: None,
                code: None,
            },
        })
    }
}

/// How the host's side of the channel came to its end.
#[derive(Default)]
struct End {
    /// What the host objected to before it ever said hello.
    refused: Option<(String, Option<String>)>,
    broken: Option<String>,
}

/// What the app is told. Called from the connection's reading thread, in the order things
/// arrived.
///
/// Seam (platform): decoding, drawing and reacting, implemented once for each platform.
pub trait WindowObserver: Send + Sync {
    /// The host answered. Nothing else is reported before this.
    fn connected(&self, hostname: Option<String>);
    fn windows(&self, windows: Vec<WindowInfo>);
    /// Whether the host's screen is locked or shows another person's session, so that its
    /// windows cannot be used. Said before each `windows`, by a host that can tell.
    fn locked(&self, is_locked: bool) {
        let _ = is_locked;
    }
    /// Frames for `window` follow, `width` × `height` pixels, starting with a keyframe.
    fn opened(&self, window: u32, width: u32, height: u32, codec: String);
    fn frame(&self, frame: VideoFrame);
    /// The window's stream ended; the connection is still usable.
    fn closed(&self, reason: String);
    /// The person copied this in the window they are shown.
    fn copied(&self, clipboard: Clipboard) {
        let _ = clipboard;
    }
    /// A request could not be carried out; the connection is still usable. `code` is one of
    /// those in `yonda_protocol::attach::refusal`, or one of a later version, where the host
    /// says more than its `message`.
    fn failed(&self, message: String, code: Option<String>);
    /// The connection is gone. `failure` is `None` when this side ended it.
    fn disconnected(&self, failure: Option<ConnectionFailure>);
    /// How the stream is doing: how long frames take to be shown, and the bits and frames a
    /// second the host is aiming for. A `steady` host sends this every second whatever
    /// happens, so hearing nothing from it for a few seconds means the connection has
    /// stopped carrying; an older one only answers calls to `shown`.
    fn stats(&self, steady: bool, delay_ms: u32, bitrate: u32, sent_bitrate: u32, frames_per_second: u32) {
        let _ = (steady, delay_ms, bitrate, sent_bitrate, frames_per_second);
    }
    /// What the host paces its streams by, carries its direct connections with and answers
    /// a loss with, after [`WindowClient::choose`]; no `transport` from a host that offers
    /// no such connection, and neither that nor `repair` from one that cannot say. With a
    /// `problem`, something asked for could not be had.
    fn chosen(&self, pacing: String, transport: Option<String>, repair: Option<String>, problem: Option<String>) {
        let _ = (pacing, transport, repair, problem);
    }
    /// The record asked for with [`WindowClient::report`], as text to be kept as it is
    /// (`yonda_protocol::record`); `None` if the host has sent no such stream.
    fn report(&self, record: Option<String>) {
        let _ = record;
    }
    /// Whether the sound of the open window comes, for a client that said what it would hear
    /// ([`WindowClient::hear`]): after each window is open, when it said so, and when it
    /// ends. With a `problem` it was wanted and cannot be had. A host from before sound never
    /// says this.
    fn hears(&self, can: bool, problem: Option<String>) {
        let _ = (can, problem);
    }
    /// What came of [`WindowClient::act`]. After something was closed the windows follow anew.
    /// `message` says why, or with [`ActCame::Agent`] which agents are at work there.
    fn acted(&self, window: u32, what: String, came: ActCame, message: Option<String>) {
        let _ = (window, what, came, message);
    }
    /// There is something to play after there was nothing: [`WindowClient::next_sound`] is to
    /// be asked again. May come from another thread than the rest.
    fn audible(&self) {}
}

/// A second way to the host, beside the connection it was reached on: one where nothing
/// waits behind anything else. What must not be late goes this way while it is there.
///
/// Seam (technology): implemented by whatever carries such a connection (QUIC, in `yonda-direct`).
pub trait Shortcut: Send + Sync {
    /// `false` if the message could not go this way, and has to go the other.
    fn send(&self, message: &ClientMessage) -> bool;
}

/// What a host said about the direct connection it offers (`ServerMessage::Direct`).
#[derive(Clone)]
pub struct Offer {
    pub port: u16,
    pub certificate: String,
    pub token: String,
}

/// Takes a host up on its offer, if this client can get there. What arrives that way is to
/// be handed to [`WindowClient::arrived`]. May take a few seconds; runs on its own thread,
/// and is tried again while there is no direct connection: it may fail on a network that
/// has only just come up, and one that was made is lost when the network changes.
///
/// Seam (technology): made by whatever carries such a connection (QUIC, in `yonda-direct`).
pub type Connector =
    Arc<dyn Fn(Offer, &Arc<WindowClient>, Arc<dyn WindowObserver>) -> Option<Box<dyn Shortcut>> + Send + Sync>;

/// Frames that came in datagrams, which do not keep their place among the messages that say
/// which window is open: each carries the number of the stream it belongs to.
#[derive(Default)]
struct Streams {
    /// The stream the app has been told about.
    current: Option<u8>,
    /// Frames of a stream the app has not been told about yet.
    held: Vec<(u8, VideoFrame)>,
}

/// More frames than this held for a window that is never announced are not kept.
const MOST_HELD: usize = 120;
/// A keyframe asked for is not asked for again before there has been time for it to come.
const KEYFRAME_PATIENCE: Duration = Duration::from_millis(300);

/// One connection to a host's windows.
pub struct WindowClient {
    writer: Mutex<Option<Box<dyn Write + Send>>>,
    shortcut: Mutex<Option<Box<dyn Shortcut>>>,
    streams: Mutex<Streams>,
    hearing: Mutex<Hearing>,
    asked_for_keyframe: Mutex<Option<Instant>>,
    /// Where this side's clock starts: what the host is told of arrivals counts from here.
    began: Instant,
}

impl WindowClient {
    /// Runs the channel over an existing two-way byte stream. Dropping `writer` must close
    /// that direction, which is how the host learns this side is done. `finish` is called
    /// once the host's side has closed, and says why if the transport knows. With a
    /// `connector`, the host is taken up on a direct connection if it offers one.
    ///
    /// Seam (entry): a platform hands over the connection to the host as a reader and a writer.
    pub fn over(
        reader: impl Read + Send + 'static,
        writer: impl Write + Send + 'static,
        observer: Arc<dyn WindowObserver>,
        finish: impl FnOnce() -> Option<ConnectionFailure> + Send + 'static,
        connector: Option<Connector>,
    ) -> Arc<Self> {
        let client = Arc::new(WindowClient {
            writer: Mutex::new(Some(Box::new(writer))),
            shortcut: Mutex::new(None),
            streams: Mutex::default(),
            hearing: Mutex::default(),
            asked_for_keyframe: Mutex::new(None),
            began: Instant::now(),
        });
        let reading = Arc::clone(&client);
        std::thread::spawn(move || {
            let end = read_all(reader, &observer, &reading, connector);
            reading.shortcut.lock().unwrap().take();
            let ended_here = reading.writer.lock().unwrap().take().is_none();
            observer.disconnected(ConnectionFailure::at_end(ended_here, finish(), end));
        });
        client
    }

    pub fn list(&self) -> io::Result<()> {
        self.send(&ClientMessage::List)
    }

    /// Starts receiving `window`, replacing the one being received, if any.
    pub fn open(&self, window: u32, options: CaptureOptions) -> io::Result<()> {
        self.send(&ClientMessage::Open { window, options })
    }

    pub fn close_window(&self) -> io::Result<()> {
        self.send(&ClientMessage::Close)
    }

    /// Have the host do one of its [`WindowInfo::deeds`] to a window, open here or not. `app` is
    /// the application it was seen to belong to ([`WindowInfo::application`]), and `sure` that
    /// the person wants it although an agent is at work there. The observer hears `acted` some
    /// seconds later; from a host that does not know this, which offers no deeds, nothing.
    pub fn act(&self, window: u32, app: &str, what: &str, sure: bool) -> io::Result<()> {
        self.send(&ClientMessage::Act {
            window,
            app: app.to_string(),
            what: what.to_string(),
            sure,
        })
    }

    pub fn input(&self, event: InputEvent) -> io::Result<()> {
        self.send(&ClientMessage::Input { event })
    }

    /// Ask for a frame a decoder can start from, after failing to decode some: nothing
    /// built on what this side has will do. (Frames lost on the way are asked after here,
    /// where a frame that mends will do.)
    pub fn request_keyframe(&self) -> io::Result<()> {
        self.send(&ClientMessage::Keyframe { mend: false })
    }

    /// Tell the host that frames were lost on the way and this side cannot go on from what
    /// it has: a frame that mends will do. Said by itself when datagrams go missing; this
    /// is for a client that finds out some other way, or that checks what a host answers.
    pub fn lost_frames(&self) -> io::Result<()> {
        self.send(&ClientMessage::Keyframe { mend: true })
    }

    /// Tell the host that the frame carrying `timestamp_us` has been shown. This is what the
    /// host paces the stream by; without it the stream stays at a modest fixed rate.
    pub fn shown(&self, timestamp_us: u64) -> io::Result<()> {
        self.send(&ClientMessage::Shown { timestamp_us })
    }

    /// Tell the host that nobody can see the picture, or that somebody can again. It sends
    /// none meanwhile, also of a window opened later on this connection; one that does not
    /// know this goes on sending.
    pub fn rest(&self, resting: bool) -> io::Result<()> {
        self.send(&ClientMessage::Rest { resting })
    }

    /// Share capacity with the window in use. None restores independent pacing.
    pub fn background(&self, bitrate: Option<u32>) -> io::Result<()> {
        self.send(&ClientMessage::Background { bitrate })
    }

    /// Tell the host whether to send what sounds in the window that is open, also in ones
    /// opened later on this connection. The observer hears `hears`; from a host that does not
    /// know this, nothing.
    pub fn hear(&self, on: bool) -> io::Result<()> {
        let codecs = on.then(|| OPUS.to_string()).into_iter().collect();
        self.send(&ClientMessage::Hear { codecs })
    }

    /// The next 20 ms of sound, to be asked for when what came of the last is about to have
    /// been played, and a few milliseconds after a `Rest`. The observer hears `audible` when
    /// it is worth beginning to ask.
    ///
    /// Seam (entry): what plays sound asks for it at its own speed.
    pub fn next_sound(&self) -> Turn {
        self.hearing.lock().unwrap().next(self.now_us())
    }

    fn now_us(&self) -> u64 {
        self.began.elapsed().as_micros().min(u128::from(u64::MAX)) as u64
    }

    fn sound_arrived(&self, stream: u8, packets: Vec<SoundPacket>, observer: &dyn WindowObserver) {
        let is_first = self.hearing.lock().unwrap().arrived(stream, packets, self.now_us());
        if is_first {
            observer.audible();
        }
    }

    /// Ask for the record of the latest stream the host sent, to this client or to another,
    /// or of the one `back` streams before it. The observer hears `report`; from a host
    /// that keeps no records, nothing.
    pub fn report(&self, back: u32) -> io::Result<()> {
        self.send(&ClientMessage::Report { back })
    }

    /// Have the host pace its streams by `pacing`, carry its direct connections with
    /// `transport`, or answer a loss with `repair`, from now until it is started again,
    /// running ones included; without any, ask what it uses. The observer hears `chosen`;
    /// from a host that does not know this it hears nothing.
    pub fn choose(&self, pacing: Option<String>, transport: Option<String>, repair: Option<String>) -> io::Result<()> {
        self.send(&ClientMessage::Choose {
            pacing,
            transport,
            repair,
        })
    }

    /// Ends the connection. The observer hears `disconnected(None)` once the host has let go.
    pub fn disconnect(&self) {
        self.shortcut.lock().unwrap().take();
        self.writer.lock().unwrap().take();
    }

    /// The direct connection is gone: everything goes the first way again.
    pub fn lost_shortcut(&self) {
        self.shortcut.lock().unwrap().take();
    }

    /// Tells the host that a frame has arrived whole, and when by this side's clock.
    /// `decoded`: it is handed on to be decoded, which a frame that builds on one that
    /// never arrived is not.
    fn tell_arrived(&self, timestamp_us: u64, decoded: bool) {
        let at_us = self.now_us();
        let _ = self.send(&ClientMessage::Arrived {
            timestamp_us,
            at_us,
            decoded,
        });
    }

    /// Something came of a datagram on the direct connection.
    pub fn arrived(&self, arrival: Arrival, observer: &dyn WindowObserver) {
        match arrival {
            Arrival::Frame { stream, frame } => {
                self.tell_arrived(frame.timestamp_us, true);
                // Held while handing on, so that a window being announced on the other
                // thread does not slip in between its frames.
                let mut streams = self.streams.lock().unwrap();
                if streams.current == Some(stream) {
                    observer.frame(frame);
                } else {
                    if streams.held.len() >= MOST_HELD || streams.held.first().is_some_and(|(held, _)| *held != stream)
                    {
                        streams.held.clear();
                    }
                    streams.held.push((stream, frame));
                }
            }
            // It got here, which is what the host paces by, though there is nothing to show.
            Arrival::Unusable { timestamp_us, .. } => {
                self.tell_arrived(timestamp_us, false);
                let _ = self.shown(timestamp_us);
            }
            // What kind of loss the path has, for the host to keep on record.
            Arrival::Incomplete {
                timestamp_us,
                received,
                pieces,
                gaps,
            } => {
                let _ = self.send(&ClientMessage::Incomplete {
                    timestamp_us,
                    received,
                    pieces,
                    gaps,
                });
            }
            // How fast a probe's datagrams arrive is what the host sent them to find out.
            Arrival::Probe { cluster, index, .. } => {
                let _ = self.send(&ClientMessage::Probed {
                    cluster,
                    index,
                    at_us: self.now_us(),
                });
            }
            Arrival::Sound { stream, packets } => self.sound_arrived(stream, packets, observer),
            Arrival::Missing => {
                let mut asked = self.asked_for_keyframe.lock().unwrap();
                if asked.is_none_or(|when| when.elapsed() >= KEYFRAME_PATIENCE) {
                    *asked = Some(Instant::now());
                    drop(asked);
                    // Lost on the way: a frame built on what did arrive will do.
                    let _ = self.send(&ClientMessage::Keyframe { mend: true });
                }
            }
        }
    }

    /// The app is being told that `stream` is what it is watching now.
    fn announce(&self, stream: Option<u8>, observer: &dyn WindowObserver) {
        self.hearing.lock().unwrap().follow(stream);
        let mut streams = self.streams.lock().unwrap();
        streams.current = stream;
        for (held, frame) in std::mem::take(&mut streams.held) {
            if Some(held) == stream {
                observer.frame(frame);
            }
        }
    }

    /// Tells the host that this side is there. `false` once that cannot be said. Why the
    /// connection ended is for its reading side to find out, so nothing is concluded here.
    fn give_sign(&self) -> bool {
        let mut writer = self.writer.lock().unwrap();
        writer.as_mut().is_some_and(|stream| {
            write_frame(stream, FRAME_CONTROL, &ClientMessage::Here.encode())
                .and_then(|()| stream.flush())
                .is_ok()
        })
    }

    fn send(&self, message: &ClientMessage) -> io::Result<()> {
        // What says how the stream is doing, and what the person does to the window, must
        // not wait behind anything. Everything else is rare and must not be lost, and what
        // is said of a window must not overtake the asking for it.
        if matches!(
            message,
            ClientMessage::Input { .. }
                | ClientMessage::Shown { .. }
                | ClientMessage::Keyframe { .. }
                | ClientMessage::Arrived { .. }
                | ClientMessage::Incomplete { .. }
                | ClientMessage::Probed { .. }
        ) && self
            .shortcut
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|shortcut| shortcut.send(message))
        {
            return Ok(());
        }
        let mut writer = self.writer.lock().unwrap();
        let Some(stream) = writer.as_mut() else {
            return Err(io::Error::new(io::ErrorKind::NotConnected, "not connected"));
        };
        let sent = write_frame(stream, FRAME_CONTROL, &message.encode()).and_then(|()| stream.flush());
        if sent.is_err() {
            *writer = None;
        }
        sent
    }
}

/// How long after a direct connection could not be made it is tried again: at first, and
/// at most.
const RETRY: Duration = Duration::from_secs(2);
const RETRY_MOST: Duration = Duration::from_secs(30);

/// Sees to it that there is a direct connection for as long as this side is connected:
/// makes one, and another when that is lost.
fn keep_shortcut(client: &Arc<WindowClient>, offer: &Offer, connector: &Connector, observer: &Arc<dyn WindowObserver>) {
    let connected = || client.writer.lock().unwrap().is_some();
    let mut wait = RETRY;
    while connected() {
        if client.shortcut.lock().unwrap().is_some() {
            wait = RETRY;
        } else if let Some(shortcut) = connector(offer.clone(), client, Arc::clone(observer)) {
            // Not if this side hung up while that was going on.
            if connected() {
                *client.shortcut.lock().unwrap() = Some(shortcut);
            }
            wait = RETRY;
        } else {
            wait = (wait * 2).min(RETRY_MOST);
        }
        // In short steps, so as not to outlast the connection by much.
        let until = Instant::now() + wait;
        while connected() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(250));
        }
    }
}

/// Tells the host that this side is there, at once and then `every` so often, until what is
/// returned is dropped or nothing takes it any more.
fn give_signs(client: &Arc<WindowClient>, every: Duration) -> Sender<Infallible> {
    let (going_on, over) = channel();
    let client = Arc::clone(client);
    std::thread::spawn(
        move || {
            while client.give_sign() && over.recv_timeout(every) == Err(RecvTimeoutError::Timeout) {}
        },
    );
    going_on
}

/// Returns why reading stopped, when it was not a clean end.
fn read_all(
    mut reader: impl Read,
    observer: &Arc<dyn WindowObserver>,
    client: &Arc<WindowClient>,
    connector: Option<Connector>,
) -> End {
    let mut greeted = false;
    // For as long as this reads. Not before the host has answered: there may be none.
    let mut _signs = None;
    let mut refused = None;
    loop {
        match read_frame(&mut reader) {
            Ok(Some((FRAME_VIDEO, payload))) => {
                if let Some(frame) = VideoFrame::decode(payload) {
                    // This way nothing is lost: what the host sends it sends in order,
                    // and after leaving frames out it goes on from one that can be.
                    client.tell_arrived(frame.timestamp_us, true);
                    observer.frame(frame);
                }
            }
            Ok(Some((FRAME_SOUND, payload))) => {
                if let Some((stream, packet)) = SoundPacket::decode(payload) {
                    client.sound_arrived(stream, vec![packet], observer.as_ref());
                }
            }
            Ok(Some((FRAME_CONTROL, payload))) => match ServerMessage::decode(&payload) {
                Some(ServerMessage::Hello { hostname, .. }) => {
                    greeted = true;
                    _signs = Some(give_signs(client, SIGN_OF_LIFE_EVERY));
                    observer.connected(hostname)
                }
                Some(ServerMessage::Windows { windows, locked }) => {
                    if let Some(is_locked) = locked {
                        observer.locked(is_locked);
                    }
                    observer.windows(windows)
                }
                Some(ServerMessage::Opened {
                    window,
                    width,
                    height,
                    codec,
                    stream,
                }) => {
                    observer.opened(window, width, height, codec);
                    client.announce(stream, observer.as_ref());
                }
                Some(ServerMessage::Closed { reason }) => {
                    client.announce(None, observer.as_ref());
                    observer.closed(reason)
                }
                Some(ServerMessage::Direct {
                    port,
                    certificate,
                    token,
                }) => {
                    if let Some(connector) = connector.clone() {
                        let (client, observer) = (Arc::clone(client), Arc::clone(observer));
                        let offer = Offer {
                            port,
                            certificate,
                            token,
                        };
                        std::thread::spawn(move || keep_shortcut(&client, &offer, &connector, &observer));
                    }
                }
                Some(ServerMessage::Clipboard { clipboard }) => observer.copied(clipboard),
                Some(ServerMessage::Error { message, code }) => {
                    let code = code.or_else(|| refusal::of_0_2_0(&message).map(str::to_string));
                    if !greeted {
                        refused = Some((message.clone(), code.clone()));
                    }
                    observer.failed(message, code)
                }
                Some(ServerMessage::Stats {
                    steady,
                    delay_ms,
                    bitrate,
                    sent_bitrate,
                    frames_per_second,
                }) => observer.stats(steady, delay_ms, bitrate, sent_bitrate, frames_per_second),
                Some(ServerMessage::Report { record }) => observer.report(record),
                Some(ServerMessage::Chosen {
                    pacing,
                    transport,
                    repair,
                    problem,
                }) => observer.chosen(pacing, transport, repair, problem),
                Some(ServerMessage::Sound { stream, codec, problem }) => {
                    let comes = codec.as_deref() == Some(OPUS);
                    if client.hearing.lock().unwrap().told(stream, comes) {
                        observer.hears(comes, problem);
                    }
                }
                Some(ServerMessage::Acted {
                    window,
                    what,
                    came,
                    message,
                }) => observer.acted(window, what, came, message),
                None => {}
            },
            Ok(Some(_)) => {}
            Ok(None) => return End { refused, broken: None },
            Err(error) => {
                return End {
                    refused,
                    broken: Some(format!("the connection broke: {error}")),
                };
            }
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::net::UnixStream;
    use std::sync::mpsc::Receiver;

    use super::*;

    /// Turns callbacks into a list of things that happened, for tests to read in order.
    struct Recorder(Mutex<Sender<String>>);

    impl Recorder {
        fn new() -> (Arc<Self>, Receiver<String>) {
            let (sender, receiver) = channel();
            (Arc::new(Recorder(Mutex::new(sender))), receiver)
        }

        fn note(&self, what: String) {
            let _ = self.0.lock().unwrap().send(what);
        }
    }

    impl WindowObserver for Recorder {
        fn connected(&self, hostname: Option<String>) {
            self.note(format!("connected {hostname:?}"));
        }
        fn windows(&self, windows: Vec<WindowInfo>) {
            self.note(format!(
                "windows {:?}",
                windows.iter().map(|window| window.id).collect::<Vec<_>>()
            ));
        }
        fn locked(&self, is_locked: bool) {
            self.note(format!("locked {is_locked}"));
        }
        fn opened(&self, window: u32, width: u32, height: u32, codec: String) {
            self.note(format!("opened {window} {width}x{height} {codec}"));
        }
        fn frame(&self, frame: VideoFrame) {
            self.note(format!(
                "frame {} key={} {} bytes",
                frame.timestamp_us,
                frame.keyframe,
                frame.data.len()
            ));
        }
        fn closed(&self, reason: String) {
            self.note(format!("closed {reason}"));
        }
        fn failed(&self, message: String, code: Option<String>) {
            let code = code.map(|code| format!(" ({code})")).unwrap_or_default();
            self.note(format!("failed {message}{code}"));
        }
        fn disconnected(&self, failure: Option<ConnectionFailure>) {
            let code = failure.as_ref().and_then(|failure| failure.code.clone());
            let code = code.map(|code| format!(" ({code})")).unwrap_or_default();
            let reason = failure.map(|failure| failure.message);
            self.note(format!("disconnected {reason:?}{code}"));
        }
        fn chosen(&self, pacing: String, transport: Option<String>, repair: Option<String>, problem: Option<String>) {
            self.note(format!("chosen {pacing} {transport:?} {repair:?} {problem:?}"));
        }
        fn report(&self, record: Option<String>) {
            self.note(format!("report {record:?}"));
        }
        fn hears(&self, can: bool, problem: Option<String>) {
            self.note(format!("hears {can} {problem:?}"));
        }
        fn acted(&self, window: u32, what: String, came: ActCame, message: Option<String>) {
            self.note(format!("acted {window} {what} {came:?} {message:?}"));
        }
        fn audible(&self) {
            self.note("audible".to_string());
        }
    }

    /// The host's end of a connection, driven by hand.
    struct Host(UnixStream);

    impl Host {
        fn says(&mut self, message: ServerMessage) {
            write_frame(&mut self.0, FRAME_CONTROL, &message.encode()).unwrap();
        }

        /// What is said besides that the client is there.
        fn hears(&mut self) -> ClientMessage {
            loop {
                let message = self.hears_all();
                if message != ClientMessage::Here {
                    return message;
                }
            }
        }

        fn hears_all(&mut self) -> ClientMessage {
            let (kind, payload) = read_frame(&mut self.0).unwrap().expect("a message");
            assert_eq!(kind, FRAME_CONTROL);
            ClientMessage::decode(&payload).expect("a known message")
        }
    }

    /// The sending half of a socket: closes its direction when dropped, as a pipe would.
    struct SendingHalf(UnixStream);

    impl Write for SendingHalf {
        fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
            self.0.write(buffer)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.0.flush()
        }
    }

    impl Drop for SendingHalf {
        fn drop(&mut self) {
            let _ = self.0.shutdown(std::net::Shutdown::Write);
        }
    }

    fn connect() -> (Arc<WindowClient>, Host, Receiver<String>) {
        let (ours, theirs) = UnixStream::pair().unwrap();
        theirs.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let (recorder, events) = Recorder::new();
        let client = WindowClient::over(ours.try_clone().unwrap(), SendingHalf(ours), recorder, || None, None);
        (client, Host(theirs), events)
    }

    fn next(events: &Receiver<String>) -> String {
        events
            .recv_timeout(Duration::from_secs(5))
            .expect("an event within the timeout")
    }

    #[test]
    fn reports_what_the_host_says_in_order() {
        let (client, mut host, events) = connect();
        host.says(ServerMessage::Hello {
            version: 1,
            hostname: Some("pro".into()),
        });
        assert_eq!(next(&events), r#"connected Some("pro")"#);

        client.list().unwrap();
        assert_eq!(host.hears(), ClientMessage::List);
        host.says(ServerMessage::Windows {
            windows: vec![WindowInfo {
                id: 7,
                title: "t".into(),
                app: "a".into(),
                bundle: None,
                width: 1,
                height: 1,
                kind: Default::default(),
                deeds: Vec::new(),
            }],
            locked: None,
        });
        assert_eq!(next(&events), "windows [7]");
        for locked in [true, false] {
            host.says(ServerMessage::Windows {
                windows: Vec::new(),
                locked: Some(locked),
            });
            assert_eq!(next(&events), format!("locked {locked}"));
            assert_eq!(next(&events), "windows []");
        }

        client
            .open(
                7,
                CaptureOptions {
                    max_width: Some(1280),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(
            host.hears(),
            ClientMessage::Open {
                window: 7,
                options: CaptureOptions {
                    max_width: Some(1280),
                    ..Default::default()
                }
            }
        );
        host.says(ServerMessage::Opened {
            window: 7,
            width: 1280,
            height: 800,
            codec: "h264".into(),
            stream: None,
        });
        let frame = VideoFrame {
            keyframe: true,
            mends: false,
            timestamp_us: 5,
            data: vec![1, 2, 3],
        };
        write_frame(&mut host.0, FRAME_VIDEO, &frame.encode()).unwrap();
        host.says(ServerMessage::Error {
            message: "nope".into(),
            code: None,
        });
        host.says(ServerMessage::Error {
            message: "no".into(),
            code: Some("noControl".into()),
        });
        host.says(ServerMessage::Closed { reason: "gone".into() });
        assert_eq!(next(&events), "opened 7 1280x800 h264");
        assert_eq!(next(&events), "frame 5 key=true 3 bytes");
        assert_eq!(next(&events), "failed nope");
        assert_eq!(next(&events), "failed no (noControl)");
        assert_eq!(next(&events), "closed gone");
    }

    #[test]
    fn sends_input_and_requests() {
        let (client, mut host, _events) = connect();
        client
            .input(InputEvent::Scroll {
                x: 0.5,
                y: 0.5,
                dx: 0.0,
                dy: -12.0,
            })
            .unwrap();
        client.request_keyframe().unwrap();
        client.close_window().unwrap();
        assert_eq!(
            host.hears(),
            ClientMessage::Input {
                event: InputEvent::Scroll {
                    x: 0.5,
                    y: 0.5,
                    dx: 0.0,
                    dy: -12.0
                }
            }
        );
        assert_eq!(host.hears(), ClientMessage::Keyframe { mend: false });
        assert_eq!(host.hears(), ClientMessage::Close);
    }

    #[test]
    fn has_a_window_closed_that_is_not_open_and_hears_what_came_of_it() {
        struct Impatient;
        impl Shortcut for Impatient {
            fn send(&self, message: &ClientMessage) -> bool {
                panic!("{message:?} is rare and must not be lost")
            }
        }
        let (client, mut host, events) = connect();
        *client.shortcut.lock().unwrap() = Some(Box::new(Impatient));
        client.act(42, "com.example.notes", "close", false).unwrap();
        assert_eq!(
            host.hears(),
            ClientMessage::Act {
                window: 42,
                app: "com.example.notes".into(),
                what: "close".into(),
                sure: false,
            }
        );
        host.says(ServerMessage::Acted {
            window: 42,
            what: "close".into(),
            came: ActCame::Asks,
            message: None,
        });
        assert_eq!(next(&events), "acted 42 close Asks None");
    }

    #[test]
    fn that_nobody_looks_is_said_in_order_with_the_window_it_is_about() {
        struct Taking(Sender<ClientMessage>);
        impl Shortcut for Taking {
            fn send(&self, message: &ClientMessage) -> bool {
                self.0.send(message.clone()).is_ok()
            }
        }
        let (client, mut host, _events) = connect();
        let (sender, quickly) = channel();
        *client.shortcut.lock().unwrap() = Some(Box::new(Taking(sender)));
        client.open(7, CaptureOptions::default()).unwrap();
        client.rest(true).unwrap();
        client.rest(false).unwrap();
        client.background(Some(250_000)).unwrap();
        client.background(None).unwrap();
        client.hear(true).unwrap();
        client.hear(false).unwrap();
        assert!(matches!(host.hears(), ClientMessage::Open { window: 7, .. }));
        assert_eq!(host.hears(), ClientMessage::Rest { resting: true });
        assert_eq!(host.hears(), ClientMessage::Rest { resting: false });
        assert_eq!(host.hears(), ClientMessage::Background { bitrate: Some(250_000) });
        assert_eq!(host.hears(), ClientMessage::Background { bitrate: None });
        let codecs = vec!["opus".to_string()];
        assert_eq!(host.hears(), ClientMessage::Hear { codecs });
        assert_eq!(host.hears(), ClientMessage::Hear { codecs: Vec::new() });
        assert!(quickly.try_recv().is_err(), "nothing of it goes the other way");
    }

    #[test]
    fn sound_is_played_whichever_way_it_comes_and_only_that_of_the_open_window() {
        let (client, mut host, events) = connect();
        let packet = |number: u32| SoundPacket {
            number,
            timestamp_us: 0,
            data: vec![number as u8],
        };
        let sound = |stream, codec: Option<&str>, problem: Option<&str>| ServerMessage::Sound {
            stream,
            codec: codec.map(str::to_string),
            problem: problem.map(str::to_string),
        };
        host.says(ServerMessage::Opened {
            window: 7,
            width: 1,
            height: 1,
            codec: "h264".into(),
            stream: Some(4),
        });
        host.says(sound(4, Some("opus"), None));
        assert_eq!(next(&events), "opened 7 1x1 h264");
        assert_eq!(next(&events), "hears true None");
        assert_eq!(client.next_sound(), Turn::Rest);

        write_frame(&mut host.0, FRAME_SOUND, &packet(9).encode(3)).unwrap();
        write_frame(&mut host.0, FRAME_SOUND, &[0; 3]).unwrap();
        write_frame(&mut host.0, FRAME_SOUND, &packet(1).encode(4)).unwrap();
        assert_eq!(next(&events), "audible");
        let (recorder, others) = Recorder::new();
        let arrival = |stream, number| Arrival::Sound {
            stream,
            packets: vec![packet(number - 1), packet(number)],
        };
        client.arrived(arrival(3, 9), recorder.as_ref());
        client.arrived(arrival(4, 2), recorder.as_ref());
        assert!(others.try_recv().is_err(), "it is said once until asked");
        let mut played = Vec::new();
        for _ in 0..2 {
            match client.next_sound() {
                Turn::Packet { data, .. } => played.extend(data),
                other => panic!("expected a packet, got {other:?}"),
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(played, [1, 2]);

        // What another window's sound came to is of no interest.
        host.says(sound(3, None, Some("old")));
        host.says(sound(4, None, Some("gone")));
        assert_eq!(next(&events), r#"hears false Some("gone")"#);
        assert_eq!(client.next_sound(), Turn::Rest);
    }

    #[test]
    fn says_what_it_hands_on_to_be_decoded_and_asks_to_be_mended_after_a_loss() {
        let (client, mut host, _events) = connect();
        let (recorder, _) = Recorder::new();
        let frame = |timestamp_us| VideoFrame {
            keyframe: timestamp_us == 1,
            mends: false,
            timestamp_us,
            data: vec![1],
        };
        let arrived = |host: &mut Host| match host.hears() {
            ClientMessage::Arrived {
                timestamp_us, decoded, ..
            } => (timestamp_us, decoded),
            other => panic!("expected word of an arrival, heard {other:?}"),
        };
        // A frame that can be decoded is said to be one frames after it may build on.
        client.arrived(
            Arrival::Frame {
                stream: 0,
                frame: frame(1),
            },
            recorder.as_ref(),
        );
        assert_eq!(arrived(&mut host), (1, true));
        // Frames are missing: a frame that mends is asked for, once for the while one takes
        // to come, and what builds on the missing ones arrived but is not decoded.
        client.arrived(Arrival::Missing, recorder.as_ref());
        client.arrived(Arrival::Missing, recorder.as_ref());
        assert_eq!(host.hears(), ClientMessage::Keyframe { mend: true });
        client.arrived(
            Arrival::Unusable {
                stream: 0,
                timestamp_us: 3,
            },
            recorder.as_ref(),
        );
        assert_eq!(arrived(&mut host), (3, false));
        assert_eq!(host.hears(), ClientMessage::Shown { timestamp_us: 3 });
        // A decoder that can make nothing of what it was given asks for a keyframe and no less.
        client.request_keyframe().unwrap();
        assert_eq!(host.hears(), ClientMessage::Keyframe { mend: false });
    }

    #[test]
    fn tells_the_host_how_much_of_a_frame_arrived_when_not_all_of_it_did() {
        let (client, mut host, _events) = connect();
        let (recorder, _) = Recorder::new();
        client.arrived(
            Arrival::Incomplete {
                timestamp_us: Some(5),
                received: 2,
                pieces: 3,
                gaps: vec![(1, 1)],
            },
            recorder.as_ref(),
        );
        assert_eq!(
            host.hears(),
            ClientMessage::Incomplete {
                timestamp_us: Some(5),
                received: 2,
                pieces: 3,
                gaps: vec![(1, 1)],
            }
        );
    }

    #[test]
    fn asks_for_a_record_and_hands_on_what_comes() {
        let (client, mut host, events) = connect();
        client.report(1).unwrap();
        assert_eq!(host.hears(), ClientMessage::Report { back: 1 });
        host.says(ServerMessage::Report {
            record: Some("a record".into()),
        });
        host.says(ServerMessage::Report { record: None });
        assert_eq!(next(&events), r#"report Some("a record")"#);
        assert_eq!(next(&events), "report None");

        client
            .choose(
                Some("gcc".to_string()),
                Some("none".to_string()),
                Some("ltr".to_string()),
            )
            .unwrap();
        assert_eq!(
            host.hears(),
            ClientMessage::Choose {
                pacing: Some("gcc".to_string()),
                transport: Some("none".to_string()),
                repair: Some("ltr".to_string()),
            }
        );
        host.says(ServerMessage::Chosen {
            pacing: "gcc".to_string(),
            transport: Some("none".to_string()),
            repair: Some("ltr".to_string()),
            problem: None,
        });
        assert_eq!(next(&events), r#"chosen gcc Some("none") Some("ltr") None"#);
    }

    #[test]
    fn ignores_what_it_does_not_understand() {
        let (_client, mut host, events) = connect();
        write_frame(&mut host.0, FRAME_CONTROL, br#"{"type":"from-the-future"}"#).unwrap();
        write_frame(&mut host.0, 99, b"a frame kind from the future").unwrap();
        host.says(ServerMessage::Closed {
            reason: "still listening".into(),
        });
        assert_eq!(next(&events), "closed still listening");
    }

    #[test]
    fn a_transport_diagnosis_takes_precedence_over_a_truncated_frame() {
        let (recorder, events) = Recorder::new();
        let truncated = io::Cursor::new([0, 0]);
        let _client = WindowClient::over(
            truncated,
            io::sink(),
            recorder,
            || {
                Some(ConnectionFailure {
                    kind: ConnectionFailureKind::Transport,
                    message: "transport stopped".into(),
                    trouble: None,
                    code: None,
                })
            },
            None,
        );
        assert_eq!(next(&events), r#"disconnected Some("transport stopped")"#);
    }

    #[test]
    fn failure_carries_the_source_even_when_the_text_is_ambiguous() {
        let broke = |message: &str| End {
            broken: Some(message.to_string()),
            ..End::default()
        };
        let clean = ConnectionFailure::at_end(false, None, End::default()).unwrap();
        assert_eq!(clean.kind, ConnectionFailureKind::HostClosed);
        let broken = ConnectionFailure::at_end(false, None, broke(&clean.message)).unwrap();
        assert_eq!(broken.kind, ConnectionFailureKind::ChannelRead);
        let helper = ConnectionFailure {
            kind: ConnectionFailureKind::HelperUnavailable,
            message: clean.message,
            trouble: Some(Trouble::NotInstalled),
            code: None,
        };
        assert_eq!(
            ConnectionFailure::at_end(false, Some(helper.clone()), broke(&broken.message)),
            Some(helper.clone())
        );
        assert_eq!(
            ConnectionFailure::at_end(true, Some(helper), broke(&broken.message)),
            None
        );
    }

    #[test]
    fn a_host_that_will_not_share_is_quoted_rather_than_its_exit_status() {
        let mut wire = Vec::new();
        let refusal = ServerMessage::Error {
            message: "studio is not sharing its windows. Open Yonda there and switch on sharing in its settings."
                .into(),
            // As version 0.2.0 says it.
            code: None,
        };
        write_frame(&mut wire, FRAME_CONTROL, &refusal.encode()).unwrap();
        let (recorder, events) = Recorder::new();
        let status = ConnectionFailure {
            kind: ConnectionFailureKind::Transport,
            message: "ssh exited with status 3".into(),
            trouble: Some(Trouble::Other),
            code: None,
        };
        let _client = WindowClient::over(io::Cursor::new(wire), io::sink(), recorder, || Some(status), None);
        assert!(next(&events).contains("not sharing"));
        assert_eq!(
            next(&events),
            r#"disconnected Some("studio is not sharing its windows. Open Yonda there and switch on sharing in its settings.") (notSharing)"#
        );
    }

    #[test]
    fn signs_of_life_are_given_once_the_host_answered_and_while_it_is_connected() {
        let (client, mut host, events) = connect();
        host.says(ServerMessage::Hello {
            version: 1,
            hostname: None,
        });
        assert_eq!(host.hears_all(), ClientMessage::Here);
        let signs = give_signs(&client, Duration::from_millis(5));
        for _ in 0..3 {
            assert_eq!(host.hears_all(), ClientMessage::Here);
        }
        // One that cannot be given is not what ended the connection.
        assert_eq!(next(&events), "connected None");
        drop(host);
        assert_eq!(next(&events), r#"disconnected Some("the host closed the connection")"#);
        assert!(!client.give_sign());
        drop(signs);
    }

    #[test]
    fn says_who_ended_the_connection() {
        let (client, host, events) = connect();
        drop(host);
        assert_eq!(next(&events), r#"disconnected Some("the host closed the connection")"#);
        assert!(client.list().is_err());

        let (client, mut host, events) = connect();
        client.disconnect();
        assert!(
            read_frame(&mut host.0).unwrap().is_none(),
            "the host sees the channel close"
        );
        drop(host);
        assert_eq!(next(&events), "disconnected None");
    }
}
