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
use std::io::{self, Write};
use std::net::{Ipv6Addr, SocketAddr, UdpSocket};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use yonda_client::window::{ConnectionFailure, Connector, Shortcut, WindowClient, WindowObserver};
use yonda_direct::{Direct, Listener};
use yonda_host::share::{Chosen, FrameSink, Picture, Serving, WindowProvider, serve};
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

type Line = Arc<(Mutex<VecDeque<(Instant, Vec<u8>)>>, Condvar)>;

/// Carries packets from one socket to another over one direction of a path.
fn carry(
    from: UdpSocket,
    to: UdpSocket,
    target: impl Fn() -> Option<SocketAddr> + Send + 'static,
    mut way: Way,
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
            if let Some(at) = way.arrival(bytes) {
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

/// A port that leads to the host's over `path`, and how many bytes the host sent into it.
fn lay(path: Path, host: u16, turn: u64, over: &Arc<AtomicBool>) -> (u16, Arc<AtomicU64>) {
    let bind = || UdpSocket::bind((Ipv6Addr::LOCALHOST, 0)).unwrap();
    let (near, far) = (bind(), bind());
    let port = near.local_addr().unwrap().port();
    let client: Arc<Mutex<Option<SocketAddr>>> = Arc::default();
    let sent = Arc::new(AtomicU64::new(0));
    let now = Instant::now();
    let way = |seed| Way {
        path,
        chance: Chance(seed ^ (turn + 1).wrapping_mul(0x5851_F42D_4C95_7F2D)),
        losing: false,
        free: now,
        began: now,
        last: now,
    };
    let (seen, known, counted) = (Arc::clone(&client), client, Arc::clone(&sent));
    let host = SocketAddr::from((Ipv6Addr::LOCALHOST, host));
    carry(
        near.try_clone().unwrap(),
        far.try_clone().unwrap(),
        move || Some(host),
        way(0x9E37_79B9),
        move |sender, _| *seen.lock().unwrap() = Some(sender),
        Arc::clone(over),
    );
    carry(
        far,
        near,
        move || *known.lock().unwrap(),
        way(0x7F4A_7C15),
        move |_, bytes| {
            counted.fetch_add(bytes as u64, Ordering::SeqCst);
        },
        Arc::clone(over),
    );
    (port, sent)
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

/// Something moves on the screen all the time, as while scrolling, or with rests between.
#[derive(Default)]
struct Screen {
    encoders: Mutex<HashMap<u64, Arc<Encoder>>>,
    rests: bool,
}

impl Screen {
    fn of(&self, capture: u64) -> Arc<Encoder> {
        Arc::clone(self.encoders.lock().unwrap().entry(capture).or_default())
    }
}

impl WindowProvider for Screen {
    fn list_windows(&self) -> Result<Vec<WindowInfo>, String> {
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

    fn start(&self, capture: u64, _: u32, _: CaptureOptions, sink: Arc<dyn FrameSink>) -> Result<Picture, String> {
        let encoder = self.of(capture);
        encoder.keyframe_wanted.store(true, Ordering::SeqCst);
        let rests = self.rests;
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
                let moves = !rests || into >= RESTS.0.as_nanos();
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
    fn input(&self, _: u64, _: InputEvent) -> Result<(), String> {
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
    client: Mutex<Option<Arc<WindowClient>>>,
}

impl WindowObserver for Viewer {
    fn connected(&self, _: Option<String>) {}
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
    fn failed(&self, message: String) {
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

fn run(path: Path, strategy: &str, rests: bool, turn: u64, lasts: Duration) -> Outcome {
    let mut parts = strategy.split('/');
    let (pacing, repair) = (parts.next().unwrap(), parts.next().expect("pacing/repair"));
    let transport = parts.next();
    let over = Arc::new(AtomicBool::new(false));
    let (ours, theirs) = UnixStream::pair().unwrap();
    let listener = Listener::bind(
        transport.map(|text| Choice::parse(text).unwrap()).as_ref(),
        Arc::new(|note| eprintln!("{note}")),
    )
    .unwrap();
    let (port, sent) = lay(path, listener.port(), turn, &over);
    let serving = Serving {
        direct: Some(listener),
        pacing: Chosen::with(
            Some(Choice::parse(pacing).unwrap()),
            Some(Choice::parse(repair).unwrap()),
        ),
        ..Serving::default()
    };
    std::thread::spawn(move || {
        serve(
            Arc::new(Screen {
                rests,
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
    let viewer = Arc::new(Viewer::default());
    let client = WindowClient::over(
        ours.try_clone().unwrap(),
        SendingHalf(ours.try_clone().unwrap()),
        viewer.clone(),
        || None,
        Some(connector),
    );
    *viewer.client.lock().unwrap() = Some(Arc::clone(&client));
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
    over.store(true, Ordering::SeqCst);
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
    let share_moving = if rests {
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
    let rests = arguments.next_if(|text| text == "rests").is_some();
    let seconds = arguments
        .next_if(|text| text.parse::<u64>().is_ok())
        .map_or(30, |text| text.parse().unwrap());
    let mut strategies: Vec<String> = arguments.collect();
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
                std::thread::spawn(move || run(path, &strategy, rests, turn, Duration::from_secs(seconds)))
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
