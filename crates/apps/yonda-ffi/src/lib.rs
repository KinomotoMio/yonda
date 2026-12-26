//! The Yonda core as an app in another language sees it.
//!
//! Nothing is decided here. Each type mirrors one in the core crates, and each function
//! passes straight through; the mirroring exists so the core crates stay free of binding
//! machinery. Bindings are generated from this crate with UniFFI.
//!
//! Two halves, matching the two programs an Apple platform needs:
//! - a host program implements [`WindowProvider`] (capture, encoding, input) and hands it to
//!   [`HostServer`];
//! - a viewer implements [`WindowObserver`] (decoding, drawing) and drives a
//!   [`WindowConnection`].
//!
//! Beside them, [`servers::ServerMirror`]: the host's dev servers, reachable from here; and
//! [`calls::CallDesk`]: what agents on this machine ask a person; and
//! [`condition::AppReport`]: what the app says of itself.

use std::sync::Arc;

use yonda_client::window::Turn;
use yonda_host::share as host;
use yonda_protocol::attach;
pub use yonda_protocol::attach::{ActCame, Clipboard};
use yonda_protocol::sound::SoundPacket;

pub mod calls;
pub mod condition;
pub mod notices;
pub mod picture;
pub mod servers;
pub mod several;
pub mod viewer;

/// Seconds since 1970.
#[cfg(unix)]
fn now() -> u64 {
    std::time::UNIX_EPOCH.elapsed().map_or(0, |since| since.as_secs())
}
use viewer::ConnectionFailure;

uniffi::setup_scaffolding!();

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum YondaError {
    #[error("{message}")]
    Failed { message: String },
    /// The same from a [`WindowProvider`] where a person has to change something at this machine
    /// first. `code` is what `yonda_protocol::attach::refusal` calls it.
    #[error("{message}")]
    Refused { message: String, code: String },
}

impl From<YondaError> for host::Refusal {
    fn from(error: YondaError) -> Self {
        let (message, code) = match error {
            YondaError::Failed { message } => (message, None),
            YondaError::Refused { message, code } => (message, Some(code)),
        };
        host::Refusal { message, code }
    }
}

impl YondaError {
    fn new(message: impl ToString) -> Self {
        YondaError::Failed {
            message: message.to_string(),
        }
    }
}

/// What a foreign implementation's unexpected failure (a crash in a callback) turns into.
impl From<uniffi::UnexpectedUniFFICallbackError> for YondaError {
    fn from(error: uniffi::UnexpectedUniFFICallbackError) -> Self {
        YondaError::new(error.reason)
    }
}

/// The version of the core this app was built with.
#[uniffi::export]
pub fn core_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// The USB HID usage for a macOS virtual key code (`NSEvent.keyCode`), if it has one.
#[uniffi::export]
pub fn usage_for_mac_key(key_code: u16) -> Option<u16> {
    yonda_protocol::keys::usage_for_mac_key(key_code)
}

/// The macOS virtual key code for a USB HID usage, if the Mac has such a key.
#[uniffi::export]
pub fn mac_key_for_usage(usage: u16) -> Option<u16> {
    yonda_protocol::keys::mac_key_for_usage(usage)
}

// ---- Shared vocabulary ---------------------------------------------------------------

/// What a [`WindowInfo`] describes: one window, or everything one display shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum WindowKind {
    Window,
    Display,
}

/// A window or a whole display on the host that can be opened. Sizes are in points.
#[derive(Debug, Clone, uniffi::Record)]
pub struct WindowInfo {
    pub id: u32,
    pub title: String,
    pub app: String,
    /// The bundle identifier of that application, if the host says it.
    #[uniffi(default = None)]
    pub bundle: Option<String>,
    pub width: u32,
    pub height: u32,
    pub kind: WindowKind,
    /// What the host would do with it if asked with `act`: `close`, `quit`, or something this
    /// version does not know. Empty from an older host.
    #[uniffi(default = [])]
    pub deeds: Vec<String>,
}

/// What came of `act`.
#[uniffi::remote(Enum)]
pub enum ActCame {
    /// The window is closed, or the application has quit.
    Done,
    /// The application asks the person something first, such as whether to save.
    Asks,
    /// It is still there, or was not one to do this to.
    Stays,
    /// It is on another desktop of the host.
    Elsewhere,
    /// It was not there any more, or is another application's by now. Nothing was touched.
    Gone,
    /// An agent is at work in this application, and `sure` was not said. Nothing was touched.
    Agent,
    /// Something a later version says.
    Unknown,
}

/// `message` says why, where there is more to say. With `agent` it is what people call the
/// agents, with commas between them.
#[derive(Debug, Clone, uniffi::Record)]
pub struct Acted {
    pub came: ActCame,
    #[uniffi(default = None)]
    pub message: Option<String>,
}

/// How the client wants a window delivered. Every field is a wish.
#[derive(Debug, Clone, Default, uniffi::Record)]
pub struct CaptureOptions {
    pub max_width: Option<u32>,
    pub max_height: Option<u32>,
    pub frames_per_second: Option<u32>,
    /// Bits per second to hold to. Nil lets the host adjust to the connection.
    pub bitrate: Option<u32>,
}

/// Something the person did to the window. Positions are fractions of the picture, (0, 0) at
/// the top left. Keys are USB HID usages; `modifiers` is a set of the `MODIFIER_*` bits.
#[derive(Debug, Clone, uniffi::Enum)]
pub enum InputEvent {
    PointerMove {
        x: f64,
        y: f64,
    },
    /// `button`: 0 primary, 1 secondary, 2 middle. `clicks`: 2 for a double click.
    PointerDown {
        x: f64,
        y: f64,
        button: u8,
        clicks: u8,
    },
    PointerUp {
        x: f64,
        y: f64,
        button: u8,
    },
    /// `dx`, `dy` in points; positive `dy` moves the content down.
    Scroll {
        x: f64,
        y: f64,
        dx: f64,
        dy: f64,
    },
    Key {
        usage: u16,
        down: bool,
        modifiers: u8,
    },
    /// Text to type as if it came from the keyboard.
    Text {
        text: String,
    },
    /// What is to be on the host's clipboard for the keys that follow.
    Clipboard {
        clipboard: Clipboard,
    },
}

/// `png` is a picture as a PNG file in base64. `files` are paths on the machine this is sent
/// to; `text` then has the same, one a line, for a host that does not know of files.
#[uniffi::remote(Record)]
pub struct Clipboard {
    pub text: Option<String>,
    pub png: Option<String>,
    #[uniffi(default = [])]
    pub files: Vec<String>,
}

/// Whether there is anything in it to carry, and not too much.
#[uniffi::export]
pub fn is_worth_carrying(clipboard: Clipboard) -> bool {
    clipboard.is_worth_carrying()
}

/// The bits of `InputEvent.Key.modifiers`.
#[derive(Debug, Clone, uniffi::Record)]
pub struct ModifierBits {
    pub shift: u8,
    pub control: u8,
    pub alt: u8,
    pub meta: u8,
    pub caps_lock: u8,
    pub function: u8,
}

#[uniffi::export]
pub fn modifier_bits() -> ModifierBits {
    use yonda_protocol::keys::modifier;
    ModifierBits {
        shift: modifier::SHIFT,
        control: modifier::CONTROL,
        alt: modifier::ALT,
        meta: modifier::META,
        caps_lock: modifier::CAPS_LOCK,
        function: modifier::FUNCTION,
    }
}

impl From<attach::WindowInfo> for WindowInfo {
    fn from(window: attach::WindowInfo) -> Self {
        let kind = match window.kind {
            attach::WindowKind::Window => WindowKind::Window,
            attach::WindowKind::Display => WindowKind::Display,
        };
        WindowInfo {
            id: window.id,
            title: window.title,
            app: window.app,
            bundle: window.bundle,
            width: window.width,
            height: window.height,
            kind,
            deeds: window.deeds,
        }
    }
}

impl From<WindowInfo> for attach::WindowInfo {
    fn from(window: WindowInfo) -> Self {
        let kind = match window.kind {
            WindowKind::Window => attach::WindowKind::Window,
            WindowKind::Display => attach::WindowKind::Display,
        };
        attach::WindowInfo {
            id: window.id,
            title: window.title,
            app: window.app,
            bundle: window.bundle,
            width: window.width,
            height: window.height,
            kind,
            deeds: window.deeds,
        }
    }
}

impl From<attach::CaptureOptions> for CaptureOptions {
    fn from(options: attach::CaptureOptions) -> Self {
        CaptureOptions {
            max_width: options.max_width,
            max_height: options.max_height,
            frames_per_second: options.frames_per_second,
            bitrate: options.bitrate,
        }
    }
}

impl From<CaptureOptions> for attach::CaptureOptions {
    fn from(options: CaptureOptions) -> Self {
        attach::CaptureOptions {
            max_width: options.max_width,
            max_height: options.max_height,
            frames_per_second: options.frames_per_second,
            bitrate: options.bitrate,
        }
    }
}

impl From<attach::InputEvent> for InputEvent {
    fn from(event: attach::InputEvent) -> Self {
        match event {
            attach::InputEvent::PointerMove { x, y } => InputEvent::PointerMove { x, y },
            attach::InputEvent::PointerDown { x, y, button, clicks } => {
                InputEvent::PointerDown { x, y, button, clicks }
            }
            attach::InputEvent::PointerUp { x, y, button } => InputEvent::PointerUp { x, y, button },
            attach::InputEvent::Scroll { x, y, dx, dy } => InputEvent::Scroll { x, y, dx, dy },
            attach::InputEvent::Key { usage, down, modifiers } => InputEvent::Key { usage, down, modifiers },
            attach::InputEvent::Text { text } => InputEvent::Text { text },
            attach::InputEvent::Clipboard { clipboard } => InputEvent::Clipboard { clipboard },
        }
    }
}

impl From<InputEvent> for attach::InputEvent {
    fn from(event: InputEvent) -> Self {
        match event {
            InputEvent::PointerMove { x, y } => attach::InputEvent::PointerMove { x, y },
            InputEvent::PointerDown { x, y, button, clicks } => {
                attach::InputEvent::PointerDown { x, y, button, clicks }
            }
            InputEvent::PointerUp { x, y, button } => attach::InputEvent::PointerUp { x, y, button },
            InputEvent::Scroll { x, y, dx, dy } => attach::InputEvent::Scroll { x, y, dx, dy },
            InputEvent::Key { usage, down, modifiers } => attach::InputEvent::Key { usage, down, modifiers },
            InputEvent::Text { text } => attach::InputEvent::Text { text },
            InputEvent::Clipboard { clipboard } => attach::InputEvent::Clipboard { clipboard },
        }
    }
}

// ---- Host side -----------------------------------------------------------------------

/// What the provider will send for a window it agreed to capture: the picture's size in
/// pixels and how it is encoded. `codec` is `h264` for
/// real windows: an Annex B stream whose keyframes carry their parameter sets.
#[derive(Debug, Clone, uniffi::Record)]
pub struct PictureFormat {
    pub width: u32,
    pub height: u32,
    pub codec: String,
}

/// Where a provider delivers one capture. May be called from any thread.
#[derive(uniffi::Object)]
pub struct FrameSink(Arc<dyn host::FrameSink>);

#[uniffi::export]
impl FrameSink {
    /// `mends`: the frame was asked for with `request_mend` and builds only on frames the
    /// client was said to have decoded.
    pub fn frame(&self, keyframe: bool, mends: bool, timestamp_us: u64, data: Vec<u8>) {
        self.0.frame(attach::VideoFrame {
            keyframe,
            mends,
            timestamp_us,
            data,
        });
    }

    /// 20 ms of what sounds in the capture, while `hear` has it wanted, as an Opus packet of
    /// 48 kHz and two channels. Every one, also of silence: `number` counts 20 ms at a time,
    /// and `peak` is the loudest there is in it before encoding, from 0 to 1.
    pub fn sound(&self, number: u32, timestamp_us: u64, data: Vec<u8>, peak: f32) {
        let packet = SoundPacket {
            number,
            timestamp_us,
            data,
        };
        self.0.sound(packet, peak);
    }

    /// There is no more sound, or none came, without it having been stopped.
    pub fn sound_ended(&self, reason: String) {
        self.0.sound_ended(reason);
    }

    /// The capture is over without `stop` having been called: the window closed, or
    /// capturing failed.
    pub fn ended(&self, reason: String) {
        self.0.ended(reason);
    }
}

/// A platform's way of showing windows to a client and acting on them, implemented by the
/// host app. `capture` names one `start`; stop calling the sink once `stop` returns.
#[uniffi::export(with_foreign)]
pub trait WindowProvider: Send + Sync {
    fn list_windows(&self) -> Result<Vec<WindowInfo>, YondaError>;
    fn start(
        &self,
        capture: u64,
        window: u32,
        options: CaptureOptions,
        sink: Arc<FrameSink>,
    ) -> Result<PictureFormat, YondaError>;
    /// Bring the window of a capture to the front. Not said when a client opens the one it has
    /// open again, as it does for another size. To return at once.
    fn come_forward(&self, capture: u64);
    fn stop(&self, capture: u64);
    fn input(&self, capture: u64, event: InputEvent) -> Result<(), YondaError>;
    /// Make the next frame one a decoder can start from.
    fn request_keyframe(&self, capture: u64);
    /// A loss on this capture will be answered by asking to mend: keep frames for long from
    /// now on, so that frames the client decodes while nothing is lost can be built on.
    fn will_mend(&self, capture: u64);
    /// The client decoded the frame with this timestamp: frames after it may be built on it.
    fn decoded(&self, capture: u64, timestamp_us: u64);
    /// Make the next frame one a client that could not use the frames before it can go on
    /// from: built only on frames it was said to have decoded, and delivered as one that
    /// mends; a keyframe where that cannot be done.
    fn request_mend(&self, capture: u64);
    /// Aim for this many bits and frames a second from now on. Called when a capture starts
    /// and whenever the connection turns out to carry more or less than was being sent.
    fn set_rate(&self, capture: u64, bitrate: u32, frames_per_second: u32);
    /// Begin handing the sink what sounds in this capture at about so many bits a second, or
    /// go on at that rate; with nil, stop. To return at once: what fails later is told with
    /// `sound_ended`. An error says why there will be no sound.
    fn hear(&self, capture: u64, bitrate: Option<u32>) -> Result<(), YondaError>;
    /// Do to a window what it was listed with, and say what came of it. May take some seconds,
    /// while other calls go on. Decide again whether this may be done to it: a client may ask
    /// for anything. `app` is the bundle identifier the window is to have, or else the name.
    /// Unless `sure`, touch nothing where an agent is at work in that application.
    fn act(&self, window: u32, app: String, what: String, sure: bool) -> Result<Acted, YondaError>;
    /// A number that is another one whenever something was put on this machine's clipboard;
    /// nil where it cannot be read.
    fn clipboard_changes(&self) -> Option<u64>;
    fn clipboard(&self) -> Clipboard;
}

struct ProviderBridge(Arc<dyn WindowProvider>);

impl host::WindowProvider for ProviderBridge {
    fn list_windows(&self) -> Result<Vec<attach::WindowInfo>, host::Refusal> {
        let windows = self.0.list_windows()?;
        Ok(windows.into_iter().map(Into::into).collect())
    }

    /// Not asked of the app: the adapter for the system knows.
    fn is_locked(&self) -> Option<bool> {
        #[cfg(unix)]
        return yonda_unix::presence::is_locked();
        #[cfg(not(unix))]
        None
    }

    fn start(
        &self,
        capture: u64,
        window: u32,
        options: attach::CaptureOptions,
        sink: Arc<dyn host::FrameSink>,
    ) -> Result<host::Picture, host::Refusal> {
        let picture = self
            .0
            .start(capture, window, options.into(), Arc::new(FrameSink(sink)))?;
        Ok(host::Picture {
            width: picture.width,
            height: picture.height,
            codec: picture.codec,
        })
    }

    fn come_forward(&self, capture: u64) {
        self.0.come_forward(capture);
    }

    fn stop(&self, capture: u64) {
        self.0.stop(capture);
    }

    fn input(&self, capture: u64, event: attach::InputEvent) -> Result<(), host::Refusal> {
        Ok(self.0.input(capture, event.into())?)
    }

    fn request_keyframe(&self, capture: u64) {
        self.0.request_keyframe(capture);
    }

    fn will_mend(&self, capture: u64) {
        self.0.will_mend(capture);
    }

    fn decoded(&self, capture: u64, timestamp_us: u64) {
        self.0.decoded(capture, timestamp_us);
    }

    fn request_mend(&self, capture: u64) {
        self.0.request_mend(capture);
    }

    fn clipboard_changes(&self) -> Option<u64> {
        self.0.clipboard_changes()
    }

    fn clipboard(&self) -> Clipboard {
        self.0.clipboard()
    }

    fn set_rate(&self, capture: u64, bitrate: u32, frames_per_second: u32) {
        self.0.set_rate(capture, bitrate, frames_per_second);
    }

    fn act(&self, window: u32, app: &str, what: &str, sure: bool) -> Result<(ActCame, Option<String>), String> {
        let acted = self.0.act(window, app.to_string(), what.to_string(), sure);
        let acted = acted.map_err(|error| error.to_string())?;
        Ok((acted.came, acted.message))
    }

    fn hear(&self, capture: u64, bitrate: Option<u32>) -> Result<(), String> {
        self.0.hear(capture, bitrate).map_err(|error| error.to_string())
    }
}

/// The host program's service: clients that run `yonda host attach` over SSH end up here.
#[derive(uniffi::Object)]
pub struct HostServer {
    socket_path: String,
    #[cfg(unix)]
    stopper: yonda_unix::attach::Stopper,
}

#[uniffi::export]
impl HostServer {
    /// Starts serving on `socket_path`, or the default (`~/.yonda/host.sock`) when it is nil.
    /// Fails if another host program is already serving there.
    #[uniffi::constructor]
    pub fn start(socket_path: Option<String>, provider: Arc<dyn WindowProvider>) -> Result<Arc<Self>, YondaError> {
        #[cfg(unix)]
        {
            let path = socket_path
                .map(std::path::PathBuf::from)
                .unwrap_or_else(yonda_unix::attach::default_socket_path);
            // What the environment asks for that cannot be done is left out; the host's own
            // trace says so where it matters.
            let settings = yonda_unix::settings::host(|_| {});
            let server = yonda_unix::attach::AttachServer::bind(&path, Arc::new(ProviderBridge(provider)), &settings)
                .map_err(YondaError::new)?;
            let stopper = server.stopper();
            std::thread::spawn(move || server.run());
            Ok(Arc::new(HostServer {
                socket_path: path.to_string_lossy().into_owned(),
                stopper,
            }))
        }
        #[cfg(not(unix))]
        {
            let _ = (socket_path, ProviderBridge(provider));
            Err(YondaError::new("this platform cannot act as a host yet"))
        }
    }

    pub fn socket_path(&self) -> String {
        self.socket_path.clone()
    }

    /// Stops serving: clients being served are disconnected and the socket is removed.
    pub fn stop(&self) {
        #[cfg(unix)]
        self.stopper.stop();
    }
}

// ---- Client side ---------------------------------------------------------------------

/// What the viewer is told, in the order things arrived, on the connection's reading thread.
#[uniffi::export(with_foreign)]
pub trait WindowObserver: Send + Sync {
    /// The host answered. Nothing else is reported before this.
    fn connected(&self, hostname: Option<String>);
    fn windows(&self, windows: Vec<WindowInfo>);
    /// Whether the host's screen is locked or shows another person's session, so that its
    /// windows cannot be used. Said before each `windows`, by a host that can tell.
    fn locked(&self, is_locked: bool);
    /// Frames for `window` follow, `width` × `height` pixels, starting with a keyframe.
    fn opened(&self, window: u32, width: u32, height: u32, codec: String);
    fn frame(&self, keyframe: bool, timestamp_us: u64, data: Vec<u8>);
    /// The window's stream ended; the connection is still usable.
    fn closed(&self, reason: String);
    /// The person copied this in the window they are shown.
    fn copied(&self, clipboard: Clipboard);
    /// A request could not be carried out; the connection is still usable. `code` says it where
    /// this side may have better words: `noControl`, `noScreen`, `notSharing`, or one of a later
    /// version.
    fn failed(&self, message: String, code: Option<String>);
    /// The connection is gone. `failure` is nil when this side ended it.
    fn disconnected(&self, failure: Option<ConnectionFailure>);
    /// How the stream is doing, about once a second while `shown` is being called: how long
    /// frames take to be shown, the bits and frames a second the host is aiming for, and the
    /// bits a second it has actually been sending.
    fn stats(&self, steady: bool, delay_ms: u32, bitrate: u32, sent_bitrate: u32, frames_per_second: u32);
    /// Whether the sound of the open window comes, once `hear` was called: after each window
    /// is open, and when that changes. With a `problem` it was wanted and cannot be had. An
    /// older host never says this.
    fn hears(&self, can: bool, problem: Option<String>);
    /// What came of `act`. After something was closed the windows follow anew. `message` says
    /// why, or with `agent` what people call the agents at work there.
    fn acted(&self, window: u32, what: String, came: ActCame, message: Option<String>);
    /// There is something to play after there was nothing: ask `next_sound` again. May come
    /// from another thread than the rest.
    fn audible(&self);
}

/// What to play next.
#[derive(Debug, Clone, uniffi::Enum)]
pub enum SoundTurn {
    /// This Opus packet, `speed` times as fast as it was captured.
    Packet { data: Vec<u8>, speed: f64 },
    /// Something in the place of a packet that did not come.
    Conceal,
    /// Nothing. Ask again a few milliseconds later.
    Rest,
}

impl From<Turn> for SoundTurn {
    fn from(turn: Turn) -> Self {
        match turn {
            Turn::Packet { data, speed } => SoundTurn::Packet { data, speed },
            Turn::Conceal => SoundTurn::Conceal,
            Turn::Rest => SoundTurn::Rest,
        }
    }
}

struct ObserverBridge(Arc<dyn WindowObserver>);

impl yonda_client::WindowObserver for ObserverBridge {
    fn connected(&self, hostname: Option<String>) {
        self.0.connected(hostname);
    }
    fn windows(&self, windows: Vec<attach::WindowInfo>) {
        self.0.windows(windows.into_iter().map(Into::into).collect());
    }
    fn locked(&self, is_locked: bool) {
        self.0.locked(is_locked);
    }
    fn opened(&self, window: u32, width: u32, height: u32, codec: String) {
        self.0.opened(window, width, height, codec);
    }
    fn frame(&self, frame: attach::VideoFrame) {
        self.0.frame(frame.keyframe, frame.timestamp_us, frame.data);
    }
    fn closed(&self, reason: String) {
        self.0.closed(reason);
    }
    fn copied(&self, clipboard: Clipboard) {
        self.0.copied(clipboard);
    }
    fn failed(&self, message: String, code: Option<String>) {
        self.0.failed(message, code);
    }
    fn disconnected(&self, failure: Option<ConnectionFailure>) {
        self.0.disconnected(failure);
    }
    fn stats(&self, steady: bool, delay_ms: u32, bitrate: u32, sent_bitrate: u32, frames_per_second: u32) {
        self.0.stats(steady, delay_ms, bitrate, sent_bitrate, frames_per_second);
    }
    fn hears(&self, can: bool, problem: Option<String>) {
        self.0.hears(can, problem);
    }
    fn acted(&self, window: u32, what: String, came: ActCame, message: Option<String>) {
        self.0.acted(window, what, came, message);
    }
    fn audible(&self) {
        self.0.audible();
    }
}

/// Copies files to `~/.yonda/drops` on the host and returns their paths there, in the same
/// order. `host` and `ssh_args` as for [`WindowConnection::connect`]: it goes beside that
/// connection, not through it, so keys do not wait for a file. Returns when all are there, or
/// at the first that could not be copied, so not to be called where something waits.
#[uniffi::export]
pub fn send_files(host: String, ssh_args: Vec<String>, files: Vec<String>) -> Result<Vec<String>, YondaError> {
    #[cfg(unix)]
    {
        use yonda_unix::ssh_control::SshControl;
        let control = SshControl::new(&host, &ssh_args, &SshControl::default_state_directory());
        let sent = files.iter().map(|file| yonda_unix::drop::send(file, &control));
        sent.collect::<Result<_, _>>().map_err(YondaError::new)
    }
    #[cfg(not(unix))]
    {
        let _ = (host, ssh_args, files);
        Err(YondaError::new("copying files is not available on this platform yet"))
    }
}

/// One connection to a host's windows.
#[derive(uniffi::Object)]
pub struct WindowConnection {
    client: Arc<yonda_client::WindowClient>,
}

#[uniffi::export]
impl WindowConnection {
    /// Connects through the system `ssh`, sharing `yonda up`'s connection when one is open.
    /// `host` is anything `ssh <host>` accepts. Does not wait for the host; the observer hears
    /// `connected`, or `disconnected` with the reason.
    #[uniffi::constructor]
    pub fn connect(
        host: String,
        ssh_args: Vec<String>,
        remote_yonda: Option<String>,
        observer: Arc<dyn WindowObserver>,
    ) -> Result<Arc<Self>, YondaError> {
        #[cfg(unix)]
        {
            use yonda_unix::ssh_control::SshControl;
            let control = SshControl::new(&host, &ssh_args, &SshControl::default_state_directory()).giving_up();
            let client = yonda_unix::connect::over_system_ssh(
                &control,
                remote_yonda.as_deref(),
                Arc::new(ObserverBridge(observer)),
                &yonda_unix::settings::client(),
            )
            .map_err(|error| YondaError::new(format!("could not start ssh: {error}")))?;
            Ok(Arc::new(WindowConnection { client }))
        }
        #[cfg(not(unix))]
        {
            let _ = (host, ssh_args, remote_yonda, ObserverBridge(observer));
            Err(YondaError::new("connecting is not available on this platform yet"))
        }
    }

    pub fn list(&self) -> Result<(), YondaError> {
        self.client.list().map_err(YondaError::new)
    }

    /// Starts receiving `window`, replacing the one being received, if any.
    pub fn open(&self, window: u32, options: CaptureOptions) -> Result<(), YondaError> {
        self.client.open(window, options.into()).map_err(YondaError::new)
    }

    pub fn close_window(&self) -> Result<(), YondaError> {
        self.client.close_window().map_err(YondaError::new)
    }

    /// Have the host do one of its `deeds` to a window, open here or not. `app` is the bundle
    /// identifier it was listed with, or else the name, and `sure` that the person wants it
    /// although an agent is at work there. The observer hears `acted` some seconds later.
    pub fn act(&self, window: u32, app: String, what: String, sure: bool) -> Result<(), YondaError> {
        self.client.act(window, &app, &what, sure).map_err(YondaError::new)
    }

    pub fn input(&self, event: InputEvent) -> Result<(), YondaError> {
        self.client.input(event.into()).map_err(YondaError::new)
    }

    /// Ask for a frame a decoder can start from, after losing or failing to decode some.
    pub fn request_keyframe(&self) -> Result<(), YondaError> {
        self.client.request_keyframe().map_err(YondaError::new)
    }

    /// Tell the host that the frame carrying `timestamp_us` has been shown: what it paces
    /// the stream by.
    pub fn shown(&self, timestamp_us: u64) -> Result<(), YondaError> {
        self.client.shown(timestamp_us).map_err(YondaError::new)
    }

    /// Tell the host that nobody can see the picture, or that somebody can again: it sends
    /// none meanwhile. It holds for this connection, whatever window is open.
    pub fn rest(&self, resting: bool) -> Result<(), YondaError> {
        self.client.rest(resting).map_err(YondaError::new)
    }

    /// Limit an automatic stream while the person works in another window.
    pub fn background(&self, bitrate: Option<u32>) -> Result<(), YondaError> {
        self.client.background(bitrate).map_err(YondaError::new)
    }

    /// Tell the host whether to send what sounds in the window that is open. It holds for
    /// this connection, whatever window is open. The observer hears `hears`.
    pub fn hear(&self, on: bool) -> Result<(), YondaError> {
        self.client.hear(on).map_err(YondaError::new)
    }

    /// The next 20 ms of sound, to be asked for shortly before it is to be played.
    pub fn next_sound(&self) -> SoundTurn {
        self.client.next_sound().into()
    }

    /// Ends the connection. The observer hears `disconnected(nil)`.
    pub fn disconnect(&self) {
        self.client.disconnect();
    }
}
