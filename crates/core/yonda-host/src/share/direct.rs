//! The seam for a second way to a client: one where nothing waits behind anything else, for
//! the video and for what the client says about it and does to the window.
//!
//! A session knows this much of it and no more. What provides one implements these two
//! traits (QUIC does, in `yonda-direct`), and whoever assembles a host hands an [`Offers`]
//! to [`serve`](super::serve). Without one, everything stays on the connection the client
//! came in on.

use std::io;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use yonda_protocol::attach::{ClientMessage, VideoFrame};
pub use yonda_protocol::record::{PathState, Span};
use yonda_protocol::sound::SoundPacket;
use yonda_protocol::strategy::Choice;

/// Why a frame was not sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotSent {
    /// More than the caller allows is still waiting to go out: the path is not keeping up.
    Waiting,
    /// The connection is gone.
    Gone,
}

/// How a frame was cut up to be sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sent {
    pub pieces: usize,
    /// How many were sent beside those, to stand in for any that are lost.
    pub spares: usize,
}

/// Where clients are offered such a connection.
///
/// Seam (technology): implemented by whatever carries such a connection (QUIC, in `yonda-direct`).
pub trait Offers: Send + Sync {
    /// What a client is told so that it can come: the port to come to, and the certificate
    /// it will be shown there.
    fn port(&self) -> u16;
    fn certificate(&self) -> String;
    /// Makes an offer: a token to give one client, and where its connection turns up each
    /// time it takes the offer; a later one replaces the one before.
    fn offer(&self) -> io::Result<(String, Receiver<Arc<dyn Link>>)>;
    /// Ends an offer.
    fn withdraw(&self, token: &str);
    /// The transport strategy connections are carried with, as a choice of one is written
    /// (`yonda_protocol::strategy`).
    fn transport(&self) -> String;
    /// Carries connections with `transport` from now on: the ones there are too, which go
    /// on where they are with what a new connection would start with. An error says why
    /// not, and then nothing has changed.
    fn choose(&self, transport: &Choice) -> Result<(), String>;
}

/// One client's connection, once it has taken the offer.
///
/// Seam (technology): implemented by whatever carries such a connection (QUIC, in `yonda-direct`).
pub trait Link: Send + Sync {
    /// What the client says over this connection, until it ends. To be taken once.
    fn messages(&self) -> Option<Receiver<ClientMessage>>;
    /// Sends a frame of `stream`, unless more than `most_waiting` bytes of earlier ones have
    /// yet to leave: then the path carries less than is being sent, and a frame added behind
    /// them would only arrive late. `spares` says how many spare pieces a frame of so many
    /// pieces is to have (`yonda_protocol::datagram::split_with_spares`).
    fn send(
        &self,
        stream: u8,
        frame: &VideoFrame,
        most_waiting: usize,
        spares: &dyn Fn(usize) -> usize,
    ) -> Result<Sent, NotSent>;
    /// Sends the last of `packets` of `stream`'s sound in a datagram, with as many of those
    /// before it as fit (`yonda_protocol::datagram::split_sound`), whatever still waits to
    /// leave. Returns how many bytes it was, 0 if not even the last one fits.
    fn send_sound(&self, stream: u8, packets: &[SoundPacket]) -> Result<usize, NotSent>;
    /// Sends a datagram that carries nothing, of `bytes` or as many of them as one holds:
    /// the `index`th of probe `cluster`, marked as `stream`'s
    /// (`yonda_protocol::datagram::padding`). Returns how many bytes it was.
    fn pad(&self, stream: u8, cluster: u32, index: u16, bytes: usize) -> Result<usize, NotSent>;
    /// What the connection has measured of its path.
    fn path(&self) -> PathState;
    /// What the path did since the span that began at `at_ms`, or for as long as is kept.
    fn record(&self, at_ms: Option<u64>) -> Vec<Span>;
    /// How long ago the moment was that the times in [`record`](Link::record) count from:
    /// what places them among everything else that happened to the stream.
    fn age(&self) -> Duration;
    fn close(&self);
}
