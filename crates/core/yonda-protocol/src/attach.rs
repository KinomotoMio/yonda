//! The two-way channel a client opens to work with the host's windows (`yonda host attach`).
//!
//! Unlike the port stream, both sides talk, and video does not fit in JSON lines. So the
//! channel carries frames: a 4-byte big-endian length, one byte saying what kind of frame it
//! is, then the payload. Control frames hold one JSON message; video and sound are binary.

use std::io::{self, Read, Write};

use serde::{Deserialize, Serialize};

/// Why a host cannot do what it is asked, where a person there has to change something first.
/// Said on another machine than the one that it is about, so the client finds the words.
pub mod refusal {
    /// The system there does not let Yonda click or type.
    pub const NO_CONTROL: &str = "noControl";
    /// The system there does not let Yonda see the screen.
    pub const NO_SCREEN: &str = "noScreen";
    /// No host program runs there.
    pub const NOT_SHARING: &str = "notSharing";

    /// What version 0.2.0 meant, which has only its sentences. They are copied from its source
    /// (tag `v0.2.0`) and stay as they are.
    pub fn of_0_2_0(message: &str) -> Option<&'static str> {
        if message.starts_with("Yonda is not allowed to control this Mac yet.") {
            Some(NO_CONTROL)
        } else if message.starts_with("Yonda is not allowed to see this Mac's screen yet.") {
            Some(NO_SCREEN)
        } else if message.contains(" is not sharing its windows. Open Yonda there") {
            // The name of the host comes first.
            Some(NOT_SHARING)
        } else {
            None
        }
    }
}

/// A frame whose payload is one JSON message ([`ClientMessage`] or [`ServerMessage`]).
pub const FRAME_CONTROL: u8 = 1;
/// A frame whose payload is one encoded picture ([`VideoFrame`]).
pub const FRAME_VIDEO: u8 = 2;
/// A frame whose payload is 20 ms of sound ([`SoundPacket`](crate::sound::SoundPacket)).
pub const FRAME_SOUND: u8 = 3;

/// Larger frames are treated as a broken stream, not allocated.
pub const MAX_FRAME_LENGTH: usize = 32 * 1024 * 1024;

/// Writes one frame. The caller flushes.
pub fn write_frame(writer: &mut impl Write, kind: u8, payload: &[u8]) -> io::Result<()> {
    let length = u32::try_from(payload.len() + 1).map_err(|_| io::Error::other("frame too large"))?;
    writer.write_all(&length.to_be_bytes())?;
    writer.write_all(&[kind])?;
    writer.write_all(payload)
}

/// Reads one frame: its kind and payload. `Ok(None)` means the other side closed the channel
/// between frames; closing in the middle of one is an error.
pub fn read_frame(reader: &mut impl Read) -> io::Result<Option<(u8, Vec<u8>)>> {
    let mut header = [0u8; 4];
    let mut filled = 0;
    while filled < header.len() {
        match reader.read(&mut header[filled..]) {
            Ok(0) if filled == 0 => return Ok(None),
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(count) => filled += count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    let length = u32::from_be_bytes(header) as usize;
    if length == 0 || length > MAX_FRAME_LENGTH {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("frame of {length} bytes"),
        ));
    }
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body)?;
    let kind = body.remove(0);
    Ok(Some((kind, body)))
}

/// What a [`WindowInfo`] describes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WindowKind {
    /// One window of one application.
    #[default]
    Window,
    /// Everything one display shows: all its windows, the menu bar, the desktop behind them.
    Display,
}

/// Something on the host that can be opened and worked in: a window, or a whole display.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowInfo {
    pub id: u32,
    pub title: String,
    /// The application the window belongs to. For a display, a word that groups displays.
    pub app: String,
    /// What the system knows that application by, which is the same in every language.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle: Option<String>,
    /// Size in points, as the host lays it out.
    pub width: u32,
    pub height: u32,
    /// Left out by hosts that only know windows.
    #[serde(default)]
    pub kind: WindowKind,
    /// What the host would do with it if asked ([`ClientMessage::Act`]): [`CLOSE`], [`QUIT`],
    /// or something a later version knows. Nothing from a host that cannot, or may not now.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deeds: Vec<String>,
}

/// Close the window, as its close button does.
pub const CLOSE: &str = "close";
/// Quit the application it belongs to, as its menu does.
pub const QUIT: &str = "quit";

impl WindowInfo {
    /// What tells its application from others: the bundle identifier, or else the name.
    pub fn application(&self) -> &str {
        self.bundle.as_deref().unwrap_or(&self.app)
    }
}

/// What came of [`ClientMessage::Act`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ActCame {
    /// The window is closed, or the application has quit.
    Done,
    /// The application asks the person something first, such as whether to save.
    Asks,
    /// It is still there, or was not one to do this to.
    Stays,
    /// It cannot be reached now: it is on another desktop of the host.
    Elsewhere,
    /// It was not there any more, or is another application's by now. Nothing was touched.
    Gone,
    /// An agent is at work in this application, and `sure` was not said. Nothing was touched.
    Agent,
    /// Something a later version says.
    #[serde(other)]
    Unknown,
}

/// How the client wants a window delivered. Every field is a wish; the host does what it can.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureOptions {
    /// Largest picture, in pixels, the client can make use of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frames_per_second: Option<u32>,
    /// Bits per second to hold to, whatever the connection does. Left out, the host works
    /// out what the connection carries and keeps adjusting: that is the normal way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bitrate: Option<u32>,
}

/// Something the person did to the window.
///
/// Positions are fractions of the picture, (0, 0) at the top left and (1, 1) at the bottom
/// right, so they mean the same whatever size either side shows the window at. Keys are USB
/// HID keyboard usages (see [`crate::keys`]): the one numbering no platform owns.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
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
    /// `modifiers` is a set of [`crate::keys::modifier`] bits held while the key changed.
    Key {
        usage: u16,
        down: bool,
        modifiers: u8,
    },
    /// Text to type as if it came from the keyboard — how composed input (Chinese, emoji)
    /// reaches the host without the host's input method being involved.
    Text {
        text: String,
    },
    /// What the person has on their own clipboard, said just before the keys that paste it:
    /// it is to be on the host's by the time they arrive. Hosts that do not know it paste
    /// what they had.
    Clipboard {
        clipboard: Clipboard,
    },
}

/// What a clipboard holds, as far as it is carried from one machine to the other.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Clipboard {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// A picture, such as a screenshot: a PNG file in base64.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub png: Option<String>,
    /// Files, by their paths on the machine this is sent to, where they are already. `text`
    /// has the same paths, one a line, for a host that does not know of files. Not said by a
    /// host.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
}

impl Clipboard {
    /// The most that is carried. It goes the way keys go, and those behind it wait.
    pub const MOST: usize = 12 * 1024 * 1024;

    /// Whether there is anything in it to carry, and not too much.
    pub fn is_worth_carrying(&self) -> bool {
        let length = |part: &Option<String>| part.as_ref().map_or(0, String::len);
        let files: usize = self.files.iter().map(String::len).sum();
        (1..=Self::MOST).contains(&(length(&self.text) + length(&self.png) + files))
    }
}

/// Client → host.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ClientMessage {
    /// Ask for the windows that can be opened.
    List,
    /// Start receiving one window. A connection shows one window at a time; opening another
    /// closes the current one.
    Open {
        window: u32,
        #[serde(default)]
        options: CaptureOptions,
    },
    Close,
    /// This side is still there, said every so often. A laptop whose lid was closed says no
    /// goodbye, and its connection can stay open at the host for minutes. Hosts that do not
    /// know it ignore it.
    Here,
    Input {
        event: InputEvent,
    },
    /// Ask for a picture this side can go on from. With `mend`, frames were lost on the
    /// way and one that builds only on frames this side said it decoded will do
    /// ([`VideoFrame::mends`]); without, nothing but a keyframe will, as when a decoder
    /// could make nothing of what it was given. A host from before `mend` sends a keyframe
    /// either way.
    Keyframe {
        #[serde(default, skip_serializing_if = "is_false")]
        mend: bool,
    },
    /// The frame carrying this timestamp has been shown. Tells the host how late its video is
    /// arriving, which is what it adjusts the stream by. Hosts that do not know it ignore it.
    Shown {
        #[serde(rename = "timestampUs")]
        timestamp_us: u64,
    },
    /// The first thing said on the direct connection a host offered with
    /// [`ServerMessage::Direct`]: the token from that offer, which shows this is the client
    /// the offer was made to.
    Direct {
        token: String,
    },
    /// The frame carrying this timestamp arrived whole when the client's own clock read
    /// `at_us` microseconds. That clock starts anywhere: only the time between two arrivals
    /// means anything, and set against the time between the two frames being sent it says
    /// whether a queue is building on the path. Hosts that do not know it ignore it.
    ///
    /// `decoded`: this side can decode it, because it is a keyframe, or mends, or follows
    /// frames it could decode. Frames after it may be built on it, which is what lets a
    /// host mend with less than a keyframe. Not said by a client from before there was
    /// such a thing, which is then never sent a frame that mends.
    Arrived {
        #[serde(rename = "timestampUs")]
        timestamp_us: u64,
        #[serde(rename = "atUs")]
        at_us: u64,
        #[serde(default, skip_serializing_if = "is_false")]
        decoded: bool,
    },
    /// A frame sent in datagrams will not arrive whole: `received` of its `pieces` did.
    /// Both are 0, and there is no timestamp, when nothing of it arrived. `gaps` is which
    /// did not, each run of them as the first piece and how many (see
    /// [`crate::datagram::Arrival::Incomplete`]). Says what kind of loss the path has,
    /// which the host keeps on record. Hosts that do not know it ignore it, and ones from
    /// before `gaps` pass over that.
    Incomplete {
        #[serde(rename = "timestampUs", default, skip_serializing_if = "Option::is_none")]
        timestamp_us: Option<u64>,
        received: u16,
        pieces: u16,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        gaps: Vec<(u16, u16)>,
    },
    /// Ask for the record of the latest stream this host sent, to this client or another,
    /// or of the one `back` streams before it: see [`crate::record`]. Hosts that keep no
    /// record do not know this and say nothing.
    Report {
        #[serde(default, skip_serializing_if = "is_zero")]
        back: u32,
    },
    /// A datagram of a probe arrived, the `index`th of `cluster`, when the client's own
    /// clock read `at_us` microseconds: the clock of [`ClientMessage::Arrived`]. How fast
    /// a probe's datagrams arrive, set against how fast they were sent, says what the path
    /// carries. Hosts that send no probes are never told this.
    Probed {
        cluster: u32,
        index: u16,
        #[serde(rename = "atUs")]
        at_us: u64,
    },
    /// Have this host pace its streams by `pacing`, carry its direct connections with
    /// `transport`, or answer a loss with `repair`, from now until it is started again: a
    /// strategy by name with what is set on it, as [`crate::strategy::Choice`] reads it.
    /// Without any, only ask what it uses. Answered with [`ServerMessage::Chosen`]; hosts
    /// that do not know this say nothing, and ones from before `transport` or `repair`
    /// answer without it.
    Choose {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pacing: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        transport: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repair: Option<String>,
    },
    /// Nobody can see what this client is sent (`resting`), or somebody can again. A host
    /// sends no picture meanwhile, and goes on from the present afterwards. It holds for
    /// the connection, also for a window opened later, until said otherwise. Hosts that do
    /// not know it go on sending.
    Rest {
        resting: bool,
    },
    /// Limit this connection's automatic rate while another picture has priority.
    /// None removes the ceiling. Older hosts skip this message.
    Background {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bitrate: Option<u32>,
    },
    /// The client would hear what sounds in the window it has open, in one of these
    /// `codecs` ([`crate::sound::OPUS`]), or, without any, not any more. Like
    /// [`ClientMessage::Rest`] it holds for the connection until said again, and is answered
    /// with [`ServerMessage::Sound`]. Hosts that do not know it say nothing and send none.
    Hear {
        #[serde(default)]
        codecs: Vec<String>,
    },
    /// Do one of its [`WindowInfo::deeds`] to a window, whether or not it is the one open, and
    /// answer with [`ServerMessage::Acted`]. Hosts that do not know this say nothing; they offer
    /// no deeds either.
    Act {
        window: u32,
        /// The application the person saw it belong to ([`WindowInfo::application`]). The number
        /// may be another window's by now.
        app: String,
        what: String,
        /// The person was told that an agent is at work there, and wants it all the same.
        #[serde(default, skip_serializing_if = "is_false")]
        sure: bool,
    },
}

fn is_zero(number: &u32) -> bool {
    *number == 0
}

fn is_false(said: &bool) -> bool {
    !*said
}

/// Host → client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ServerMessage {
    Hello {
        version: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hostname: Option<String>,
    },
    Windows {
        windows: Vec<WindowInfo>,
        /// Whether the host's screen is locked, or shows another person's session: its
        /// windows cannot be used then. Left out by a host that cannot tell, or is from
        /// before it was said.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        locked: Option<bool>,
    },
    /// Video frames for `window` follow. `width` and `height` are the picture's, in pixels.
    /// `stream` is the number its frames carry when they come in datagrams, which do not
    /// keep their place among messages: a frame with another number belongs to a window
    /// opened before or after this one.
    Opened {
        window: u32,
        width: u32,
        height: u32,
        codec: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stream: Option<u8>,
    },
    /// The window's stream ended: it was closed here or on the host, or could not be captured.
    Closed { reason: String },
    /// The person copied something in what they are shown, and this is what the host's
    /// clipboard holds now.
    Clipboard { clipboard: Clipboard },
    /// A request could not be carried out. The connection stays usable. `message` is for whoever
    /// knows nothing better; for what the client may have better words for, `code` is one of
    /// those in [`refusal`]. A host of version 0.2.0 sends none, and there will be others.
    Error {
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<String>,
    },
    /// The host also listens for a direct connection (QUIC, over UDP) on `port`, at the
    /// address this connection reached it at. A client that can get there says so with
    /// [`ClientMessage::Direct`] on that connection, and from then on video comes over it,
    /// in datagrams (see [`crate::datagram`]), and what the client says about the stream
    /// may go over it too. `certificate` is the one the host will present there, in
    /// hexadecimal DER: no other is to be trusted. A client that cannot, or does not know
    /// this message, carries on as before.
    Direct {
        port: u16,
        certificate: String,
        token: String,
    },
    /// How the stream is doing, about once a second while a client reports what it shows:
    /// how long frames take to be shown, and what the host is aiming for because of it.
    Stats {
        /// The host sends these every second whatever happens, so a client that hears none
        /// for a few seconds knows the connection has stopped carrying. Older hosts sent
        /// them only in answer to reports, and went quiet whenever the picture did.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        steady: bool,
        #[serde(rename = "delayMs")]
        delay_ms: u32,
        /// Bits per second the host is aiming for.
        bitrate: u32,
        /// Bits per second it has actually been sending, which is less while little changes
        /// on screen and can be more when a great deal does.
        #[serde(rename = "sentBitrate", default)]
        sent_bitrate: u32,
        #[serde(rename = "framesPerSecond")]
        frames_per_second: u32,
    },
    /// The record asked for with [`ClientMessage::Report`], as the text of
    /// [`crate::record`]; none if there has been no such stream.
    Report {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        record: Option<String>,
    },
    /// What this host paces its streams by and carries its direct connections with, after
    /// [`ClientMessage::Choose`]; no `transport` from a host that offers no such connection.
    /// With a `problem`, something asked for could not be had and that did not change.
    Chosen {
        pacing: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        transport: Option<String>,
        /// What a loss is answered with; not said by a host from before there was a choice.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repair: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        problem: Option<String>,
    },
    /// Whether the sound of `stream` follows, and in which `codec`: none if none does. With
    /// a `problem` it was asked for and cannot be had. Said after each
    /// [`ServerMessage::Opened`] to a client that ever said [`ClientMessage::Hear`], in
    /// answer to that while a window is open, and when sound that was coming ends.
    Sound {
        stream: u8,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        codec: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        problem: Option<String>,
    },
    /// What came of [`ClientMessage::Act`], some seconds after it.
    Acted {
        window: u32,
        what: String,
        came: ActCame,
        /// Why, where there is more to say. With [`ActCame::Agent`], what people call the
        /// agents, with commas between them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },
}

impl ClientMessage {
    pub fn encode(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }

    /// `None` for messages this version does not understand.
    pub fn decode(payload: &[u8]) -> Option<Self> {
        serde_json::from_slice(payload).ok()
    }
}

impl ServerMessage {
    pub fn encode(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }

    /// `None` for messages this version does not understand.
    pub fn decode(payload: &[u8]) -> Option<Self> {
        serde_json::from_slice(payload).ok()
    }
}

/// One encoded picture. For the `h264` codec, `data` is an Annex B byte stream, and a
/// keyframe carries its parameter sets, so a decoder can start at any keyframe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoFrame {
    pub keyframe: bool,
    /// The frame builds only on frames the client has said it decoded
    /// ([`ClientMessage::Arrived`]): a client that could not use the frames before it can
    /// go on from this one, as it can from a keyframe, and for the bits of any other
    /// frame. Never said to a client that has not said what it decoded.
    pub mends: bool,
    /// When the picture was captured, in microseconds on the host's clock.
    pub timestamp_us: u64,
    pub data: Vec<u8>,
}

impl VideoFrame {
    const HEADER: usize = 9;

    pub fn encode(&self) -> Vec<u8> {
        let mut payload = Vec::with_capacity(Self::HEADER + self.data.len());
        payload.push(u8::from(self.keyframe) | u8::from(self.mends) << 1);
        payload.extend_from_slice(&self.timestamp_us.to_be_bytes());
        payload.extend_from_slice(&self.data);
        payload
    }

    pub fn decode(mut payload: Vec<u8>) -> Option<Self> {
        if payload.len() < Self::HEADER {
            return None;
        }
        let keyframe = payload[0] & 1 == 1;
        let mends = payload[0] & 2 == 2;
        let timestamp_us = u64::from_be_bytes(payload[1..Self::HEADER].try_into().ok()?);
        payload.drain(..Self::HEADER);
        Some(VideoFrame {
            keyframe,
            mends,
            timestamp_us,
            data: payload,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_survive_a_round_trip_back_to_back() {
        let mut wire = Vec::new();
        write_frame(&mut wire, FRAME_CONTROL, b"{}").unwrap();
        write_frame(&mut wire, FRAME_VIDEO, &[]).unwrap();
        write_frame(&mut wire, FRAME_VIDEO, &[7; 70_000]).unwrap();

        let mut reader = wire.as_slice();
        assert_eq!(read_frame(&mut reader).unwrap(), Some((FRAME_CONTROL, b"{}".to_vec())));
        assert_eq!(read_frame(&mut reader).unwrap(), Some((FRAME_VIDEO, Vec::new())));
        assert_eq!(read_frame(&mut reader).unwrap(), Some((FRAME_VIDEO, vec![7; 70_000])));
        assert_eq!(read_frame(&mut reader).unwrap(), None);
    }

    /// Hands out one byte per read, as a slow connection may.
    struct Trickle<'a>(&'a [u8]);

    impl Read for Trickle<'_> {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            let Some((first, rest)) = self.0.split_first() else {
                return Ok(0);
            };
            buffer[0] = *first;
            self.0 = rest;
            Ok(1)
        }
    }

    #[test]
    fn a_frame_arriving_in_pieces_is_still_one_frame() {
        let mut wire = Vec::new();
        write_frame(&mut wire, FRAME_CONTROL, b"hello").unwrap();
        assert_eq!(
            read_frame(&mut Trickle(&wire)).unwrap(),
            Some((FRAME_CONTROL, b"hello".to_vec()))
        );
    }

    #[test]
    fn a_stream_cut_mid_frame_is_an_error_not_an_end() {
        let mut wire = Vec::new();
        write_frame(&mut wire, FRAME_CONTROL, b"hello").unwrap();
        assert!(read_frame(&mut &wire[..2]).is_err());
        assert!(read_frame(&mut &wire[..7]).is_err());
    }

    #[test]
    fn absurd_lengths_are_rejected_before_allocating() {
        assert!(read_frame(&mut &[0xFF, 0xFF, 0xFF, 0xFF, 1][..]).is_err());
        assert!(read_frame(&mut &[0, 0, 0, 0][..]).is_err());
    }

    #[test]
    fn messages_read_as_documented() {
        assert_eq!(
            String::from_utf8(ClientMessage::List.encode()).unwrap(),
            r#"{"type":"list"}"#
        );
        assert_eq!(
            ClientMessage::decode(br#"{"type":"open","window":42}"#),
            Some(ClientMessage::Open {
                window: 42,
                options: CaptureOptions::default()
            })
        );
        let open = ClientMessage::Open {
            window: 42,
            options: CaptureOptions {
                max_width: Some(1920),
                max_height: None,
                frames_per_second: Some(30),
                bitrate: None,
            },
        };
        assert_eq!(
            String::from_utf8(open.encode()).unwrap(),
            r#"{"type":"open","window":42,"options":{"maxWidth":1920,"framesPerSecond":30}}"#
        );
        assert_eq!(ClientMessage::decode(&open.encode()), Some(open));

        let click = ClientMessage::Input {
            event: InputEvent::PointerDown {
                x: 0.5,
                y: 0.25,
                button: 0,
                clicks: 2,
            },
        };
        assert_eq!(
            String::from_utf8(click.encode()).unwrap(),
            r#"{"type":"input","event":{"kind":"pointerDown","x":0.5,"y":0.25,"button":0,"clicks":2}}"#
        );
        assert_eq!(ClientMessage::decode(&click.encode()), Some(click));

        let text = ClientMessage::Input {
            event: InputEvent::Text {
                text: "你好".to_string(),
            },
        };
        assert_eq!(ClientMessage::decode(&text.encode()), Some(text));
    }

    #[test]
    fn a_display_is_told_apart_and_older_hosts_list_only_windows() {
        let display = WindowInfo {
            id: 9,
            title: "Built-in Display".into(),
            app: "Desktop".into(),
            bundle: None,
            width: 1728,
            height: 1117,
            kind: WindowKind::Display,
            deeds: Vec::new(),
        };
        let text = String::from_utf8(
            ServerMessage::Windows {
                windows: vec![display.clone()],
                locked: None,
            }
            .encode(),
        )
        .unwrap();
        assert!(text.contains(r#""kind":"display""#), "{text}");
        assert!(!text.contains("locked"), "a host that cannot tell says nothing: {text}");
        assert_eq!(
            ServerMessage::decode(text.as_bytes()),
            Some(ServerMessage::Windows {
                windows: vec![display],
                locked: None
            })
        );

        let older = br#"{"type":"windows","windows":[{"id":7,"title":"t","app":"a","width":1,"height":1}]}"#;
        let Some(ServerMessage::Windows { windows, locked }) = ServerMessage::decode(older) else {
            panic!("expected windows")
        };
        assert_eq!(windows[0].kind, WindowKind::Window);
        assert_eq!(locked, None);
    }

    #[test]
    fn what_is_done_to_a_window_reads_as_agreed() {
        let window = |deeds: &[&str], bundle: Option<&str>| WindowInfo {
            id: 42,
            title: "t".into(),
            app: "Notes".into(),
            bundle: bundle.map(str::to_string),
            width: 1,
            height: 2,
            kind: WindowKind::Window,
            deeds: deeds.iter().map(|deed| deed.to_string()).collect(),
        };
        let text = |window: &WindowInfo| serde_json::to_string(window).unwrap();
        assert!(!text(&window(&[], None)).contains("deeds"));
        // One that only a later version knows does not cost the window.
        let later = window(&[CLOSE, "shade"], Some("com.example.notes"));
        assert!(
            text(&later).ends_with(r#""deeds":["close","shade"]}"#),
            "{}",
            text(&later)
        );
        assert_eq!(serde_json::from_str::<WindowInfo>(&text(&later)).unwrap(), later);
        assert_eq!(later.application(), "com.example.notes");
        assert_eq!(window(&[], None).application(), "Notes");

        let act = |sure| ClientMessage::Act {
            window: 42,
            app: "a".into(),
            what: QUIT.into(),
            sure,
        };
        let plain = r#"{"type":"act","window":42,"app":"a","what":"quit"}"#;
        assert_eq!(act(false).encode(), plain.as_bytes());
        assert_eq!(ClientMessage::decode(plain.as_bytes()), Some(act(false)));
        assert_eq!(ClientMessage::decode(&act(true).encode()), Some(act(true)));

        let acted = |came, message| ServerMessage::Acted {
            window: 42,
            what: CLOSE.into(),
            came,
            message,
        };
        let done = r#"{"type":"acted","window":42,"what":"close","came":"done"}"#;
        assert_eq!(acted(ActCame::Done, None).encode(), done.as_bytes());
        let agent = acted(ActCame::Agent, Some("Codex".into()));
        assert_eq!(ServerMessage::decode(&agent.encode()), Some(agent));
        let later = done.replace("done", "postponed");
        assert_eq!(
            ServerMessage::decode(later.as_bytes()),
            Some(acted(ActCame::Unknown, None))
        );
    }

    #[test]
    fn a_host_says_with_its_windows_whether_it_is_locked() {
        for (locked, text) in [
            (Some(true), r#"{"type":"windows","windows":[],"locked":true}"#),
            (Some(false), r#"{"type":"windows","windows":[],"locked":false}"#),
            (None, r#"{"type":"windows","windows":[]}"#),
        ] {
            let message = ServerMessage::Windows {
                windows: Vec::new(),
                locked,
            };
            assert_eq!(String::from_utf8(message.encode()).unwrap(), text);
            assert_eq!(ServerMessage::decode(text.as_bytes()), Some(message));
        }
    }

    #[test]
    fn pacing_messages_have_the_expected_shape() {
        let shown = ClientMessage::Shown { timestamp_us: 42 };
        assert_eq!(
            String::from_utf8(shown.encode()).unwrap(),
            r#"{"type":"shown","timestampUs":42}"#
        );
        assert_eq!(ClientMessage::decode(&shown.encode()), Some(shown));
        let stats = ServerMessage::Stats {
            steady: false,
            delay_ms: 120,
            bitrate: 4_000_000,
            sent_bitrate: 900_000,
            frames_per_second: 30,
        };
        assert_eq!(
            String::from_utf8(stats.encode()).unwrap(),
            r#"{"type":"stats","delayMs":120,"bitrate":4000000,"sentBitrate":900000,"framesPerSecond":30}"#
        );
        assert_eq!(ServerMessage::decode(&stats.encode()), Some(stats));
        let rest = ClientMessage::Rest { resting: true };
        assert_eq!(
            String::from_utf8(rest.encode()).unwrap(),
            r#"{"type":"rest","resting":true}"#
        );
        assert_eq!(ClientMessage::decode(&rest.encode()), Some(rest));
        let steady = ServerMessage::Stats {
            steady: true,
            delay_ms: 1,
            bitrate: 2,
            sent_bitrate: 3,
            frames_per_second: 4,
        };
        assert_eq!(
            String::from_utf8(steady.encode()).unwrap(),
            r#"{"type":"stats","steady":true,"delayMs":1,"bitrate":2,"sentBitrate":3,"framesPerSecond":4}"#
        );
    }

    #[test]
    fn sound_is_asked_for_by_what_can_be_decoded() {
        let hear = |codecs: &[&str]| ClientMessage::Hear {
            codecs: codecs.iter().map(|codec| codec.to_string()).collect(),
        };
        let text = |message: &ClientMessage| String::from_utf8(message.encode()).unwrap();
        assert_eq!(text(&hear(&["opus"])), r#"{"type":"hear","codecs":["opus"]}"#);
        assert_eq!(text(&hear(&[])), r#"{"type":"hear","codecs":[]}"#);
        assert_eq!(ClientMessage::decode(br#"{"type":"hear"}"#), Some(hear(&[])));

        let sound = |codec: Option<&str>, problem: Option<&str>| ServerMessage::Sound {
            stream: 4,
            codec: codec.map(str::to_string),
            problem: problem.map(str::to_string),
        };
        for (message, text) in [
            (
                sound(Some("opus"), None),
                r#"{"type":"sound","stream":4,"codec":"opus"}"#,
            ),
            (sound(None, Some("no")), r#"{"type":"sound","stream":4,"problem":"no"}"#),
            (sound(None, None), r#"{"type":"sound","stream":4}"#),
        ] {
            assert_eq!(String::from_utf8(message.encode()).unwrap(), text);
            assert_eq!(ServerMessage::decode(text.as_bytes()), Some(message));
        }
    }

    #[test]
    fn a_record_is_asked_for_and_handed_over_as_text() {
        let latest = ClientMessage::Report { back: 0 };
        assert_eq!(String::from_utf8(latest.encode()).unwrap(), r#"{"type":"report"}"#);
        assert_eq!(ClientMessage::decode(&latest.encode()), Some(latest));
        let before = ClientMessage::Report { back: 2 };
        assert_eq!(
            String::from_utf8(before.encode()).unwrap(),
            r#"{"type":"report","back":2}"#
        );
        assert_eq!(ClientMessage::decode(&before.encode()), Some(before));

        let arrived = ClientMessage::Arrived {
            timestamp_us: 42,
            at_us: 1_000_500,
            decoded: false,
        };
        assert_eq!(
            String::from_utf8(arrived.encode()).unwrap(),
            r#"{"type":"arrived","timestampUs":42,"atUs":1000500}"#
        );
        assert_eq!(ClientMessage::decode(&arrived.encode()), Some(arrived));

        // What a client can decode and that it would be mended are said in fields a host
        // from before them passes over: it reads the same messages as it always did.
        let decoded = ClientMessage::Arrived {
            timestamp_us: 42,
            at_us: 1_000_500,
            decoded: true,
        };
        assert_eq!(
            String::from_utf8(decoded.encode()).unwrap(),
            r#"{"type":"arrived","timestampUs":42,"atUs":1000500,"decoded":true}"#
        );
        assert_eq!(ClientMessage::decode(&decoded.encode()), Some(decoded));
        assert_eq!(
            String::from_utf8(ClientMessage::Keyframe { mend: false }.encode()).unwrap(),
            r#"{"type":"keyframe"}"#
        );
        let mend = ClientMessage::Keyframe { mend: true };
        assert_eq!(
            String::from_utf8(mend.encode()).unwrap(),
            r#"{"type":"keyframe","mend":true}"#
        );
        assert_eq!(ClientMessage::decode(&mend.encode()), Some(mend));
        // A message that is its name alone, as `keyframe` was, is read with more beside it.
        assert_eq!(
            ClientMessage::decode(br#"{"type":"list","mend":true}"#),
            Some(ClientMessage::List)
        );

        let incomplete = ClientMessage::Incomplete {
            timestamp_us: Some(42),
            received: 3,
            pieces: 5,
            gaps: vec![(1, 2)],
        };
        assert_eq!(
            String::from_utf8(incomplete.encode()).unwrap(),
            r#"{"type":"incomplete","timestampUs":42,"received":3,"pieces":5,"gaps":[[1,2]]}"#
        );
        assert_eq!(ClientMessage::decode(&incomplete.encode()), Some(incomplete));
        assert_eq!(
            ClientMessage::decode(br#"{"type":"incomplete","received":0,"pieces":0}"#),
            Some(ClientMessage::Incomplete {
                timestamp_us: None,
                received: 0,
                pieces: 0,
                gaps: Vec::new(),
            })
        );

        let probed = ClientMessage::Probed {
            cluster: 3,
            index: 4,
            at_us: 5,
        };
        assert_eq!(
            String::from_utf8(probed.encode()).unwrap(),
            r#"{"type":"probed","cluster":3,"index":4,"atUs":5}"#
        );
        assert_eq!(ClientMessage::decode(&probed.encode()), Some(probed));

        let ask = ClientMessage::Choose {
            pacing: None,
            transport: None,
            repair: None,
        };
        assert_eq!(String::from_utf8(ask.encode()).unwrap(), r#"{"type":"choose"}"#);
        assert_eq!(ClientMessage::decode(&ask.encode()), Some(ask));
        let choose = ClientMessage::Choose {
            pacing: Some("gcc:start=1000000".to_string()),
            transport: None,
            repair: None,
        };
        assert_eq!(
            String::from_utf8(choose.encode()).unwrap(),
            r#"{"type":"choose","pacing":"gcc:start=1000000"}"#
        );
        assert_eq!(ClientMessage::decode(&choose.encode()), Some(choose));
        let carry = ClientMessage::Choose {
            pacing: None,
            transport: Some("none".to_string()),
            repair: None,
        };
        assert_eq!(
            String::from_utf8(carry.encode()).unwrap(),
            r#"{"type":"choose","transport":"none"}"#
        );
        assert_eq!(ClientMessage::decode(&carry.encode()), Some(carry));
        let chosen = ServerMessage::Chosen {
            pacing: "steps".to_string(),
            transport: None,
            repair: None,
            problem: None,
        };
        assert_eq!(
            String::from_utf8(chosen.encode()).unwrap(),
            r#"{"type":"chosen","pacing":"steps"}"#
        );
        assert_eq!(ServerMessage::decode(&chosen.encode()), Some(chosen));
        let carried = ServerMessage::Chosen {
            pacing: "steps".to_string(),
            transport: Some("bbr".to_string()),
            repair: None,
            problem: None,
        };
        assert_eq!(
            String::from_utf8(carried.encode()).unwrap(),
            r#"{"type":"chosen","pacing":"steps","transport":"bbr"}"#
        );
        assert_eq!(ServerMessage::decode(&carried.encode()), Some(carried));
        let mended = ClientMessage::Choose {
            pacing: None,
            transport: None,
            repair: Some("ltr".to_string()),
        };
        assert_eq!(
            String::from_utf8(mended.encode()).unwrap(),
            r#"{"type":"choose","repair":"ltr"}"#
        );
        assert_eq!(ClientMessage::decode(&mended.encode()), Some(mended));
        let mending = ServerMessage::Chosen {
            pacing: "steps".to_string(),
            transport: None,
            repair: Some("keyframe".to_string()),
            problem: None,
        };
        assert_eq!(
            String::from_utf8(mending.encode()).unwrap(),
            r#"{"type":"chosen","pacing":"steps","repair":"keyframe"}"#
        );
        assert_eq!(ServerMessage::decode(&mending.encode()), Some(mending));

        let none = ServerMessage::Report { record: None };
        assert_eq!(String::from_utf8(none.encode()).unwrap(), r#"{"type":"report"}"#);
        assert_eq!(ServerMessage::decode(&none.encode()), Some(none));
        let some = ServerMessage::Report {
            record: Some("{\"yonda_record\":1}\n".to_string()),
        };
        assert_eq!(ServerMessage::decode(&some.encode()), Some(some));
    }

    #[test]
    fn server_messages_survive_a_round_trip() {
        let messages = [
            ServerMessage::Hello {
                version: 1,
                hostname: Some("pro".to_string()),
            },
            ServerMessage::Windows {
                windows: vec![WindowInfo {
                    id: 7,
                    title: "main.rs — yonda".into(),
                    app: "Zed".into(),
                    bundle: None,
                    width: 1440,
                    height: 900,
                    kind: WindowKind::Window,
                    deeds: Vec::new(),
                }],
                locked: Some(true),
            },
            ServerMessage::Opened {
                window: 7,
                width: 2880,
                height: 1800,
                codec: "h264".into(),
                stream: None,
            },
            ServerMessage::Closed {
                reason: "the window was closed".into(),
            },
            ServerMessage::Error {
                message: "no such window".into(),
                code: Some("noScreen".into()),
            },
        ];
        for message in messages {
            assert_eq!(ServerMessage::decode(&message.encode()), Some(message));
        }
    }

    #[test]
    fn unknown_messages_are_ignored() {
        assert_eq!(ClientMessage::decode(br#"{"type":"something-newer"}"#), None);
        assert_eq!(ServerMessage::decode(br#"{"type":"something-newer"}"#), None);
        assert_eq!(ServerMessage::decode(b"not json"), None);
    }

    #[test]
    fn video_frames_survive_a_round_trip() {
        let frame = VideoFrame {
            keyframe: true,
            mends: false,
            timestamp_us: 1_234_567_890_123,
            data: vec![0, 0, 0, 1, 0x67, 0x42],
        };
        assert_eq!(VideoFrame::decode(frame.encode()), Some(frame));
        let empty = VideoFrame {
            keyframe: false,
            mends: false,
            timestamp_us: 0,
            data: Vec::new(),
        };
        // Whether it mends rides in the byte that says whether it is a keyframe, where a
        // reader from before there was such a thing looks at the one bit it knows.
        let mending = VideoFrame {
            keyframe: false,
            mends: true,
            timestamp_us: 9,
            data: vec![1],
        };
        assert_eq!(mending.encode()[0], 2);
        assert_eq!(VideoFrame::decode(mending.encode()), Some(mending));
        assert_eq!(VideoFrame::decode(empty.encode()), Some(empty));
        assert_eq!(VideoFrame::decode(vec![1, 2, 3]), None);
    }

    #[test]
    fn a_clipboard_leaves_out_what_it_does_not_hold() {
        let copied = ServerMessage::Clipboard {
            clipboard: Clipboard {
                text: Some("你好".into()),
                ..Default::default()
            },
        };
        let text = String::from_utf8(copied.encode()).unwrap();
        assert_eq!(text, r#"{"type":"clipboard","clipboard":{"text":"你好"}}"#);
        assert_eq!(ServerMessage::decode(text.as_bytes()), Some(copied));

        let of = |length| Clipboard {
            text: Some("x".repeat(length)),
            ..Default::default()
        };
        assert!(of(1).is_worth_carrying() && of(Clipboard::MOST).is_worth_carrying());
        assert!(!of(0).is_worth_carrying() && !of(Clipboard::MOST + 1).is_worth_carrying());
        assert!(!Clipboard::default().is_worth_carrying());

        let files = |length| Clipboard {
            files: vec!["x".repeat(length)],
            ..Default::default()
        };
        assert!(files(1).is_worth_carrying() && !files(Clipboard::MOST + 1).is_worth_carrying());
        let text = String::from_utf8(serde_json::to_vec(&files(1)).unwrap()).unwrap();
        assert_eq!(text, r#"{"files":["x"]}"#);
    }
}
