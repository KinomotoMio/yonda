//! A real host loop and a real client, joined by a socket where SSH would be and by the
//! direct connection over the loopback interface.
#![cfg(unix)]

use std::io::{self, Write};
use std::net::Ipv6Addr;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use yonda_client::window::{ConnectionFailure, Connector, Shortcut, Turn, WindowClient, WindowObserver};
use yonda_direct::{Direct, Listener};
use yonda_host::demo::DemoProvider;
use yonda_host::share::{Serving, serve};
use yonda_protocol::attach::{CaptureOptions, ClientMessage, InputEvent, VideoFrame, WindowInfo};

const SOON: Duration = Duration::from_secs(10);

/// Passes on the text of each frame, and reports each as shown, as an app does.
struct Watcher {
    frames: Mutex<Sender<String>>,
    client: Mutex<Option<Arc<WindowClient>>>,
}

impl WindowObserver for Watcher {
    fn connected(&self, _hostname: Option<String>) {}
    fn windows(&self, _windows: Vec<WindowInfo>) {}
    fn opened(&self, window: u32, _width: u32, _height: u32, _codec: String) {
        let _ = self.frames.lock().unwrap().send(format!("opened {window}"));
    }
    fn frame(&self, frame: VideoFrame) {
        if let Some(client) = self.client.lock().unwrap().as_ref() {
            let _ = client.shown(frame.timestamp_us);
        }
        let _ = self
            .frames
            .lock()
            .unwrap()
            .send(String::from_utf8_lossy(&frame.data).into_owned());
    }
    fn closed(&self, _reason: String) {}
    fn hears(&self, can: bool, _problem: Option<String>) {
        let _ = self.frames.lock().unwrap().send(format!("hears {can}"));
    }
    fn failed(&self, _message: String, _: Option<String>) {}
    fn disconnected(&self, _failure: Option<ConnectionFailure>) {}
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

struct Via(Direct);

impl Shortcut for Via {
    fn send(&self, message: &ClientMessage) -> bool {
        self.0.send(message)
    }
}

/// Reads frames until one satisfies `wanted`.
fn until(frames: &Receiver<String>, what: &str, wanted: impl Fn(&str) -> bool) -> String {
    let deadline = Instant::now() + SOON;
    loop {
        let left = deadline
            .checked_duration_since(Instant::now())
            .unwrap_or_else(|| panic!("no frame in time that {what}"));
        let frame = frames
            .recv_timeout(left)
            .unwrap_or_else(|_| panic!("no frame in time that {what}"));
        if wanted(&frame) {
            return frame;
        }
    }
}

/// Plays for a moment, as a player would, and says what was played.
fn play(client: &WindowClient, moment: Duration) -> Vec<String> {
    let mut played = Vec::new();
    let mut due = Instant::now();
    let until = due + moment;
    while due < until {
        let long = match client.next_sound() {
            Turn::Packet { data, .. } => {
                played.push(String::from_utf8(data).unwrap());
                20
            }
            Turn::Conceal => 20,
            Turn::Rest => 5,
        };
        // By the clock: a sleep takes longer than it was asked to on a machine that is busy.
        due += Duration::from_millis(long);
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
    }
    played
}

/// Numbers that go up, most of them by one.
fn assert_sounds_whole(played: &[String]) {
    let number = |text: &String| text.split(' ').nth(2).and_then(|number| number.parse::<u32>().ok());
    let numbers: Vec<u32> = played.iter().map(|text| number(text).expect("demo sound")).collect();
    assert!(numbers.len() > 20, "{played:?}");
    assert!(numbers.windows(2).all(|pair| pair[0] < pair[1]), "{numbers:?}");
    let next = numbers.windows(2).filter(|pair| pair[1] == pair[0] + 1).count();
    assert!(next * 2 >= numbers.len(), "{numbers:?}");
}

#[test]
fn video_and_input_take_the_direct_connection_fall_back_when_it_goes_and_return_to_it() {
    let (ours, theirs) = UnixStream::pair().unwrap();
    let listener = Listener::bind(None, Arc::new(|_| {})).unwrap();
    let port = listener.port();
    let host = {
        let reader = theirs.try_clone().unwrap();
        std::thread::spawn(move || {
            serve(
                Arc::new(DemoProvider::default()),
                reader,
                theirs,
                Serving {
                    direct: Some(listener),
                    ..Serving::default()
                },
            )
        })
    };

    // Counts what comes in datagrams, and what the client says over the direct connection.
    let by_datagram = Arc::new(AtomicUsize::new(0));
    let said_directly = Arc::new(AtomicUsize::new(0));
    // Whether the network lets the direct connection through.
    let reachable = Arc::new(AtomicBool::new(true));
    let connector: Connector = {
        let (by_datagram, said_directly) = (Arc::clone(&by_datagram), Arc::clone(&said_directly));
        let reachable = Arc::clone(&reachable);
        Arc::new(move |offer, client, observer| {
            assert_eq!(offer.port, port);
            if !reachable.load(Ordering::SeqCst) {
                return None;
            }
            let (arriving, leaving) = (Arc::downgrade(client), Arc::downgrade(client));
            let by_datagram = Arc::clone(&by_datagram);
            let arrival = move |arrival| {
                by_datagram.fetch_add(1, Ordering::SeqCst);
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
                (Ipv6Addr::LOCALHOST, offer.port).into(),
                &offer.certificate,
                &offer.token,
                arrival,
                gone,
            )
            .ok()?;
            struct Counting(Via, Arc<AtomicUsize>);
            impl Shortcut for Counting {
                fn send(&self, message: &ClientMessage) -> bool {
                    let sent = self.0.send(message);
                    if sent {
                        self.1.fetch_add(1, Ordering::SeqCst);
                    }
                    sent
                }
            }
            Some(Box::new(Counting(Via(direct), Arc::clone(&said_directly))) as Box<dyn Shortcut>)
        })
    };

    let (sender, frames) = channel();
    let watcher = Arc::new(Watcher {
        frames: Mutex::new(sender),
        client: Mutex::new(None),
    });
    let client = WindowClient::over(
        ours.try_clone().unwrap(),
        SendingHalf(ours),
        watcher.clone(),
        || None,
        Some(connector),
    );
    *watcher.client.lock().unwrap() = Some(Arc::clone(&client));

    client
        .open(
            1,
            CaptureOptions {
                frames_per_second: Some(60),
                ..Default::default()
            },
        )
        .unwrap();
    until(&frames, "says the window is open", |frame| frame == "opened 1");
    until(&frames, "shows window 1", |frame| frame.starts_with("demo window 1 "));

    // Before long the frames come in datagrams, and what is said about them goes the same way.
    let deadline = Instant::now() + SOON;
    while by_datagram.load(Ordering::SeqCst) < 20 || said_directly.load(Ordering::SeqCst) < 10 {
        assert!(Instant::now() < deadline, "the direct connection was never used");
        until(&frames, "keeps the picture coming", |_| true);
    }

    // What the person does reaches the window, and shows.
    client.input(InputEvent::Text { text: "direct".into() }).unwrap();
    until(&frames, "shows what was typed", |frame| {
        frame.contains("typed [direct]")
    });

    // What sounds there is heard, beside pictures that keep coming.
    client.hear(true).unwrap();
    until(&frames, "says that sound comes", |frame| frame == "hears true");
    assert_sounds_whole(&play(&client, Duration::from_secs(1)));
    until(&frames, "keeps the picture coming", |frame| {
        frame.starts_with("demo window 1 ")
    });

    // Another window: its frames and the message announcing it travel apart, and the app
    // still hears of the window first and sees nothing of the old one after.
    client
        .open(
            2,
            CaptureOptions {
                frames_per_second: Some(60),
                ..Default::default()
            },
        )
        .unwrap();
    until(&frames, "says the other window is open", |frame| frame == "opened 2");
    for _ in 0..20 {
        let frame = until(&frames, "comes after", |frame| frame != "hears true");
        assert!(frame.starts_with("demo window 2 "), "{frame}");
    }

    // The direct connection goes, and cannot be made again: the picture carries on over the
    // first one.
    let before = by_datagram.load(Ordering::SeqCst);
    reachable.store(false, Ordering::SeqCst);
    client.lost_shortcut();
    std::thread::sleep(Duration::from_millis(300));
    let settled = by_datagram.load(Ordering::SeqCst);
    assert!(
        settled - before < 30,
        "datagrams kept coming: {} more",
        settled - before
    );
    while frames.try_recv().is_ok() {}
    for _ in 0..20 {
        until(&frames, "keeps the picture coming without it", |frame| {
            frame.starts_with("demo window 2 ")
        });
    }
    assert_eq!(
        by_datagram.load(Ordering::SeqCst),
        settled,
        "nothing more came in datagrams"
    );
    play(&client, Duration::from_millis(500));
    assert_sounds_whole(&play(&client, Duration::from_secs(1)));
    client
        .input(InputEvent::Text {
            text: " and back".into(),
        })
        .unwrap();
    until(&frames, "shows what was typed after", |frame| {
        frame.contains("typed [ and back]")
    });

    // The network lets it through again: before long the frames come in datagrams again.
    reachable.store(true, Ordering::SeqCst);
    let deadline = Instant::now() + 2 * SOON;
    while by_datagram.load(Ordering::SeqCst) < settled + 20 {
        assert!(Instant::now() < deadline, "the direct connection was not made again");
        until(&frames, "keeps the picture coming meanwhile", |frame| {
            frame.starts_with("demo window 2 ")
        });
    }

    client.disconnect();
    host.join().unwrap();
}
