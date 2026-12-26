//! Strategies side by side on bad connections that are the same each time.
//!
//! ```text
//! cargo run --release -p yonda-direct --example weak_paths [seconds] [pacing/repair[/transport] ...]
//! ```
//!
//! With `rests` before the seconds, the screen is one that is worked on: still for three
//! seconds, then scrolled for one and a half, over and over. What a pacer learnt while there
//! was little to send then decides how the scrolling looks.
//!
//! With `windows` before the seconds, several windows are open at once over one path, each a
//! stream of its own as in the viewer. One is worked in. The others move all the time too, or
//! stand still. `/ssh` in the place of the transport carries them all in one SSH connection.
//!
//! With `pair`, compare two moving windows with and without the viewer's background limit.
//!
//! The host's session, the direct connection and the client are the real ones. Between
//! them is a path made up here: it holds packets up, loses some, lets only so many through
//! and at times stands still. What it loses is drawn from a fixed sequence, so every
//! strategy meets the same paths: three of each kind, of which the middle one is shown
//! and how far apart they were. The encoder is made up too. It keeps to the rate it is
//! told, and a keyframe takes six times the bits of another frame, as records of real
//! streams show; there is no picture, so nothing here says how sharp one would be.
//!
//! All runs go at once and none comes near filling a processor, so they do not hold each
//! other up. A path made up is not a real one: what does well here is worth trying on a
//! real connection, and what does badly here is not.
#![cfg(unix)]

use std::collections::{HashMap, VecDeque};
use std::io::{self, Read, Write};
use std::net::{Ipv6Addr, SocketAddr, UdpSocket};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Barrier, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use yonda_client::several::background_bitrate;
use yonda_client::window::{ConnectionFailure, Connector, Shortcut, WindowClient, WindowObserver};
use yonda_direct::{Direct, Listener};
use yonda_host::share::{Chosen, FrameSink, Picture, Refusal, Serving, WindowProvider, serve};
use yonda_protocol::attach::{CaptureOptions, ClientMessage, InputEvent, VideoFrame, WindowInfo};
use yonda_protocol::strategy::Choice;

/// Each strategy meets this many paths of a kind, which lose different packets.
const TURNS: u64 = 3;
/// What a stream does while it finds its feet is not counted.
const SETTLING: Duration = Duration::from_secs(4);
/// The picture stands still when nothing new has come for this long.
const STILL: Duration = Duration::from_millis(150);

#[derive(Clone, Copy)]
struct Path {
    name: &'static str,
    /// One way.
    delay: Duration,
    /// Up to this much more, by chance.
    jitter: Duration,
    /// The share of packets lost, and how many go in a row on average.
    loss: f64,
    run: f64,
    bits_per_second: f64,
    /// How long a packet may wait its turn before it is thrown away.
    queue: Duration,
    /// Every so often nothing gets through for a while.
    stands_still: Option<(Duration, Duration)>,
}

const fn ms(milliseconds: u64) -> Duration {
    Duration::from_millis(milliseconds)
}

/// The picture's size, and the most frames a second asked for, as a viewer does by itself.
const PIXELS: (u32, u32) = (2400, 1600);
const FRAMES: u32 = 60;
/// How long the screen rests and then moves, where it rests.
const RESTS: (Duration, Duration) = (ms(3_000), ms(1_500));
/// The bits a pixel that a frame of scrolled text is worth, and a keyframe of it.
const WORTH: (f64, f64) = (0.12, 0.35);

const PATHS: [Path; 6] = [
    Path {
        name: "home wireless, 5 ms, hold-ups of 120 ms",
        delay: ms(2),
        jitter: ms(3),
        loss: 0.001,
        run: 1.5,
        bits_per_second: 150e6,
        queue: ms(150),
        stands_still: Some((ms(3_100), ms(120))),
    },
    Path {
        name: "same network",
        delay: ms(6),
        jitter: ms(2),
        loss: 0.0,
        run: 1.0,
        bits_per_second: 200e6,
        queue: ms(100),
        stands_still: None,
    },
    Path {
        name: "relay, 260 ms, 3.5% lost",
        delay: ms(130),
        jitter: ms(6),
        loss: 0.035,
        run: 1.3,
        bits_per_second: 15e6,
        queue: ms(200),
        stands_still: None,
    },
    Path {
        name: "the same, lost in runs of 5",
        delay: ms(130),
        jitter: ms(6),
        loss: 0.035,
        run: 5.0,
        bits_per_second: 15e6,
        queue: ms(200),
        stands_still: None,
    },
    Path {
        name: "hotspot, 80 ms, 2% lost, 4 Mbit/s, hold-ups",
        delay: ms(40),
        jitter: ms(15),
        loss: 0.02,
        run: 2.0,
        bits_per_second: 4e6,
        queue: ms(300),
        stands_still: Some((ms(12_000), ms(800))),
    },
    // As a phone's hotspot was, whose packets went by a relay on another continent: more
    // time is lost waiting than sending, and once the way there changed.
    Path {
        name: "far relay, 380 ms and up to 500 more, 700 kbit/s, a break of 5 s",
        delay: ms(190),
        jitter: ms(250),
        loss: 0.002,
        run: 3.0,
        bits_per_second: 700e3,
        queue: ms(3_000),
        stands_still: Some((ms(20_000), ms(5_000))),
    },
];

/// What several windows are tried on: narrow, and wide enough for one.
const SHARED: [Path; 2] = [narrow("3 Mbit/s, 40 ms", 3e6), narrow("20 Mbit/s, 40 ms", 20e6)];

const fn narrow(name: &'static str, bits_per_second: f64) -> Path {
    Path {
        name,
        delay: ms(20),
        jitter: ms(4),
        loss: 0.001,
        run: 1.5,
        bits_per_second,
        queue: ms(300),
        stands_still: None,
    }
}

/// The same sequence of chances for every strategy (xorshift64*).
struct Chance(u64);

impl Chance {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// One direction of the path.
struct Way {
    path: Path,
    chance: Chance,
    losing: bool,
    free: Instant,
    began: Instant,
    last: Instant,
}

impl Way {
    /// When a packet that comes now arrives; `None` if it never does.
    fn arrival(&mut self, bytes: usize) -> Option<Instant> {
        let now = Instant::now();
        // Between a good state that loses nothing and a bad one that loses everything.
        let leaves_bad = 1.0 / self.path.run;
        let enters_bad = self.path.loss * leaves_bad / (1.0 - self.path.loss);
        let turn = self.chance.next();
        self.losing = if self.losing {
            turn >= leaves_bad
        } else {
            turn < enters_bad
        };
        let held_up = self.chance.next();
        if self.losing {
            return None;
        }
        let mut starts = self.free.max(now);
        if let Some((every, lasts)) = self.path.stands_still {
            let into = Duration::from_nanos(((starts - self.began).as_nanos() % every.as_nanos()) as u64);
            if into > every - lasts {
                starts += every - into;
            }
        }
        if starts - now > self.path.queue + self.path.stands_still.map_or(Duration::ZERO, |(_, lasts)| lasts) {
            return None;
        }
        self.free = starts + Duration::from_secs_f64(bytes as f64 * 8.0 / self.path.bits_per_second);
        // Packets do not overtake each other.
        self.last = self
            .last
            .max(self.free + self.path.delay + self.path.jitter.mul_f64(held_up));
        Some(self.last)
    }
}

impl Way {
    /// When something arrives that is sent again until it does, as over TCP. Each time takes
    /// there and back once more.
    fn whole(&mut self, bytes: usize) -> Instant {
        let mut again = Duration::ZERO;
        // By the packet, as they are lost.
        let packets = bytes.div_ceil(1200);
        for packet in 0..packets {
            let size = if packet + 1 == packets {
                bytes - packet * 1200
            } else {
                1200
            };
            if self.chance.next() < self.path.loss {
                again = self.path.delay * 2;
            }
            self.free =
                self.free.max(Instant::now()) + Duration::from_secs_f64(size as f64 * 8.0 / self.path.bits_per_second);
        }
        let held_up = self.path.jitter.mul_f64(self.chance.next());
        self.last = self.last.max(self.free + self.path.delay + held_up + again);
        self.last
    }
}

/// Both directions of a path, which all that goes over it shares.
#[derive(Clone)]
struct Road {
    out: Arc<Mutex<Way>>,
    back: Arc<Mutex<Way>>,
}

impl Road {
    fn new(path: Path, turn: u64) -> Self {
        let now = Instant::now();
        let way = |seed| {
            Arc::new(Mutex::new(Way {
                path,
                chance: Chance(seed ^ (turn + 1).wrapping_mul(0x5851_F42D_4C95_7F2D)),
                losing: false,
                free: now,
                began: now,
                last: now,
            }))
        };
        Road {
            out: way(0x9E37_79B9),
            back: way(0x7F4A_7C15),
        }
    }
}

type Line = Arc<(Mutex<VecDeque<(Instant, Vec<u8>)>>, Condvar)>;

/// Carries packets from one socket to another over one direction of a path.
fn carry(
    from: UdpSocket,
    to: UdpSocket,
    target: impl Fn() -> Option<SocketAddr> + Send + 'static,
    way: Arc<Mutex<Way>>,
    sees: impl Fn(SocketAddr, usize) + Send + 'static,
    over: Arc<AtomicBool>,
) {
    let line: Line = Arc::default();
    from.set_read_timeout(Some(ms(200))).unwrap();
    let (filling, ended) = (Arc::clone(&line), Arc::clone(&over));
    std::thread::spawn(move || {
        let mut buffer = [0u8; 65536];
        while !ended.load(Ordering::SeqCst) {
            let Ok((bytes, sender)) = from.recv_from(&mut buffer) else {
                continue;
            };
            sees(sender, bytes);
            let arrival = way.lock().unwrap().arrival(bytes);
            if let Some(at) = arrival {
                filling.0.lock().unwrap().push_back((at, buffer[..bytes].to_vec()));
                filling.1.notify_one();
            }
        }
    });
    std::thread::spawn(move || {
        while !over.load(Ordering::SeqCst) {
            let waiting = line.0.lock().unwrap();
            let (mut waiting, _) = line
                .1
                .wait_timeout_while(waiting, ms(200), |waiting| waiting.is_empty())
                .unwrap();
            let Some((at, packet)) = waiting.pop_front() else {
                continue;
            };
            drop(waiting);
            std::thread::sleep(at.saturating_duration_since(Instant::now()));
            if let Some(target) = target() {
                let _ = to.send_to(&packet, target);
            }
        }
    });
}

/// A port that leads to the host's over `road`, and how many bytes the host sent into it.
fn lay(road: &Road, host: u16, over: &Arc<AtomicBool>) -> (u16, Arc<AtomicU64>) {
    let bind = || UdpSocket::bind((Ipv6Addr::LOCALHOST, 0)).unwrap();
    let (near, far) = (bind(), bind());
    let port = near.local_addr().unwrap().port();
    let client: Arc<Mutex<Option<SocketAddr>>> = Arc::default();
    let sent = Arc::new(AtomicU64::new(0));
    let (seen, known, counted) = (Arc::clone(&client), client, Arc::clone(&sent));
    let host = SocketAddr::from((Ipv6Addr::LOCALHOST, host));
    carry(
        near.try_clone().unwrap(),
        far.try_clone().unwrap(),
        move || Some(host),
        Arc::clone(&road.out),
        move |sender, _| *seen.lock().unwrap() = Some(sender),
        Arc::clone(over),
    );
    carry(
        far,
        near,
        move || *known.lock().unwrap(),
        Arc::clone(&road.back),
        move |_, bytes| {
            counted.fetch_add(bytes as u64, Ordering::SeqCst);
        },
        Arc::clone(over),
    );
    (port, sent)
}

/// One SSH connection that every window has a channel in. What it carries arrives whole and in
/// order, so a loss is only a wait. As OpenSSH does, it takes up to 2 MB of a channel before that
/// is held up, gives each channel its turn, and hands to the system as much as that takes.
struct Ssh {
    out: Pipe,
    back: Pipe,
}

struct Pipe {
    channels: Mutex<Vec<VecDeque<u8>>>,
    changed: Condvar,
    ends: Mutex<Vec<UnixStream>>,
    sent: Vec<Arc<AtomicU64>>,
}

impl Ssh {
    const CHANNEL: usize = 2 << 20;
    const PIECE: usize = 32 << 10;
    /// What macOS takes for a connection at first.
    const SYSTEM: f64 = 128.0 * 1024.0;

    /// `ends`: for each window the host's and the client's end of its channel.
    fn over(road: &Road, ends: &[(UnixStream, UnixStream)], over: &Arc<AtomicBool>) -> Arc<Ssh> {
        let pipe = |ends: Vec<UnixStream>| Pipe {
            channels: Mutex::new(vec![VecDeque::new(); ends.len()]),
            changed: Condvar::new(),
            sent: ends.iter().map(|_| Arc::default()).collect(),
            ends: Mutex::new(ends),
        };
        let end = |end: &UnixStream| end.try_clone().unwrap();
        let ssh = Arc::new(Ssh {
            out: pipe(ends.iter().map(|(host, _)| end(host)).collect()),
            back: pipe(ends.iter().map(|(_, client)| end(client)).collect()),
        });
        for (index, (host, client)) in ends.iter().enumerate() {
            for (mut from, is_out) in [(end(client), true), (end(host), false)] {
                let ssh = Arc::clone(&ssh);
                std::thread::spawn(move || {
                    let pipe = if is_out { &ssh.out } else { &ssh.back };
                    let mut buffer = vec![0u8; Self::PIECE];
                    while let Ok(bytes @ 1..) = from.read(&mut buffer) {
                        let channels = pipe.channels.lock().unwrap();
                        let mut channels = (pipe.changed)
                            .wait_while(channels, |channels| channels[index].len() >= Self::CHANNEL)
                            .unwrap();
                        channels[index].extend(&buffer[..bytes]);
                        pipe.changed.notify_all();
                    }
                });
            }
        }
        for (is_out, way) in [(true, Arc::clone(&road.out)), (false, Arc::clone(&road.back))] {
            let (ssh, over) = (Arc::clone(&ssh), Arc::clone(over));
            std::thread::spawn(move || (if is_out { &ssh.out } else { &ssh.back }).pump(&way, over));
        }
        ssh
    }
}

impl Pipe {
    fn pump(&self, way: &Mutex<Way>, over: Arc<AtomicBool>) {
        type Arriving = (Instant, usize, Vec<u8>);
        let (hand, taken) = std::sync::mpsc::channel::<Arriving>();
        let mut ends: Vec<UnixStream> = std::mem::take(&mut *self.ends.lock().unwrap());
        std::thread::spawn(move || {
            for (at, channel, piece) in taken {
                std::thread::sleep(at.saturating_duration_since(Instant::now()));
                let _ = ends[channel].write_all(&piece);
            }
        });
        let mut turn = 0;
        while !over.load(Ordering::SeqCst) {
            let waiting = self.channels.lock().unwrap();
            let (mut waiting, _) = (self.changed)
                .wait_timeout_while(waiting, ms(200), |channels| channels.iter().all(VecDeque::is_empty))
                .unwrap();
            let count = waiting.len();
            let Some(channel) = (1..=count)
                .map(|step| (turn + step) % count)
                .find(|channel| !waiting[*channel].is_empty())
            else {
                continue;
            };
            turn = channel;
            let bytes = waiting[channel].len().min(Ssh::PIECE);
            let piece: Vec<u8> = waiting[channel].drain(..bytes).collect();
            self.changed.notify_all();
            drop(waiting);
            self.sent[channel].fetch_add(bytes as u64, Ordering::SeqCst);
            let (at, full_until) = {
                let mut way = way.lock().unwrap();
                let at = way.whole(bytes);
                (
                    at,
                    way.free - Duration::from_secs_f64(Ssh::SYSTEM * 8.0 / way.path.bits_per_second),
                )
            };
            if hand.send((at, channel, piece)).is_err() {
                return;
            }
            std::thread::sleep(full_until.saturating_duration_since(Instant::now()));
        }
    }
}

fn now_us() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_micros() as u64
}

#[derive(Default)]
struct Encoder {
    stopped: AtomicBool,
    keyframe_wanted: AtomicBool,
    mend_wanted: AtomicBool,
    can_build: AtomicBool,
    last_keyframe_us: AtomicU64,
    bitrate: AtomicU32,
    frames_per_second: AtomicU32,
}

/// What a frame of a moving screen is filled with, to be told apart when it is shown.
const MOVES: u8 = 0xA5;

#[derive(Clone, Copy, Default, PartialEq)]
enum Scene {
    /// Something moves all the time, as while scrolling.
    #[default]
    Moves,
    /// The same with rests between.
    Rests,
    /// Only a cursor blinks.
    Still,
}

#[derive(Default)]
struct Screen {
    encoders: Mutex<HashMap<u64, Arc<Encoder>>>,
    scene: Scene,
}

impl Screen {
    fn of(&self, capture: u64) -> Arc<Encoder> {
        Arc::clone(self.encoders.lock().unwrap().entry(capture).or_default())
    }
}

impl WindowProvider for Screen {
    fn list_windows(&self) -> Result<Vec<WindowInfo>, Refusal> {
        Ok(vec![WindowInfo {
            id: 1,
            title: "made up".into(),
            app: "bench".into(),
            bundle: None,
            width: 1200,
            height: 800,
            kind: Default::default(),
            deeds: Vec::new(),
        }])
    }

    fn start(&self, capture: u64, _: u32, _: CaptureOptions, sink: Arc<dyn FrameSink>) -> Result<Picture, Refusal> {
        let encoder = self.of(capture);
        encoder.keyframe_wanted.store(true, Ordering::SeqCst);
        let scene = self.scene;
        let rests = scene != Scene::Moves;
        std::thread::spawn(move || {
            let began = Instant::now();
            let pixels = f64::from(PIXELS.0) * f64::from(PIXELS.1);
            let mut chance = Chance(0xD1B5_4A32);
            // Bits spent beyond the rate, which the next frames make up for.
            let mut owed = 0.0f64;
            let mut next = Instant::now();
            while !encoder.stopped.load(Ordering::SeqCst) {
                let (bitrate, rate) = (
                    encoder.bitrate.load(Ordering::SeqCst),
                    encoder.frames_per_second.load(Ordering::SeqCst),
                );
                if rate == 0 || bitrate == 0 {
                    std::thread::sleep(ms(5));
                    next = Instant::now();
                    continue;
                }
                let mend = encoder.mend_wanted.swap(false, Ordering::SeqCst);
                let mends = mend && encoder.can_build.load(Ordering::SeqCst);
                let keyframe = encoder.keyframe_wanted.swap(false, Ordering::SeqCst) || (mend && !mends);
                let into = began.elapsed().as_nanos() % (RESTS.0 + RESTS.1).as_nanos();
                let moves = match scene {
                    Scene::Moves => true,
                    Scene::Rests => into >= RESTS.0.as_nanos(),
                    Scene::Still => false,
                };
                let even = f64::from(bitrate) / f64::from(rate);
                let bits = if keyframe {
                    (even * 6.0).min(if rests { WORTH.1 * pixels } else { f64::MAX })
                } else if !moves {
                    // A cursor that blinks.
                    3_000.0
                } else {
                    let bits = (even * (0.6 + 0.8 * chance.next()) - owed / 15.0).max(even * 0.25);
                    bits.min(if rests { WORTH.0 * pixels } else { f64::MAX })
                };
                owed = (owed + bits - even).max(0.0);
                let timestamp_us = now_us();
                if keyframe {
                    encoder.last_keyframe_us.store(timestamp_us, Ordering::SeqCst);
                    encoder.can_build.store(false, Ordering::SeqCst);
                }
                sink.frame(VideoFrame {
                    keyframe,
                    mends: mends && !keyframe,
                    timestamp_us,
                    data: vec![if moves && !keyframe { MOVES } else { 0x5A }; (bits / 8.0) as usize],
                });
                next += Duration::from_secs_f64(1.0 / f64::from(rate));
                std::thread::sleep(next.saturating_duration_since(Instant::now()));
            }
        });
        Ok(Picture {
            width: PIXELS.0,
            height: PIXELS.1,
            codec: "test".into(),
        })
    }

    fn stop(&self, capture: u64) {
        self.of(capture).stopped.store(true, Ordering::SeqCst);
    }
    fn input(&self, _: u64, _: InputEvent) -> Result<(), Refusal> {
        Ok(())
    }
    fn request_keyframe(&self, capture: u64) {
        self.of(capture).keyframe_wanted.store(true, Ordering::SeqCst);
    }
    fn decoded(&self, capture: u64, timestamp_us: u64) {
        let encoder = self.of(capture);
        if timestamp_us >= encoder.last_keyframe_us.load(Ordering::SeqCst) {
            encoder.can_build.store(true, Ordering::SeqCst);
        }
    }
    fn request_mend(&self, capture: u64) {
        self.of(capture).mend_wanted.store(true, Ordering::SeqCst);
    }
    fn set_rate(&self, capture: u64, bitrate: u32, frames_per_second: u32) {
        let encoder = self.of(capture);
        encoder.bitrate.store(bitrate, Ordering::SeqCst);
        encoder.frames_per_second.store(frames_per_second, Ordering::SeqCst);
    }
}

struct Shown {
    at: Instant,
    late: Duration,
    bytes: usize,
    keyframe: bool,
    moves: bool,
}

#[derive(Default)]
struct Viewer {
    shown: Mutex<Vec<Shown>>,
    other: Option<Arc<Other>>,
    client: Mutex<Option<Arc<WindowClient>>>,
}

#[derive(Default)]
struct Other {
    client: Mutex<std::sync::Weak<WindowClient>>,
    limit: AtomicU32,
}

impl Other {
    fn limit(&self, bits: u32) {
        if self.limit.swap(bits, Ordering::SeqCst) != bits
            && let Some(client) = self.client.lock().unwrap().upgrade()
        {
            let _ = client.background(Some(bits));
        }
    }
}

impl WindowObserver for Viewer {
    fn connected(&self, _: Option<String>) {}
    fn stats(&self, _: bool, delay: u32, target: u32, sent: u32, _: u32) {
        if let Some(other) = &self.other {
            other.limit(background_bitrate(target, sent, delay));
        }
    }
    fn windows(&self, _: Vec<WindowInfo>) {}
    fn opened(&self, _: u32, _: u32, _: u32, _: String) {}
    fn frame(&self, frame: VideoFrame) {
        if let Some(client) = self.client.lock().unwrap().as_ref() {
            let _ = client.shown(frame.timestamp_us);
        }
        let late = Duration::from_micros(now_us().saturating_sub(frame.timestamp_us));
        self.shown.lock().unwrap().push(Shown {
            at: Instant::now(),
            late,
            bytes: frame.data.len(),
            keyframe: frame.keyframe,
            moves: frame.data.first() == Some(&MOVES),
        });
    }
    fn closed(&self, _: String) {}
    fn failed(&self, message: String, _: Option<String>) {
        eprintln!("failed: {message}");
    }
    fn disconnected(&self, _: Option<ConnectionFailure>) {}
}

struct SendingHalf(UnixStream);

impl Write for SendingHalf {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.0.write(buffer)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

struct Via(Direct);

impl Shortcut for Via {
    fn send(&self, message: &ClientMessage) -> bool {
        self.0.send(message)
    }
}

struct Outcome {
    still: f64,
    stills: usize,
    longest: Duration,
    frames: f64,
    late: [Duration; 2],
    useful: f64,
    sent: f64,
    keyframes: usize,
    /// From asking for the window to the first picture, and the longest wait for another in
    /// the two seconds after it.
    opened: Duration,
    waited: Duration,
    /// While the screen moved: frames a second, and bits a pixel of each.
    moving: f64,
    sharp: f64,
}

/// A turn of several windows over one path. The first is the one worked in, and its outcome
/// comes first.
fn run_all(path: Path, strategy: &str, scenes: &[Scene], turn: u64, lasts: Duration, prioritize: bool) -> Vec<Outcome> {
    let other = prioritize.then(|| Arc::new(Other::default()));
    let road = Road::new(path, turn);
    let over = Arc::new(AtomicBool::new(false));
    let pairs = || UnixStream::pair().unwrap();
    // The host's end, the far and near ends of what is between, and the client's.
    let ends: Vec<_> = scenes.iter().map(|_| (pairs(), pairs())).collect();
    let ssh = strategy.ends_with("/ssh").then(|| {
        let ends: Vec<_> = (ends.iter())
            .map(|(host, client)| (client.0.try_clone().unwrap(), host.1.try_clone().unwrap()))
            .collect();
        Ssh::over(&road, &ends, &over)
    });
    let ready = Barrier::new(scenes.len());
    let outcomes = std::thread::scope(|scope| {
        let windows: Vec<_> = (scenes.iter().zip(ends).enumerate())
            .map(|(index, (scene, (host, client)))| {
                let (road, over, ready) = (&road, &over, &ready);
                let sent = ssh.as_ref().map(|ssh| Arc::clone(&ssh.out.sent[index]));
                // Without SSH there is nothing between them.
                let (theirs, ours) = if sent.is_some() { (host.0, client.1) } else { host };
                let pair = other.clone().map(|other| (other, index == 0));
                scope.spawn(move || run(road, strategy, *scene, (theirs, ours), sent, lasts, over, ready, pair))
            })
            .collect();
        windows.into_iter().map(|window| window.join().unwrap()).collect()
    });
    over.store(true, Ordering::SeqCst);
    outcomes
}

#[allow(clippy::too_many_arguments)]
fn run(
    road: &Road,
    strategy: &str,
    scene: Scene,
    (theirs, ours): (UnixStream, UnixStream),
    in_ssh: Option<Arc<AtomicU64>>,
    lasts: Duration,
    over: &Arc<AtomicBool>,
    ready: &Barrier,
    pair: Option<(Arc<Other>, bool)>,
) -> Outcome {
    let mut parts = strategy.split('/');
    let (pacing, repair) = (parts.next().unwrap(), parts.next().expect("pacing/repair"));
    let transport = parts.next().filter(|_| in_ssh.is_none());
    let listener = Listener::bind(
        transport.map(|text| Choice::parse(text).unwrap()).as_ref(),
        Arc::new(|note| eprintln!("{note}")),
    )
    .unwrap();
    let (port, sent) = lay(road, listener.port(), over);
    let (is_direct, sent) = (in_ssh.is_none(), in_ssh.unwrap_or(sent));
    let serving = Serving {
        direct: is_direct.then_some(listener),
        pacing: Chosen::with(
            Some(Choice::parse(pacing).unwrap()),
            Some(Choice::parse(repair).unwrap()),
        ),
        ..Serving::default()
    };
    std::thread::spawn(move || {
        serve(
            Arc::new(Screen {
                scene,
                ..Screen::default()
            }),
            theirs.try_clone().unwrap(),
            theirs,
            serving,
        )
    });

    let connector: Connector = Arc::new(move |offer, client, observer| {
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
        let direct = Direct::connect(
            (Ipv6Addr::LOCALHOST, port).into(),
            &offer.certificate,
            &offer.token,
            arrival,
            gone,
        );
        direct.ok().map(|direct| Box::new(Via(direct)) as Box<dyn Shortcut>)
    });
    let viewer = Arc::new(Viewer {
        other: pair.clone().and_then(|(other, front)| front.then_some(other)),
        ..Viewer::default()
    });
    let client = WindowClient::over(
        ours.try_clone().unwrap(),
        SendingHalf(ours.try_clone().unwrap()),
        viewer.clone(),
        || None,
        is_direct.then_some(connector),
    );
    *viewer.client.lock().unwrap() = Some(Arc::clone(&client));
    if let Some((other, false)) = pair {
        *other.client.lock().unwrap() = Arc::downgrade(&client);
        other.limit(background_bitrate(0, 0, 0));
    }
    ready.wait();
    let asked = Instant::now();
    client
        .open(
            1,
            CaptureOptions {
                frames_per_second: Some(FRAMES),
                ..Default::default()
            },
        )
        .unwrap();

    std::thread::sleep(SETTLING);
    let (from, before) = (Instant::now(), sent.load(Ordering::SeqCst));
    std::thread::sleep(lasts);
    let (to, after) = (Instant::now(), sent.load(Ordering::SeqCst));
    *viewer.client.lock().unwrap() = None;
    // The others are measured until then too.
    ready.wait();
    let _ = ours.shutdown(std::net::Shutdown::Both);

    let shown = viewer.shown.lock().unwrap();
    let opened = shown.first().map_or(SETTLING, |first| first.at - asked);
    let first: Vec<Instant> = (shown.iter().map(|shown| shown.at))
        .take_while(|at| *at < asked + opened + ms(2_000))
        .chain([asked + opened + ms(2_000)])
        .collect();
    let waited = (first.windows(2).map(|pair| pair[1] - pair[0]).max()).unwrap_or_default();
    let shown: Vec<&Shown> = shown.iter().filter(|shown| (from..to).contains(&shown.at)).collect();
    let mut moments = vec![from];
    moments.extend(shown.iter().map(|shown| shown.at));
    moments.push(to);
    let stills: Vec<Duration> = moments
        .windows(2)
        .map(|pair| pair[1] - pair[0])
        .filter(|gap| *gap >= STILL)
        .collect();
    let mut late: Vec<Duration> = shown.iter().map(|shown| shown.late).collect();
    late.sort_unstable();
    let share = |part: f64| {
        late.get(((late.len() as f64 - 1.0).max(0.0) * part) as usize)
            .copied()
            .unwrap_or_default()
    };
    let seconds = (to - from).as_secs_f64();
    let moved: Vec<usize> = (shown.iter().filter(|shown| shown.moves))
        .map(|shown| shown.bytes)
        .collect();
    let share_moving = if scene == Scene::Rests {
        RESTS.1.as_secs_f64() / (RESTS.0 + RESTS.1).as_secs_f64()
    } else {
        1.0
    };
    Outcome {
        opened,
        waited,
        moving: moved.len() as f64 / (seconds * share_moving),
        sharp: moved.iter().sum::<usize>() as f64 * 8.0
            / (moved.len().max(1) as f64 * f64::from(PIXELS.0) * f64::from(PIXELS.1)),
        still: stills.iter().sum::<Duration>().as_secs_f64() / seconds,
        stills: stills.len(),
        longest: stills.iter().max().copied().unwrap_or_default(),
        frames: shown.len() as f64 / seconds,
        late: [share(0.5), share(0.95)],
        useful: shown.iter().map(|shown| shown.bytes).sum::<usize>() as f64 * 8.0 / seconds / 1e6,
        sent: (after - before) as f64 * 8.0 / seconds / 1e6,
        keyframes: shown.iter().filter(|shown| shown.keyframe).count(),
    }
}

fn main() {
    let mut arguments = std::env::args().skip(1).peekable();
    let pair = arguments.next_if(|text| text == "pair").is_some();
    let several = arguments.next_if(|text| text == "windows").is_some();
    let rests = arguments.next_if(|text| text == "rests").is_some();
    let seconds = arguments
        .next_if(|text| text.parse::<u64>().is_ok())
        .map_or(30, |text| text.parse().unwrap());
    let mut strategies: Vec<String> = arguments.collect();
    if several || pair {
        return share(&strategies, seconds, pair);
    }
    if strategies.is_empty() {
        strategies = ["steps/keyframe", "steps/ltr", "gcc:probing=1/ltr"]
            .map(String::from)
            .to_vec();
    }
    let runs: Vec<_> = PATHS
        .iter()
        .flat_map(|path| strategies.iter().map(move |strategy| (*path, strategy.clone())))
        .map(|(path, strategy)| {
            let turns = (0..TURNS).map(|turn| {
                let strategy = strategy.clone();
                let scene = if rests { Scene::Rests } else { Scene::Moves };
                std::thread::spawn(move || {
                    run_all(path, &strategy, &[scene], turn, Duration::from_secs(seconds), false).remove(0)
                })
            });
            (path.name, strategy.clone(), turns.collect::<Vec<_>>())
        })
        .collect();
    println!(
        "{seconds} s each. Still: nothing new to see for {} ms or longer.",
        STILL.as_millis()
    );
    let mut last = "";
    for (path, strategy, turns) in runs {
        let mut turns: Vec<Outcome> = turns.into_iter().map(|run| run.join().unwrap()).collect();
        turns.sort_by(|a, b| a.still.total_cmp(&b.still));
        let spread = format!(
            "{:.0}-{:.0}",
            turns[0].still * 100.0,
            turns[turns.len() - 1].still * 100.0
        );
        let outcome = turns.swap_remove(turns.len() / 2);
        if path != last {
            println!(
                "\n{path}\n  {:32} {:>6} {:>7} {:>6} {:>8} {:>7} {:>12} {:>7} {:>6} {:>5} {:>14} {:>18}",
                "",
                "still",
                "of 3",
                "times",
                "longest",
                "frames",
                "late 50/95%",
                "useful",
                "sent",
                "keys",
                "opened, waited",
                "moving, bits/pixel"
            );
            last = path;
        }
        println!(
            "  {strategy:32} {:>5.1}% {spread:>7} {:>6} {:>6.2} s {:>5.1}/s {:>9} ms {:>7.2} {:>6.2} {:>5} {:>14} {:>18}",
            outcome.still * 100.0,
            outcome.stills,
            outcome.longest.as_secs_f64(),
            outcome.frames,
            format!("{}/{}", outcome.late[0].as_millis(), outcome.late[1].as_millis()),
            outcome.useful,
            outcome.sent,
            outcome.keyframes,
            format!(
                "{:.2}, {:.2} s",
                outcome.opened.as_secs_f64(),
                outcome.waited.as_secs_f64()
            ),
            format!("{:.0}/s, {:.3}", outcome.moving, outcome.sharp)
        );
    }
}

/// How the window that is worked in does beside others over the same path.
fn share(strategies: &[String], seconds: u64, pair: bool) {
    let defaults = [
        "steps/ltr:spare=0.5/none".to_string(),
        "steps/ltr:spare=0.5/ssh".to_string(),
    ];
    let strategies = if strategies.is_empty() { &defaults } else { strategies };
    println!("{seconds} s each, the middle of {TURNS} by delay. The window that is worked in, whose picture moves:");
    for path in SHARED {
        println!(
            "\n{}\n  {:44} {:>12} {:>9} {:>7} {:>7} {:>7} {:>9}",
            path.name, "", "late 50/95%", "of 3", "Mbit/s", "of all", "frames", "still"
        );
        for strategy in strategies {
            let cases: &[_] = if pair {
                &[(Scene::Moves, 2, false), (Scene::Moves, 2, true)]
            } else {
                &[
                    (Scene::Moves, 1, false),
                    (Scene::Moves, 2, false),
                    (Scene::Moves, 3, false),
                    (Scene::Moves, 4, false),
                    (Scene::Still, 4, false),
                ]
            };
            for &(others, count, prioritize) in cases {
                let mut scenes = vec![others; count];
                scenes[0] = Scene::Moves;
                let turns: Vec<_> = (0..TURNS)
                    .map(|turn| {
                        let (strategy, scenes) = (strategy.clone(), scenes.clone());
                        std::thread::spawn(move || {
                            run_all(path, &strategy, &scenes, turn, Duration::from_secs(seconds), prioritize)
                        })
                    })
                    .collect();
                let mut turns: Vec<_> = turns.into_iter().map(|turn| turn.join().unwrap()).collect();
                // One that shows nothing at all is the worst.
                let late = |window: &Outcome| {
                    if window.frames > 0.0 {
                        window.late[0]
                    } else {
                        Duration::MAX
                    }
                };
                let said = |window: &Outcome| match late(window) {
                    Duration::MAX => "none".to_string(),
                    late => late.as_millis().to_string(),
                };
                turns.sort_by_key(|windows| late(&windows[0]));
                let (middle, all) = (&turns[turns.len() / 2][0], &turns[turns.len() / 2]);
                let beside = match (count, others) {
                    _ if pair => format!(
                        "{} (other {:.1}/s)",
                        if prioritize { "limited" } else { "free" },
                        all[1].frames
                    ),
                    (1, _) => "alone".to_string(),
                    (_, Scene::Still) => format!("beside {} that stand still", count - 1),
                    _ => format!("beside {} that move", count - 1),
                };
                println!(
                    "  {:44} {:>9} ms {:>9} {:>7.2} {:>7.2} {:>5.1}/s {:>8.1}%",
                    format!("{strategy}, {beside}"),
                    format!("{}/{}", said(middle), middle.late[1].as_millis()),
                    format!("{}-{}", said(&turns[0][0]), said(&turns[turns.len() - 1][0])),
                    middle.useful,
                    all.iter().map(|window| window.sent).sum::<f64>(),
                    middle.frames,
                    middle.still * 100.0,
                );
            }
        }
    }
}
