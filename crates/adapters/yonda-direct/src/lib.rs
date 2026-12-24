//! The direct connection between a client and a host: QUIC over UDP.
//!
//! Everything else Yonda does rides inside the SSH connection, and that stays how a host is
//! reached and how it is known to be the right one. But a byte stream delivers in order, so
//! one lost packet holds up everything behind it, and for video that is a picture that
//! freezes and then plays out late. Here nothing waits for anything else: video and sound go in
//! datagrams, which are not sent again when lost, and what the client says goes on a stream
//! of its own.
//!
//! The host offers the connection over SSH: a port, the certificate it will present there,
//! and a token. The client trusts that certificate and no other, and the host serves
//! whoever brings the token, for as long as the offer stands: a client that loses the
//! connection, to a network that changed under it, makes another. So the SSH connection
//! vouches for both ends, and no key or name has to be set up for this.

pub mod observe;
mod open;

use std::collections::HashMap;
use std::io;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use quinn::rustls;
use quinn::rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio::runtime::Runtime;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use yonda_client::window::{Connector, Shortcut};
use yonda_host::share::{self, NotSent, PathState, Sent};
use yonda_protocol::attach::{ClientMessage, MAX_FRAME_LENGTH, VideoFrame};
use yonda_protocol::datagram::{self, Arrival, Assembler};
use yonda_protocol::sound::SoundPacket;
use yonda_protocol::strategy::{Choice, Layer, Parameter, Strategy, chosen};

/// The name in the host's certificate. Nothing is looked up by it: it only has to match.
const NAME: &str = "yonda";
/// A connection that says nothing for this long is gone, and is found out to be.
const SILENCE: Duration = Duration::from_secs(5);
const KEEP_ALIVE: Duration = Duration::from_secs(1);
/// How long a new connection has to say who it is, and a client to get through at all.
const PATIENCE: Duration = Duration::from_secs(3);
/// Room for datagrams waiting to be sent. What may actually wait is far less and is the
/// sender's to say (see [`Link::send`]): this only has to hold the largest frame.
const SEND_BUFFER: usize = 8 * 1024 * 1024;

fn runtime() -> &'static Runtime {
    static RUNTIME: OnceLock<Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("yonda-direct")
            .enable_all()
            .build()
            .expect("a runtime for the direct connection")
    })
}

/// How a connection is set up. `control` decides when packets may leave.
fn transport(control: Arc<observe::Observing>) -> Arc<quinn::TransportConfig> {
    let mut transport = quinn::TransportConfig::default();
    transport.max_idle_timeout(Some(SILENCE.try_into().expect("a short timeout")));
    transport.keep_alive_interval(Some(KEEP_ALIVE));
    transport.datagram_send_buffer_size(SEND_BUFFER);
    transport.datagram_receive_buffer_size(Some(SEND_BUFFER));
    transport.congestion_controller_factory(control);
    Arc::new(transport)
}

/// The transport strategy used when none is chosen.
const DEFAULT_TRANSPORT: &str = "none";

/// The strategies there are for deciding when packets of the direct connection may leave,
/// each saying what it does, when to choose it, where it comes from and what can be set.
pub fn strategies() -> Vec<Strategy> {
    let initial_window = || Parameter {
        name: "initial-window".to_string(),
        description: "Bytes allowed on their way before anything has been acknowledged. A keyframe larger than this \
                      takes more than one round trip to leave at the start. The standard value is ten packets; more is \
                      sharp sooner and is more than a slow path wants all at once."
            .to_string(),
        unit: "bytes".to_string(),
        default: 12_000.0,
        least: 2_400.0,
        most: 1_000_000.0,
    };
    vec![
        Strategy {
            name: "cubic".to_string(),
            layer: Layer::Transport,
            summary: "Takes every lost packet for congestion, and sends less after each.".to_string(),
            description: "The standard one, and the library's own default. Right for paths that \
                          lose packets only when they are overfull. Known to do badly: its window grows only while it is \
                          full, which a screen at rest never does, so on a home network it was seen to stay at 19 to 33 kB, \
                          less than a keyframe, and frames were left out for it; on a wireless or mobile path that \
                          loses a packet in fifty for reasons of its own, its window shrinks at each loss and does not \
                          recover between them. On such a path it was seen to fall to 10 kB at 280 ms there and back, \
                          which carries about 300 kbit/s. (`bbr` carried 7 Mbit/s between the same two machines a \
                          little later, but over another relay: the two have not been compared on one path.)"
                .to_string(),
            source: "CUBIC, RFC 9438 (and RFC 9002 for QUIC's loss recovery around it). The implementation is quinn's \
                     (quinn-proto 0.11, `congestion::Cubic`)."
                .to_string(),
            default: false,
            experimental: false,
            parameters: vec![initial_window()],
        },
        Strategy {
            name: "bbr".to_string(),
            layer: Layer::Transport,
            summary: "Works out what the path delivers and how long it takes, and sends at that, whatever is lost.".to_string(),
            description: "For paths that lose packets without being overfull: it does not send less for a loss, only for a \
                          falling delivery rate. On a mobile path with 2% loss it held 7 to 10 Mbit/s at thirty frames a \
                          second; it has not been compared with `cubic` on the same path. Known to do badly: it can take more than its share \
                          beside other traffic, and it fills a path's buffers more than a delay-based controller would. \
                          Not the default because the library marks its implementation experimental."
                .to_string(),
            source: "BBR version 1: Cardwell, Cheng, Gunn, Yeganeh and Jacobson, \"BBR: Congestion-Based Congestion \
                     Control\", ACM Queue, 2016. The implementation is quinn's (quinn-proto 0.11, `congestion::Bbr`), \
                     which its documentation calls \"Experimental! Use at your own risk.\""
                .to_string(),
            default: false,
            experimental: true,
            parameters: vec![initial_window()],
        },
        Strategy {
            name: "none".to_string(),
            layer: Layer::Transport,
            summary: "Holds nothing back: how much is sent is left to the pacing strategy alone.".to_string(),
            description: "The default: the pacing strategy sees how late frames are and how many are lost, and a second \
                          controller under it that is not told of the first held back what the first had room for. The window never moves, \
                          whatever is lost or late; packets are still spread out, at one and a quarter windows a round \
                          trip. Known to do badly: with the `fixed` pacing strategy nothing at all answers a path that \
                          carries less, and whatever shares that path pays for it; and a keyframe leaves as fast as \
                          the window allows, which a path with little room for a burst may not take."
                .to_string(),
            source: "This project: a controller for quinn (quinn-proto 0.11, `congestion::Controller`) that decides \
                     nothing. The arrangement, an application's rate control over a transport without one, is RTP over \
                     UDP's, which RFC 8083 and RFC 8836 set the conditions for."
                .to_string(),
            default: true,
            experimental: false,
            parameters: vec![Parameter {
                name: "window".to_string(),
                description: "Bytes allowed on their way unacknowledged, always. Far more than a stream has in flight, \
                              so that it never binds; smaller, it spreads a large frame out over more of a round trip."
                    .to_string(),
                unit: "bytes".to_string(),
                default: 16_000_000.0,
                least: 12_000.0,
                most: 4_000_000_000.0,
            }],
        },
    ]
}

/// Makes what `choice` names, with what it sets; the default for no choice.
fn control(choice: Option<&Choice>) -> Result<Arc<dyn quinn::congestion::ControllerFactory + Send + Sync>, String> {
    let controls = strategies();
    let default = Choice {
        name: DEFAULT_TRANSPORT.to_string(),
        ..Choice::default()
    };
    let (strategy, settings) = chosen(&controls, choice.unwrap_or(&default))?;
    Ok(match strategy.name.as_str() {
        "none" => Arc::new(open::Open {
            window: settings["window"] as u64,
        }),
        "bbr" => {
            let mut config = quinn::congestion::BbrConfig::default();
            config.initial_window(settings["initial-window"] as u64);
            Arc::new(config)
        }
        _ => {
            let mut config = quinn::congestion::CubicConfig::default();
            config.initial_window(settings["initial-window"] as u64);
            Arc::new(config)
        }
    })
}

fn other(error: impl std::fmt::Display) -> io::Error {
    io::Error::other(error.to_string())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.is_ascii() {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).ok())
        .collect()
}

/// Bytes nobody could guess, as text.
fn token() -> io::Result<String> {
    use std::io::Read;
    let mut bytes = [0u8; 32];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(hex(&bytes))
}

/// Binds a UDP socket on every address, version 6 and 4 alike where the system allows.
fn socket() -> io::Result<UdpSocket> {
    UdpSocket::bind((Ipv6Addr::UNSPECIFIED, 0)).or_else(|_| UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)))
}

/// Reads one length-prefixed message from a stream, as the window channel frames them.
async fn read_message(stream: &mut quinn::RecvStream) -> Option<ClientMessage> {
    loop {
        let mut length = [0u8; 4];
        stream.read_exact(&mut length).await.ok()?;
        let length = u32::from_be_bytes(length) as usize;
        if length == 0 || length > MAX_FRAME_LENGTH {
            return None;
        }
        let mut body = vec![0u8; length];
        stream.read_exact(&mut body).await.ok()?;
        // Kinds and messages from a later version are passed over, not an end.
        if let Some(message) = ClientMessage::decode(&body[1..]) {
            return Some(message);
        }
    }
}

fn frame_message(message: &ClientMessage) -> Vec<u8> {
    let mut bytes = Vec::new();
    let _ = yonda_protocol::attach::write_frame(&mut bytes, yonda_protocol::attach::FRAME_CONTROL, &message.encode());
    bytes
}

/// The offers that stand, by token: where each one's connections are handed over.
type Offered = Arc<Mutex<HashMap<String, Sender<Arc<dyn share::Link>>>>>;

/// The host's end: one UDP port for every client it offers a direct connection to.
pub struct Listener {
    endpoint: quinn::Endpoint,
    port: u16,
    certificate: String,
    offers: Offered,
    /// What decides when packets leave, on every connection of this port, with a record
    /// kept of what the path did whichever it is; and the strategy it is of now.
    control: Arc<observe::Observing>,
    chosen: Mutex<String>,
}

/// Told what became of connections that led nowhere, for whoever is finding out why.
pub type Notes = Arc<dyn Fn(String) + Send + Sync>;

impl Listener {
    /// Binds a port of the system's choosing. `chosen` is the transport strategy to use
    /// instead of the default one (see [`strategies`]); if it cannot be had, `notes` is told
    /// and the default is used.
    pub fn bind(chosen: Option<&Choice>, notes: Notes) -> io::Result<Arc<Self>> {
        let (made, chosen) = match control(chosen) {
            Ok(made) => (
                made,
                chosen.map_or_else(|| DEFAULT_TRANSPORT.to_string(), Choice::to_string),
            ),
            Err(error) => {
                notes(format!("{error}; using the default"));
                (control(None).map_err(other)?, DEFAULT_TRANSPORT.to_string())
            }
        };
        let control = observe::Observing::new(made);
        let transport = transport(Arc::clone(&control));
        let key = rcgen::generate_simple_self_signed(vec![NAME.to_string()]).map_err(other)?;
        let certificate = CertificateDer::from(key.cert.der().to_vec());
        let private = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.signing_key.serialize_der()));
        let mut config = quinn::ServerConfig::with_single_cert(vec![certificate.clone()], private).map_err(other)?;
        config.transport_config(transport);
        let socket = socket()?;
        let port = socket.local_addr()?.port();
        let endpoint = {
            let _inside = runtime().enter();
            quinn::Endpoint::new(
                quinn::EndpointConfig::default(),
                Some(config),
                socket,
                Arc::new(quinn::TokioRuntime),
            )?
        };
        let offers: Offered = Arc::default();
        runtime().spawn(accept(endpoint.clone(), Arc::clone(&offers), notes));
        Ok(Arc::new(Listener {
            endpoint,
            port,
            certificate: hex(&certificate),
            offers,
            control,
            chosen: Mutex::new(chosen),
        }))
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// The certificate clients are to trust, in hexadecimal DER.
    pub fn certificate(&self) -> &str {
        &self.certificate
    }

    /// Makes an offer: a token to give one client, and where its connection turns up each
    /// time it takes the offer; a later one replaces the one before. Dropping the receiver,
    /// or [`Listener::withdraw`], ends the offer.
    pub fn offer(&self) -> io::Result<(String, Receiver<Arc<dyn share::Link>>)> {
        let token = token()?;
        let (sender, receiver) = channel();
        self.offers.lock().unwrap().insert(token.clone(), sender);
        Ok((token, receiver))
    }

    pub fn withdraw(&self, token: &str) {
        self.offers.lock().unwrap().remove(token);
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.endpoint.close(0u32.into(), b"");
    }
}

async fn accept(endpoint: quinn::Endpoint, offers: Offered, notes: Notes) {
    while let Some(incoming) = endpoint.accept().await {
        let offers = Arc::clone(&offers);
        let notes = Arc::clone(&notes);
        tokio::spawn(async move {
            let connection = match incoming.await {
                Ok(connection) => connection,
                Err(error) => return notes(format!("a connection was begun and not completed: {error}")),
            };
            // Whoever it is has a few seconds to bring a token that was offered.
            let greeting = tokio::time::timeout(PATIENCE, async {
                let (_, mut stream) = connection.accept_bi().await.ok()?;
                match read_message(&mut stream).await? {
                    ClientMessage::Direct { token } => Some((token, stream)),
                    _ => None,
                }
            });
            let Ok(Some((token, mut stream))) = greeting.await else {
                connection.close(1u32.into(), b"not expected");
                return notes("a connection said nothing that was expected of it".to_string());
            };
            let taker = offers.lock().unwrap().get(&token).cloned();
            let Some(taker) = taker else {
                connection.close(1u32.into(), b"not expected");
                return notes("a connection brought a token that is not on offer".to_string());
            };
            let (messages, incoming) = channel();
            let link = Link {
                connection: connection.clone(),
                messages: Mutex::new(Some(incoming)),
                sequence: AtomicU32::new(0),
            };
            if taker.send(Arc::new(link)).is_err() {
                connection.close(0u32.into(), b"");
                return;
            }
            while let Some(message) = read_message(&mut stream).await {
                if messages.send(message).is_err() {
                    break;
                }
            }
            connection.close(0u32.into(), b"");
        });
    }
}

/// The host's end of one client's direct connection.
pub struct Link {
    connection: quinn::Connection,
    messages: Mutex<Option<Receiver<ClientMessage>>>,
    sequence: AtomicU32,
}

impl share::Link for Link {
    fn messages(&self) -> Option<Receiver<ClientMessage>> {
        self.messages.lock().unwrap().take()
    }

    fn send(
        &self,
        stream: u8,
        frame: &VideoFrame,
        most_waiting: usize,
        spares: &dyn Fn(usize) -> usize,
    ) -> Result<Sent, NotSent> {
        if self.connection.close_reason().is_some() {
            return Err(NotSent::Gone);
        }
        let most = self.connection.max_datagram_size().ok_or(NotSent::Gone)?;
        let waiting = SEND_BUFFER.saturating_sub(self.connection.datagram_send_buffer_space());
        if waiting > most_waiting {
            return Err(NotSent::Waiting);
        }
        let sequence = self.sequence.fetch_add(1, Ordering::SeqCst) + 1;
        let (datagrams, spares) = datagram::split_with_spares(sequence, stream, frame, most, spares);
        let pieces = datagrams.len() - spares;
        for datagram in datagrams {
            let taken = self.connection.send_datagram(datagram.into());
            taken.map_err(|_| NotSent::Gone)?;
        }
        Ok(Sent { pieces, spares })
    }

    fn send_sound(&self, stream: u8, packets: &[SoundPacket]) -> Result<usize, NotSent> {
        if self.connection.close_reason().is_some() {
            return Err(NotSent::Gone);
        }
        let most = self.connection.max_datagram_size().ok_or(NotSent::Gone)?;
        let Some(datagram) = datagram::split_sound(stream, packets, most) else {
            return Ok(0);
        };
        let bytes = datagram.len();
        self.connection
            .send_datagram(datagram.into())
            .map_err(|_| NotSent::Gone)?;
        Ok(bytes)
    }

    fn pad(&self, stream: u8, cluster: u32, index: u16, bytes: usize) -> Result<usize, NotSent> {
        if self.connection.close_reason().is_some() {
            return Err(NotSent::Gone);
        }
        let most = self.connection.max_datagram_size().ok_or(NotSent::Gone)?;
        let datagram = datagram::padding(cluster, stream, index, bytes.min(most));
        let bytes = datagram.len();
        self.connection
            .send_datagram(datagram.into())
            .map_err(|_| NotSent::Gone)?;
        Ok(bytes)
    }

    fn path(&self) -> PathState {
        let stats = self.connection.stats().path;
        PathState {
            round_trip: stats.rtt,
            window: stats.cwnd,
            lost_packets: stats.lost_packets,
            sent_packets: stats.sent_packets,
        }
    }

    fn record(&self, at_ms: Option<u64>) -> Vec<observe::Span> {
        observe::Observed::log_of(&self.connection).map_or_else(Vec::new, |log| log.lock().unwrap().after(at_ms))
    }

    fn age(&self) -> Duration {
        observe::Observed::log_of(&self.connection).map_or(Duration::ZERO, |log| log.lock().unwrap().age())
    }

    fn close(&self) {
        self.connection.close(0u32.into(), b"");
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.connection.close(0u32.into(), b"");
    }
}

impl share::Offers for Listener {
    fn port(&self) -> u16 {
        self.port
    }
    fn certificate(&self) -> String {
        self.certificate.clone()
    }
    fn offer(&self) -> io::Result<(String, Receiver<Arc<dyn share::Link>>)> {
        Listener::offer(self)
    }
    fn withdraw(&self, token: &str) {
        Listener::withdraw(self, token)
    }
    fn transport(&self) -> String {
        self.chosen.lock().unwrap().clone()
    }
    fn choose(&self, transport: &Choice) -> Result<(), String> {
        let made = control(Some(transport))?;
        let mut chosen = self.chosen.lock().unwrap();
        self.control.choose(made);
        *chosen = transport.to_string();
        Ok(())
    }
}

/// The client's end of a direct connection.
pub struct Direct {
    connection: quinn::Connection,
    outgoing: UnboundedSender<Vec<u8>>,
    // Kept for as long as the connection is: closing the endpoint closes it.
    _endpoint: quinn::Endpoint,
}

impl Direct {
    /// Connects to a host that offered `port` with `certificate` and `token`, at `address`.
    /// Returns once the host has the token. From then on `arrival` is called, on a thread of
    /// its own, with what comes of each datagram; and `gone` once, when the connection ends.
    pub fn connect(
        address: SocketAddr,
        certificate: &str,
        token: &str,
        arrival: impl Fn(Arrival) + Send + 'static,
        gone: impl FnOnce() + Send + 'static,
    ) -> io::Result<Self> {
        let certificate = unhex(certificate).ok_or_else(|| other("not a certificate"))?;
        let mut roots = rustls::RootCertStore::empty();
        roots.add(CertificateDer::from(certificate)).map_err(other)?;
        let mut config = quinn::ClientConfig::with_root_certificates(Arc::new(roots)).map_err(other)?;
        config.transport_config(transport(observe::Observing::new(control(None).map_err(other)?)));

        let socket = match address {
            SocketAddr::V6(_) => UdpSocket::bind((Ipv6Addr::UNSPECIFIED, 0)),
            SocketAddr::V4(_) => UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)),
        }?;
        let endpoint = {
            let _inside = runtime().enter();
            quinn::Endpoint::new(
                quinn::EndpointConfig::default(),
                None,
                socket,
                Arc::new(quinn::TokioRuntime),
            )?
        };
        let greeting = frame_message(&ClientMessage::Direct {
            token: token.to_string(),
        });
        let connecting = {
            let _inside = runtime().enter();
            endpoint.connect_with(config, address, NAME).map_err(other)?
        };
        let (connection, mut stream) = runtime().block_on(async {
            tokio::time::timeout(PATIENCE, async {
                let connection = connecting.await.map_err(other)?;
                let (mut stream, _) = connection.open_bi().await.map_err(other)?;
                stream.write_all(&greeting).await.map_err(other)?;
                Ok::<_, io::Error>((connection, stream))
            })
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "the host did not answer"))?
        })?;

        let (outgoing, mut waiting) = unbounded_channel::<Vec<u8>>();
        runtime().spawn(async move {
            while let Some(bytes) = waiting.recv().await {
                if stream.write_all(&bytes).await.is_err() {
                    break;
                }
            }
        });
        let reading = connection.clone();
        std::thread::spawn(move || {
            let mut assembler = Assembler::new();
            while let Ok(datagram) = runtime().block_on(reading.read_datagram()) {
                assembler.push(&datagram).into_iter().for_each(&arrival);
            }
            gone();
        });
        Ok(Direct {
            connection,
            outgoing,
            _endpoint: endpoint,
        })
    }

    /// Says something to the host over this connection. `false` if it is gone, and the
    /// message has to go another way.
    pub fn send(&self, message: &ClientMessage) -> bool {
        self.connection.close_reason().is_none() && self.outgoing.send(frame_message(message)).is_ok()
    }

    pub fn close(&self) {
        self.connection.close(0u32.into(), b"");
    }
}

impl Drop for Direct {
    fn drop(&mut self) {
        self.close();
    }
}

impl Shortcut for Direct {
    fn send(&self, message: &ClientMessage) -> bool {
        Direct::send(self, message)
    }
}

/// Takes a host up on its offers with [`Direct`], for a client's window channel.
///
/// The offer does not say where the host is: `address` does, each time, and is whoever
/// reached the host in the first place (it may have none to give, if it went through a
/// machine in between). `notes` is told what became of each attempt.
pub fn connector(address: impl Fn() -> Option<std::net::IpAddr> + Send + Sync + 'static, notes: Notes) -> Connector {
    Arc::new(move |offer, client, observer| {
        let Some(address) = address() else {
            notes("no address to try".to_string());
            return None;
        };
        // The connection must not keep the client alive, nor the other way round.
        let (arriving, leaving) = (Arc::downgrade(client), Arc::downgrade(client));
        let arrival = move |arrival| {
            if let Some(client) = arriving.upgrade() {
                client.arrived(arrival, observer.as_ref());
            }
        };
        let gone = move || {
            if let Some(client) = leaving.upgrade() {
                client.lost_shortcut();
            }
        };
        match Direct::connect(
            (address, offer.port).into(),
            &offer.certificate,
            &offer.token,
            arrival,
            gone,
        ) {
            Ok(direct) => {
                notes("connected".to_string());
                Some(Box::new(direct) as Box<dyn Shortcut>)
            }
            Err(error) => {
                notes(format!("not connected: {error}"));
                None
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use std::net::Ipv6Addr;
    use std::sync::mpsc::channel;

    use super::*;

    const SOON: Duration = Duration::from_secs(5);

    fn frame(keyframe: bool, number: u64, size: usize) -> VideoFrame {
        VideoFrame {
            keyframe,
            mends: false,
            timestamp_us: number,
            data: (0..size).map(|byte| (byte as u64 + number) as u8).collect(),
        }
    }

    fn quiet() -> Notes {
        Arc::new(|_| {})
    }

    fn local(listener: &Listener) -> SocketAddr {
        (Ipv6Addr::LOCALHOST, listener.port()).into()
    }

    #[test]
    fn a_transport_that_holds_nothing_back_carries_a_frame_and_keeps_a_record_of_the_path() {
        let chosen = Choice::parse("none").unwrap();
        let listener = Listener::bind(Some(&chosen), quiet()).unwrap();
        let (token, links) = listener.offer().unwrap();
        let (arrivals, arrived) = channel();
        let _direct = Direct::connect(
            local(&listener),
            listener.certificate(),
            &token,
            move |arrival| arrivals.send(arrival).unwrap(),
            || {},
        )
        .unwrap();
        let link = links.recv_timeout(SOON).expect("the host's end of the connection");
        let key = frame(true, 1, 600_000);
        link.send(9, &key, usize::MAX, &|_| 0).unwrap();
        assert_eq!(
            arrived.recv_timeout(SOON).unwrap(),
            Arrival::Frame { stream: 9, frame: key }
        );
        assert_eq!(link.path().window, 16_000_000);

        // A datagram that carries nothing gets there too, and says which it is. One too
        // long for a datagram is as long as one can be.
        assert_eq!(link.pad(9, 7, 3, 500), Ok(500));
        assert_eq!(
            arrived.recv_timeout(SOON).unwrap(),
            Arrival::Probe {
                stream: 9,
                cluster: 7,
                index: 3
            }
        );
        let most = link.pad(9, 7, 4, 100_000).unwrap();
        assert!((1000..2000).contains(&most), "{most}");
    }

    #[test]
    fn sound_goes_between_pictures_and_costs_none_of_them() {
        let listener = Listener::bind(None, quiet()).unwrap();
        let (token, links) = listener.offer().unwrap();
        let (arrivals, arrived) = channel();
        let _direct = Direct::connect(
            local(&listener),
            listener.certificate(),
            &token,
            move |arrival| arrivals.send(arrival).unwrap(),
            || {},
        )
        .unwrap();
        let link = links.recv_timeout(SOON).expect("the host's end of the connection");
        let packet = |number: u32, size: usize| SoundPacket {
            number,
            timestamp_us: u64::from(number) * 20_000,
            data: vec![number as u8; size],
        };
        let mut sent = Vec::new();
        for number in 0..20u32 {
            let picture = frame(number == 0, u64::from(number), 9_000);
            link.send(9, &picture, usize::MAX, &|_| 0).unwrap();
            let packets = [packet(number + 6, 240), packet(number + 7, 240)];
            assert_eq!(link.send_sound(9, &packets), Ok(datagram::HEADER + 2 * 242));
            sent.push(Arrival::Frame {
                stream: 9,
                frame: picture,
            });
            sent.push(Arrival::Sound {
                stream: 9,
                packets: packets.to_vec(),
            });
        }
        // The order in which datagrams arrive is not promised, only that none is missed here.
        for _ in 0..sent.len() {
            let arrival = arrived.recv_timeout(SOON).unwrap();
            let at = sent.iter().position(|sent| *sent == arrival);
            sent.remove(at.unwrap_or_else(|| panic!("not sent: {arrival:?}")));
        }
        assert_eq!(link.send_sound(9, &[packet(1, 100_000)]), Ok(0));
        link.close();
        assert_eq!(link.send_sound(9, &[packet(1, 1)]), Err(NotSent::Gone));
    }

    #[test]
    fn a_running_connection_goes_on_with_the_transport_chosen_since() {
        use yonda_host::share::Offers;

        assert_eq!(Listener::bind(None, quiet()).unwrap().transport(), DEFAULT_TRANSPORT);
        let listener = Listener::bind(Some(&Choice::parse("cubic").unwrap()), quiet()).unwrap();
        let (token, links) = listener.offer().unwrap();
        let (arrivals, arrived) = channel();
        let _direct = Direct::connect(
            local(&listener),
            listener.certificate(),
            &token,
            move |arrival| arrivals.send(arrival).unwrap(),
            || {},
        )
        .unwrap();
        let link = links.recv_timeout(SOON).expect("the host's end of the connection");
        let send = |number: u64| {
            let frame = frame(number == 1, number, 40_000);
            link.send(9, &frame, usize::MAX, &|_| 0).unwrap();
            assert_eq!(arrived.recv_timeout(SOON).unwrap(), Arrival::Frame { stream: 9, frame });
        };
        send(1);
        assert!(link.path().window < 16_000_000);

        // What cannot be had changes nothing.
        assert!(listener.choose(&Choice::parse("reno").unwrap()).is_err());
        assert!(listener.choose(&Choice::parse("none:window=1").unwrap()).is_err());
        assert_eq!(listener.transport(), "cubic");

        // The window is the new controller's from the next packet on, and frames go on.
        listener.choose(&Choice::parse("none").unwrap()).unwrap();
        assert_eq!(listener.transport(), "none");
        send(2);
        assert_eq!(link.path().window, 16_000_000);
        listener
            .choose(&Choice::parse("bbr:initial-window=50000").unwrap())
            .unwrap();
        assert_eq!(listener.transport(), "bbr:initial-window=50000");
        for number in 3..40 {
            send(number);
        }
        assert!(link.path().window < 16_000_000);
        // And a connection made after is carried by it from the start.
        listener.choose(&Choice::parse("none:window=5000000").unwrap()).unwrap();
        let (token, links) = listener.offer().unwrap();
        let _other = Direct::connect(local(&listener), listener.certificate(), &token, |_| {}, || {}).unwrap();
        let other = links
            .recv_timeout(SOON)
            .expect("the host's end of the second connection");
        assert_eq!(other.path().window, 5_000_000);
    }

    #[test]
    fn video_goes_one_way_and_messages_the_other() {
        let listener = Listener::bind(None, quiet()).unwrap();
        let (token, links) = listener.offer().unwrap();
        let (arrivals, arrived) = channel();
        let (ended, end) = channel();
        let direct = Direct::connect(
            local(&listener),
            listener.certificate(),
            &token,
            move |arrival| arrivals.send(arrival).unwrap(),
            move || ended.send(()).unwrap(),
        )
        .unwrap();
        let link = links.recv_timeout(SOON).expect("the host's end of the connection");

        let key = frame(true, 1, 60_000);
        let next = frame(false, 2, 900);
        link.send(9, &key, usize::MAX, &|_| 0).unwrap();
        link.send(9, &next, usize::MAX, &|_| 0).unwrap();
        assert_eq!(
            arrived.recv_timeout(SOON).unwrap(),
            Arrival::Frame { stream: 9, frame: key }
        );
        assert_eq!(
            arrived.recv_timeout(SOON).unwrap(),
            Arrival::Frame { stream: 9, frame: next }
        );

        let messages = link.messages().unwrap();
        assert!(direct.send(&ClientMessage::Shown { timestamp_us: 2 }));
        assert!(direct.send(&ClientMessage::Keyframe { mend: false }));
        assert_eq!(
            messages.recv_timeout(SOON).unwrap(),
            ClientMessage::Shown { timestamp_us: 2 }
        );
        assert_eq!(
            messages.recv_timeout(SOON).unwrap(),
            ClientMessage::Keyframe { mend: false }
        );
        assert!(link.path().sent_packets > 0);

        // A record was kept of what the path did: all of the frames went out and were
        // acknowledged, in next to no time on this machine, and nothing was lost.
        std::thread::sleep(2 * observe::SPAN);
        let record = link.record(None);
        let (sent, acknowledged): (u32, u32) = record.iter().fold((0, 0), |(sent, acknowledged), span| {
            (sent + span.sent, acknowledged + span.acknowledged)
        });
        assert!(
            sent >= 60_900 && acknowledged >= 60_900,
            "sent {sent}, acknowledged {acknowledged}: {record:?}"
        );
        assert!(record.iter().all(|span| span.lost == 0));
        // Its times count from when the connection began, which the link says how long ago was.
        let age = link.age().as_millis() as u64;
        assert!(
            age < 10_000 && record.iter().all(|span| span.at_ms <= age),
            "{age}: {record:?}"
        );
        assert!(
            record
                .iter()
                .any(|span| span.quickest_us > 0 && span.quickest_us <= span.slowest_us && span.slowest_us < 1_000_000)
        );
        assert!(record.windows(2).all(|pair| pair[0].at_ms < pair[1].at_ms));
        assert!(
            link.record(record.last().map(|span| span.at_ms)).is_empty(),
            "nothing newer than the newest"
        );

        // The host lets go: the client hears of it, and its messages have to go another way.
        drop(link);
        end.recv_timeout(SOON).expect("the client is told the connection ended");
        assert!(!direct.send(&ClientMessage::Keyframe { mend: false }));
    }

    #[test]
    fn a_client_that_only_has_version_4_addresses_gets_through_too() {
        let listener = Listener::bind(None, quiet()).unwrap();
        let (token, links) = listener.offer().unwrap();
        let (arrivals, arrived) = channel();
        let address = (std::net::Ipv4Addr::LOCALHOST, listener.port()).into();
        let _direct = Direct::connect(
            address,
            listener.certificate(),
            &token,
            move |arrival| arrivals.send(arrival).unwrap(),
            || {},
        )
        .unwrap();
        let key = frame(true, 1, 3000);
        let link = links.recv_timeout(SOON).unwrap();
        link.send(1, &key, usize::MAX, &|_| 0).unwrap();
        assert_eq!(
            arrived.recv_timeout(SOON).unwrap(),
            Arrival::Frame { stream: 1, frame: key }
        );
    }

    #[test]
    fn every_control_says_what_it_is_and_can_be_made() {
        let controls = strategies();
        assert_eq!(controls.iter().filter(|control| control.default).count(), 1);
        for about in &controls {
            assert!(
                about.summary.len() > 20 && about.description.len() > 60 && about.source.len() > 10,
                "{}",
                about.name
            );
            assert!(
                control(Some(&Choice {
                    name: about.name.clone(),
                    ..Choice::default()
                }))
                .is_ok()
            );
        }
        assert!(control(None).is_ok());
        assert!(control(Some(&Choice::parse("bbr:initial-window=60000").unwrap())).is_ok());
        assert!(control(Some(&Choice::parse("cubic:initial-window=1").unwrap())).is_err());
        assert!(control(Some(&Choice::parse("reno").unwrap())).is_err());
        assert!(control(Some(&Choice::parse("none:window=1000000").unwrap())).is_ok());
        assert!(control(Some(&Choice::parse("none:initial-window=60000").unwrap())).is_err());
    }

    #[test]
    fn a_frame_is_not_added_behind_ones_still_waiting_to_leave() {
        let listener = Listener::bind(None, quiet()).unwrap();
        let (token, links) = listener.offer().unwrap();
        let _direct = Direct::connect(local(&listener), listener.certificate(), &token, |_| {}, || {}).unwrap();
        let link = links.recv_timeout(SOON).unwrap();
        // Far more at once than a new connection lets itself send.
        let large = frame(true, 1, 2_000_000);
        link.send(9, &large, usize::MAX, &|_| 0).unwrap();
        assert_eq!(
            link.send(9, &frame(false, 2, 1000), 10_000, &|_| 0),
            Err(NotSent::Waiting)
        );
    }

    #[test]
    fn only_the_client_an_offer_was_made_to_is_served() {
        let listener = Listener::bind(None, quiet()).unwrap();
        let (token, links) = listener.offer().unwrap();
        let (ended, end) = channel();
        let stranger = Direct::connect(
            local(&listener),
            listener.certificate(),
            "not the token",
            |_| {},
            move || ended.send(()).unwrap(),
        );
        // It may get as far as saying its piece, but the host hangs up on it.
        if stranger.is_ok() {
            end.recv_timeout(SOON).expect("the host hangs up");
        }
        assert!(links.try_recv().is_err());

        // A certificate other than the one offered is not trusted, whatever port answers.
        let another = Listener::bind(None, quiet()).unwrap();
        assert!(Direct::connect(local(&listener), another.certificate(), &token, |_| {}, || {}).is_err());

        // The one it was made to may come back, as after a change of network, for as long as
        // the offer stands.
        let first = Direct::connect(local(&listener), listener.certificate(), &token, |_| {}, || {}).unwrap();
        let _link = links.recv_timeout(SOON).unwrap();
        let again = Direct::connect(local(&listener), listener.certificate(), &token, |_| {}, || {}).unwrap();
        let _another = links.recv_timeout(SOON).expect("a second connection on the same offer");
        listener.withdraw(&token);
        let (ended, end) = channel();
        let late = Direct::connect(
            local(&listener),
            listener.certificate(),
            &token,
            |_| {},
            move || ended.send(()).unwrap(),
        );
        if late.is_ok() {
            end.recv_timeout(SOON)
                .expect("the host hangs up once the offer is withdrawn");
        }
        drop((first, again));
    }
}
