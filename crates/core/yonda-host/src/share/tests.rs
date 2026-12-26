//! One client's session, driven by hand over a socket pair, against a provider that only
//! records what it is asked to do.

use std::collections::BTreeMap;
use std::os::unix::net::UnixStream;
use std::time::Duration;

use super::*;

mod deeds;
mod sound;

/// Two fixed windows. A capture sends nothing by itself; tests push frames through the
/// sink they are handed, and can read back what the server asked for.
#[derive(Default)]
struct FakeProvider {
    sinks: Mutex<BTreeMap<u64, Arc<dyn FrameSink>>>,
    log: Mutex<Vec<String>>,
    rates: Mutex<Vec<(u32, u32)>>,
    /// How often something was put there, and what is there.
    clipboard: Mutex<(u64, Clipboard)>,
    /// How long starting a capture takes.
    starting_takes: Mutex<Duration>,
    /// Why there is no sound to be had.
    no_sound: Mutex<Option<String>>,
    locked: Mutex<Option<bool>>,
    /// How often a window was to come to the front.
    forward: AtomicU64,
    acting: deeds::Acting,
}

fn holding(text: &str) -> Clipboard {
    Clipboard {
        text: Some(text.into()),
        ..Default::default()
    }
}

impl FakeProvider {
    fn put_on_clipboard(&self, clipboard: Clipboard) {
        let mut held = self.clipboard.lock().unwrap();
        *held = (held.0 + 1, clipboard);
    }

    fn sink(&self) -> (u64, Arc<dyn FrameSink>) {
        let sinks = self.sinks.lock().unwrap();
        let (capture, sink) = sinks.iter().next_back().expect("a capture was started");
        (*capture, Arc::clone(sink))
    }

    fn log(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }
}

impl WindowProvider for FakeProvider {
    fn list_windows(&self) -> Result<Vec<WindowInfo>, Refusal> {
        Ok(vec![
            WindowInfo {
                id: 1,
                title: "Terminal".into(),
                app: "otty".into(),
                bundle: None,
                width: 800,
                height: 600,
                kind: Default::default(),
                deeds: vec![yonda_protocol::attach::CLOSE.to_string()],
            },
            WindowInfo {
                id: 2,
                title: "Agent".into(),
                app: "Codex".into(),
                bundle: None,
                width: 1200,
                height: 800,
                kind: Default::default(),
                deeds: Vec::new(),
            },
        ])
    }

    fn is_locked(&self) -> Option<bool> {
        *self.locked.lock().unwrap()
    }

    fn start(
        &self,
        capture: u64,
        window: u32,
        _: CaptureOptions,
        sink: Arc<dyn FrameSink>,
    ) -> Result<Picture, Refusal> {
        if window > 2 {
            return Err(format!("no window {window}").into());
        }
        self.log.lock().unwrap().push(format!("start window {window}"));
        let starting_takes = *self.starting_takes.lock().unwrap();
        std::thread::sleep(starting_takes);
        self.sinks.lock().unwrap().insert(capture, sink);
        Ok(Picture {
            width: 1600,
            height: 1200,
            codec: "test".into(),
        })
    }

    fn come_forward(&self, _: u64) {
        self.forward.fetch_add(1, Ordering::SeqCst);
    }

    fn stop(&self, capture: u64) {
        self.sinks.lock().unwrap().remove(&capture);
        self.log.lock().unwrap().push("stop".to_string());
    }

    fn input(&self, _: u64, event: InputEvent) -> Result<(), Refusal> {
        match event {
            InputEvent::Text { text } if text == "fail" => Err(Refusal {
                message: "cannot type here".to_string(),
                code: Some("noControl".to_string()),
            }),
            InputEvent::Clipboard { clipboard } => {
                self.put_on_clipboard(clipboard);
                Ok(())
            }
            event => {
                self.log.lock().unwrap().push(format!("input {event:?}"));
                Ok(())
            }
        }
    }

    fn act(&self, window: u32, app: &str, what: &str, sure: bool) -> Result<(ActCame, Option<String>), String> {
        self.acting.act(window, app, what, sure)
    }

    fn request_keyframe(&self, _: u64) {
        self.log.lock().unwrap().push("keyframe".to_string());
    }

    fn will_mend(&self, _: u64) {
        self.log.lock().unwrap().push("will mend".to_string());
    }

    fn decoded(&self, _: u64, timestamp_us: u64) {
        self.log.lock().unwrap().push(format!("decoded {timestamp_us}"));
    }

    fn request_mend(&self, _: u64) {
        self.log.lock().unwrap().push("mend".to_string());
    }

    fn clipboard_changes(&self) -> Option<u64> {
        Some(self.clipboard.lock().unwrap().0)
    }

    fn clipboard(&self) -> Clipboard {
        self.clipboard.lock().unwrap().1.clone()
    }

    fn set_rate(&self, _: u64, bitrate: u32, frames_per_second: u32) {
        self.rates.lock().unwrap().push((bitrate, frames_per_second));
    }

    fn hear(&self, _: u64, bitrate: Option<u32>) -> Result<(), String> {
        self.log.lock().unwrap().push(format!("hear {bitrate:?}"));
        self.no_sound.lock().unwrap().clone().map_or(Ok(()), Err)
    }
}

/// A client's end of a connection to a server running on another thread.
struct Client {
    stream: UnixStream,
    provider: Arc<FakeProvider>,
}

impl Client {
    fn connect() -> Self {
        Self::served_with(Serving::default())
    }

    fn served_with(serving: Serving) -> Self {
        let (ours, theirs) = UnixStream::pair().unwrap();
        ours.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let provider = Arc::new(FakeProvider::default());
        let windows: Arc<dyn WindowProvider> = provider.clone();
        let reader = theirs.try_clone().unwrap();
        std::thread::spawn(move || serve(windows, reader, theirs, serving));
        let mut client = Client { stream: ours, provider };
        assert!(matches!(
            client.control(),
            ServerMessage::Hello {
                version: PROTOCOL_VERSION,
                ..
            }
        ));
        client
    }

    fn send(&mut self, message: ClientMessage) {
        write_frame(&mut self.stream, FRAME_CONTROL, &message.encode()).unwrap();
    }

    fn next(&mut self) -> (u8, Vec<u8>) {
        read_frame(&mut self.stream)
            .expect("a frame within the timeout")
            .expect("connection open")
    }

    fn control(&mut self) -> ServerMessage {
        let (kind, payload) = self.next();
        assert_eq!(kind, FRAME_CONTROL, "expected a control frame");
        ServerMessage::decode(&payload).expect("a known message")
    }

    fn video(&mut self) -> VideoFrame {
        let (kind, payload) = self.next();
        assert_eq!(
            kind,
            FRAME_VIDEO,
            "expected a video frame, got {:?}",
            String::from_utf8_lossy(&payload)
        );
        VideoFrame::decode(payload).expect("a video frame")
    }

    fn open_after_closing(&mut self, window: u32) {
        assert!(matches!(self.control(), ServerMessage::Closed { .. }));
        self.open(window);
    }

    fn open(&mut self, window: u32) -> (u64, Arc<dyn FrameSink>) {
        self.send(ClientMessage::Open {
            window,
            options: CaptureOptions::default(),
        });
        assert!(matches!(self.control(), ServerMessage::Opened { codec, .. } if codec == "test"));
        self.provider.sink()
    }
}

fn frame(keyframe: bool, number: u64) -> VideoFrame {
    VideoFrame {
        keyframe,
        mends: false,
        timestamp_us: number,
        data: vec![number as u8; 16],
    }
}

#[test]
fn the_other_picture_yields_without_reopening_or_overriding_a_held_rate() {
    let serving = Serving::default();
    let records = Arc::clone(&serving.records);
    let mut client = Client::served_with(serving);
    let rates = Arc::clone(&client.provider);
    let last = || *rates.rates.lock().unwrap().last().unwrap();
    let flush = |client: &mut Client| {
        client.send(ClientMessage::List);
        assert!(matches!(client.control(), ServerMessage::Windows { .. }));
    };
    client.send(ClientMessage::Background { bitrate: Some(250_000) });
    let (_, sink) = client.open(2);
    assert_eq!(last(), (250_000, 5));
    sink.frame(frame(true, 7));
    assert_eq!(client.video().timestamp_us, 7);
    client.send(ClientMessage::Shown { timestamp_us: 7 });
    assert!(matches!(
        client.control(),
        ServerMessage::Stats {
            bitrate: 250_000,
            frames_per_second: 5,
            ..
        }
    ));
    client.send(ClientMessage::Rest { resting: true });
    client.send(ClientMessage::Background { bitrate: Some(500_000) });
    flush(&mut client);
    assert_eq!(last(), (500_000, 1));
    client.send(ClientMessage::Rest { resting: false });
    flush(&mut client);
    assert_eq!(last(), (500_000, 10));
    client.send(ClientMessage::Background { bitrate: None });
    flush(&mut client);
    assert_eq!(last(), (2_000_000, 30));
    let (about, lines) = yonda_protocol::record::read(&records.text(0).unwrap()).unwrap();
    let replay = pacing::replay(&about, &lines, None, Instant::now()).unwrap();
    let (_, played) = yonda_protocol::record::read(&replay.text()).unwrap();
    let limits: Vec<_> = played
        .iter()
        .filter_map(|line| match line.event {
            Event::Background { bitrate } => Some(bitrate),
            _ => None,
        })
        .collect();
    assert_eq!(limits, [250_000, 500_000, 0]);
    client.send(ClientMessage::Background { bitrate: Some(250_000) });
    client.send(ClientMessage::Open {
        window: 2,
        options: CaptureOptions {
            bitrate: Some(3_000_000),
            ..Default::default()
        },
    });
    assert!(matches!(client.control(), ServerMessage::Opened { .. }));
    assert_eq!(last(), (3_000_000, 30));
}

#[test]
fn a_capture_is_given_a_rate_and_reports_of_frames_shown_are_answered() {
    let mut client = Client::connect();
    let (_, sink) = client.open(2);
    assert_eq!(
        *client.provider.rates.lock().unwrap(),
        [(2_000_000, 30)],
        "a modest rate to start from"
    );

    sink.frame(frame(true, 7));
    assert_eq!(client.video().timestamp_us, 7);
    client.send(ClientMessage::Shown { timestamp_us: 7 });
    let ServerMessage::Stats {
        delay_ms,
        bitrate,
        frames_per_second,
        ..
    } = client.control()
    else {
        panic!("expected stats")
    };
    assert!(delay_ms < 1000, "{delay_ms}");
    assert_eq!((bitrate, frames_per_second), (2_000_000, 30));

    // A report about a frame that was never sent is not answered, and breaks nothing.
    client.send(ClientMessage::Shown { timestamp_us: 99 });
    client.send(ClientMessage::List);
    assert!(matches!(client.control(), ServerMessage::Windows { .. }));
}

#[test]
fn a_window_comes_forward_when_it_is_opened_and_not_when_it_is_opened_again() {
    let mut client = Client::connect();
    let forward = |client: &mut Client| {
        // Answered once whatever was said before is done.
        client.send(ClientMessage::List);
        while !matches!(client.control(), ServerMessage::Windows { .. }) {}
        client.provider.forward.load(Ordering::SeqCst)
    };
    client.open(2);
    assert_eq!(forward(&mut client), 1);
    client.open(2);
    assert_eq!(forward(&mut client), 1, "as for another size");
    client.open(1);
    assert_eq!(forward(&mut client), 2, "another window");
    client.send(ClientMessage::Close);
    client.open_after_closing(1);
    assert_eq!(forward(&mut client), 3, "it was closed since");
    let (_, sink) = client.provider.sink();
    sink.ended("gone".to_string());
    client.open_after_closing(1);
    assert_eq!(forward(&mut client), 4, "it ended by itself since");
    client.send(ClientMessage::Open {
        window: 9,
        options: CaptureOptions::default(),
    });
    assert_eq!(forward(&mut client), 4, "there is no such window");
    client.open(1);
    assert_eq!(forward(&mut client), 5, "nothing was open");
}

#[test]
fn a_host_is_told_to_pace_by_another_strategy_and_a_running_stream_goes_on_with_it() {
    use yonda_protocol::record::read;

    let serving = Serving {
        records: Arc::new(Records::default()),
        pacing: Chosen::new(None),
        ..Serving::default()
    };
    let paced_by = |back: usize| {
        let text = serving.records.text(back)?;
        Some(read(&text).unwrap().0.pacing)
    };
    let becomes = |pacing: &str| {
        let waited = Instant::now();
        while paced_by(0).as_deref() != Some(pacing) {
            assert!(waited.elapsed() < Duration::from_secs(5), "still {:?}", paced_by(0));
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let mut watching = Client::served_with(serving.clone());
    watching.open(2);
    assert_eq!(paced_by(0).as_deref(), Some("steps"));

    // Asked on another connection, as the command on the host does.
    let mut other = Client::served_with(serving.clone());
    let choose = |pacing: Option<&str>, transport: Option<&str>| ClientMessage::Choose {
        pacing: pacing.map(str::to_string),
        transport: transport.map(str::to_string),
        repair: None,
    };
    other.send(choose(None, None));
    assert_eq!(
        other.control(),
        ServerMessage::Chosen {
            pacing: "steps".to_string(),
            transport: None,
            repair: Some(repair::DEFAULT.to_string()),
            problem: None
        }
    );
    other.send(choose(Some("gcc:start=1000000"), None));
    assert_eq!(
        other.control(),
        ServerMessage::Chosen {
            pacing: "gcc:start=1000000".to_string(),
            transport: None,
            repair: Some(repair::DEFAULT.to_string()),
            problem: None
        }
    );
    // The stream goes on, with the new pacer's rate and a record of its own; what went
    // before is the record before it.
    becomes("gcc:start=1000000");
    assert_eq!(paced_by(1).as_deref(), Some("steps"));
    assert_eq!(watching.provider.rates.lock().unwrap().last(), Some(&(1_000_000, 30)));

    // What cannot be had changes nothing, and says why.
    for unknown in ["swift", "gcc:backoff=2"] {
        other.send(choose(Some(unknown), None));
        let ServerMessage::Chosen {
            pacing,
            problem: Some(_),
            ..
        } = other.control()
        else {
            panic!("expected a problem with {unknown}")
        };
        assert_eq!(pacing, "gcc:start=1000000");
    }

    // A rate the person watching chose is theirs: no choice of the host's takes it away.
    watching.send(ClientMessage::Open {
        window: 2,
        options: CaptureOptions {
            bitrate: Some(3_000_000),
            ..CaptureOptions::default()
        },
    });
    assert!(matches!(watching.control(), ServerMessage::Opened { .. }));
    assert_eq!(paced_by(0).as_deref(), Some("fixed:rate=3000000"));
    other.send(choose(Some("steps"), None));
    assert!(matches!(other.control(), ServerMessage::Chosen { problem: None, .. }));
    // A host that offers no direct connection has no transport to choose.
    other.send(choose(None, Some("bbr")));
    assert!(matches!(
        other.control(),
        ServerMessage::Chosen {
            transport: None,
            problem: Some(_),
            ..
        }
    ));
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(paced_by(0).as_deref(), Some("fixed:rate=3000000"));

    // And a stream begun after a choice is paced by it.
    watching.open(2);
    assert_eq!(paced_by(0).as_deref(), Some("steps"));
}

#[test]
fn a_loss_is_answered_with_what_was_chosen_and_a_keyframe_where_mending_cannot_be() {
    use yonda_protocol::record::read;

    let serving = Serving {
        records: Arc::new(Records::default()),
        pacing: Chosen::with(None, Some(Choice::parse("ltr").unwrap())),
        ..Serving::default()
    };
    let mut client = Client::served_with(serving.clone());
    let (_, sink) = client.open(2);
    // Told at once, so that the frames before any loss can be mended from.
    assert_eq!(client.provider.log()[..2], ["start window 2", "will mend"]);
    let asked = |client: &Client| -> Vec<String> {
        let all = client.provider.log();
        let from = all.iter().rposition(|line| line == "mark").map_or(0, |at| at + 1);
        all[from..].to_vec()
    };
    let mark = |client: &Client| client.provider.log.lock().unwrap().push("mark".to_string());
    let arrived = |timestamp_us: u64, decoded: bool| ClientMessage::Arrived {
        timestamp_us,
        at_us: timestamp_us,
        decoded,
    };
    // Answered once the message before it has been dealt with.
    let settled = |client: &mut Client| {
        client.send(ClientMessage::List);
        assert!(matches!(client.control(), ServerMessage::Windows { .. }));
    };
    sink.frame(frame(true, 1));
    assert_eq!(client.video().timestamp_us, 1);

    // A client that has not said what it decodes is sent a keyframe, whatever was chosen.
    mark(&client);
    client.send(ClientMessage::Keyframe { mend: true });
    settled(&mut client);
    assert_eq!(asked(&client), ["keyframe"]);

    // Once it has, the encoder is told what it decoded, and a loss on the way is mended.
    mark(&client);
    client.send(arrived(1, true));
    client.send(arrived(2, false));
    client.send(ClientMessage::Keyframe { mend: true });
    settled(&mut client);
    assert_eq!(asked(&client), ["decoded 1", "mend"]);

    // A frame that mends is one a client is sent on its way with, as a keyframe is: on the
    // record as that, and counted with what keyframes cost.
    let mending = VideoFrame {
        mends: true,
        ..frame(false, 5)
    };
    sink.frame(mending.clone());
    assert_eq!(client.video(), mending);

    // A decoder that could make nothing of what it was given gets a keyframe and no less.
    mark(&client);
    client.send(ClientMessage::Keyframe { mend: false });
    settled(&mut client);
    assert_eq!(asked(&client), ["keyframe"]);

    // An encoder that does not mend when asked is not waited on for ever.
    mark(&client);
    for _ in 0..5 {
        client.send(ClientMessage::Keyframe { mend: true });
    }
    settled(&mut client);
    assert_eq!(asked(&client), ["mend", "mend", "mend", "keyframe", "keyframe"]);
    // And is asked to mend again once something to go on from has come of it.
    sink.frame(frame(true, 9));
    assert_eq!(client.video().timestamp_us, 9);
    mark(&client);
    client.send(ClientMessage::Keyframe { mend: true });
    settled(&mut client);
    assert_eq!(asked(&client), ["mend"]);

    let (about, lines) = read(&serving.records.text(0).unwrap()).unwrap();
    assert_eq!(about.repair.as_deref(), Some("ltr"));
    assert!(lines.iter().any(|line| line.event == Event::Mend { timestamp_us: 5 }));

    // Chosen again while the stream runs: it begins afresh, and a loss is a keyframe again.
    let mut other = Client::served_with(serving.clone());
    other.send(ClientMessage::Choose {
        pacing: None,
        transport: None,
        repair: Some("fec".to_string()),
    });
    assert!(matches!(
        other.control(),
        ServerMessage::Chosen { repair: Some(repair), problem: Some(_), .. } if repair == "ltr"
    ));
    other.send(ClientMessage::Choose {
        pacing: None,
        transport: None,
        repair: Some("keyframe".to_string()),
    });
    assert!(matches!(
        other.control(),
        ServerMessage::Chosen { repair: Some(repair), problem: None, .. } if repair == "keyframe"
    ));
    let waited = Instant::now();
    while read(&serving.records.text(0).unwrap()).unwrap().0.repair.as_deref() != Some("keyframe") {
        assert!(
            waited.elapsed() < Duration::from_secs(5),
            "the stream did not begin afresh"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    mark(&client);
    client.send(arrived(9, true));
    client.send(ClientMessage::Keyframe { mend: true });
    settled(&mut client);
    assert_eq!(asked(&client), ["keyframe"]);
}

/// A direct connection that takes everything and keeps count of what it was given.
#[derive(Default)]
struct Taking {
    frames: AtomicUsize,
    padded: AtomicUsize,
    /// The numbers of the packets in each datagram of sound, and how many were lost.
    sound: Mutex<Vec<Vec<u32>>>,
    lost: AtomicU64,
    messages: Mutex<Option<Receiver<ClientMessage>>>,
}

impl Link for Taking {
    fn messages(&self) -> Option<Receiver<ClientMessage>> {
        self.messages.lock().unwrap().take()
    }
    fn send(&self, _: u8, _: &VideoFrame, _: usize, _: &dyn Fn(usize) -> usize) -> Result<Sent, NotSent> {
        self.frames.fetch_add(1, Ordering::SeqCst);
        Ok(Sent { pieces: 1, spares: 0 })
    }
    fn send_sound(&self, _: u8, packets: &[SoundPacket]) -> Result<usize, NotSent> {
        let numbers = packets.iter().map(|packet| packet.number).collect();
        self.sound.lock().unwrap().push(numbers);
        Ok(packets.iter().map(|packet| packet.data.len()).sum())
    }
    fn pad(&self, _: u8, _: u32, _: u16, bytes: usize) -> Result<usize, NotSent> {
        self.padded.fetch_add(1, Ordering::SeqCst);
        Ok(bytes)
    }
    fn path(&self) -> PathState {
        PathState {
            round_trip: Duration::from_millis(10),
            window: 16_000_000,
            lost_packets: self.lost.load(Ordering::SeqCst),
            sent_packets: 0,
        }
    }
    fn record(&self, _: Option<u64>) -> Vec<Span> {
        Vec::new()
    }
    fn age(&self) -> Duration {
        Duration::ZERO
    }
    fn close(&self) {}
}

/// Where a direct connection is on offer that the test hands over when it likes.
struct Offering {
    links: Mutex<Option<Receiver<Arc<dyn Link>>>>,
}

impl Offers for Offering {
    fn port(&self) -> u16 {
        1
    }
    fn certificate(&self) -> String {
        String::new()
    }
    fn offer(&self) -> std::io::Result<(String, Receiver<Arc<dyn Link>>)> {
        let links = self.links.lock().unwrap().take();
        links
            .map(|links| ("token".to_string(), links))
            .ok_or_else(|| std::io::Error::other("offered once"))
    }
    fn withdraw(&self, _: &str) {}
    fn transport(&self) -> String {
        "none".to_string()
    }
    fn choose(&self, _: &Choice) -> Result<(), String> {
        Ok(())
    }
}

#[test]
fn a_stream_that_probes_starts_and_begins_afresh_with_its_direct_connection_there() {
    // What went wrong on a real host: the session looked the connection up to tell the
    // pacer of it, the pacer answered with probes, and sending those looked it up again
    // while the first look was still held. The stream stopped for good.
    let (hand_over, links) = channel();
    let serving = Serving {
        direct: Some(Arc::new(Offering {
            links: Mutex::new(Some(links)),
        })),
        records: Arc::new(Records::default()),
        pacing: Chosen::new(Some(Choice::parse("gcc:probing=1").unwrap())),
        ..Serving::default()
    };
    let mut watching = Client::served_with(serving.clone());
    assert!(matches!(watching.control(), ServerMessage::Direct { .. }));
    // The client takes the offer before it opens a window, as the app does.
    let link = Arc::new(Taking::default());
    let (_says, messages) = channel();
    *link.messages.lock().unwrap() = Some(messages);
    hand_over.send(Arc::clone(&link) as Arc<dyn Link>).unwrap();
    let padded = |more_than: usize| {
        let waited = Instant::now();
        while link.padded.load(Ordering::SeqCst) <= more_than {
            assert!(waited.elapsed() < Duration::from_secs(5), "no probe was sent");
            std::thread::sleep(Duration::from_millis(10));
        }
        link.padded.load(Ordering::SeqCst)
    };
    std::thread::sleep(Duration::from_millis(100));

    let (_, sink) = watching.open(2);
    // The probes a stream starts with go out, and frames go on.
    let first = padded(0);
    sink.frame(frame(true, 1));
    sink.frame(frame(false, 2));
    assert_eq!(link.frames.load(Ordering::SeqCst), 2);

    // Chosen again while it runs: it begins afresh, probes again, and frames go on.
    let mut other = Client::served_with(serving.clone());
    other.send(ClientMessage::Choose {
        pacing: Some("gcc:probing=1,start=1000000".to_string()),
        transport: None,
        repair: None,
    });
    assert!(matches!(other.control(), ServerMessage::Chosen { problem: None, .. }));
    padded(first + 5);
    sink.frame(frame(true, 3));
    assert_eq!(link.frames.load(Ordering::SeqCst), 3);
    // And the session still answers.
    watching.send(ClientMessage::List);
    assert!(matches!(watching.control(), ServerMessage::Windows { .. }));
}

/// Somewhere direct connections would be offered, of which only the transport matters here.
struct Carried {
    transport: Mutex<String>,
}

impl Offers for Carried {
    fn port(&self) -> u16 {
        0
    }
    fn certificate(&self) -> String {
        String::new()
    }
    fn offer(&self) -> std::io::Result<(String, Receiver<Arc<dyn Link>>)> {
        Err(std::io::Error::other("no connections in this test"))
    }
    fn withdraw(&self, _: &str) {}
    fn transport(&self) -> String {
        self.transport.lock().unwrap().clone()
    }
    fn choose(&self, transport: &Choice) -> Result<(), String> {
        if transport.name == "reno" {
            return Err("there is no reno".to_string());
        }
        *self.transport.lock().unwrap() = transport.to_string();
        Ok(())
    }
}

#[test]
fn a_host_is_told_to_carry_connections_with_another_transport_and_streams_begin_afresh() {
    use yonda_protocol::record::read;

    let serving = Serving {
        direct: Some(Arc::new(Carried {
            transport: Mutex::new("cubic".to_string()),
        })),
        records: Arc::new(Records::default()),
        pacing: Chosen::new(Some(Choice::parse("gcc").unwrap())),
        ..Serving::default()
    };
    let about = |back: usize| Some(read(&serving.records.text(back)?).unwrap().0);
    let carried_with = |back: usize| about(back).and_then(|about| about.transport);
    let becomes = |transport: &str| {
        let waited = Instant::now();
        while carried_with(0).as_deref() != Some(transport) {
            assert!(waited.elapsed() < Duration::from_secs(5), "still {:?}", carried_with(0));
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let choose = |transport: &str| ClientMessage::Choose {
        pacing: None,
        transport: Some(transport.to_string()),
        repair: None,
    };
    let mut watching = Client::served_with(serving.clone());
    watching.open(2);
    assert_eq!(carried_with(0).as_deref(), Some("cubic"));

    let mut other = Client::served_with(serving.clone());
    other.send(choose("none:window=4000000"));
    assert_eq!(
        other.control(),
        ServerMessage::Chosen {
            pacing: "gcc".to_string(),
            transport: Some("none:window=4000000".to_string()),
            repair: Some(repair::DEFAULT.to_string()),
            problem: None
        }
    );
    // The stream begins afresh: the same pacing strategy from its start, in a record
    // that says what it is carried with now. What went before is the record before it.
    becomes("none:window=4000000");
    assert_eq!(about(0).unwrap().pacing, "gcc");
    assert_eq!(carried_with(1).as_deref(), Some("cubic"));

    // What cannot be had changes nothing, and says why.
    other.send(choose("reno"));
    assert_eq!(
        other.control(),
        ServerMessage::Chosen {
            pacing: "gcc".to_string(),
            transport: Some("none:window=4000000".to_string()),
            repair: Some(repair::DEFAULT.to_string()),
            problem: Some("there is no reno".to_string())
        }
    );

    // A rate the person watching holds stays held, and its record says the new transport.
    watching.send(ClientMessage::Open {
        window: 2,
        options: CaptureOptions {
            bitrate: Some(3_000_000),
            ..CaptureOptions::default()
        },
    });
    assert!(matches!(watching.control(), ServerMessage::Opened { .. }));
    other.send(choose("bbr"));
    assert!(matches!(other.control(), ServerMessage::Chosen { problem: None, .. }));
    becomes("bbr");
    assert_eq!(about(0).unwrap().pacing, "fixed:rate=3000000");
}

#[test]
fn a_record_is_kept_of_what_a_stream_did() {
    use yonda_protocol::record::{Line, read};

    let records = Arc::new(Records::default());
    let mut client = Client::served_with(Serving {
        records: Arc::clone(&records),
        ..Serving::default()
    });
    assert_eq!(records.text(0), None, "nothing until there is a stream");
    let (_, sink) = client.open(2);
    sink.frame(frame(true, 7));
    client.video();
    client.send(ClientMessage::Shown { timestamp_us: 7 });
    assert!(matches!(client.control(), ServerMessage::Stats { .. }));
    client.send(ClientMessage::Arrived {
        timestamp_us: 7,
        at_us: 123,
        decoded: false,
    });
    client.send(ClientMessage::Incomplete {
        timestamp_us: Some(8),
        received: 3,
        pieces: 4,
        gaps: vec![(2, 1)],
    });
    client.send(ClientMessage::Keyframe { mend: false });
    // Answered after the request before it has been dealt with.
    client.send(ClientMessage::List);
    assert!(matches!(client.control(), ServerMessage::Windows { .. }));

    let (about, lines) = read(&records.text(0).unwrap()).unwrap();
    assert_eq!(
        (
            about.pacing.as_str(),
            about.width,
            about.height,
            about.frames_per_second
        ),
        ("steps", 1600, 1200, 30)
    );
    assert!(lines.windows(2).all(|pair| pair[0].us <= pair[1].us));
    assert!(lines.iter().any(|line| line.event == Event::Turn {}));
    let happened: Vec<Event> = lines
        .into_iter()
        .map(|Line { event, .. }| event)
        .filter(|event| *event != Event::Turn {})
        .collect();
    // Another client of the same host is handed it for the asking, while the stream runs.
    let mut other = Client::served_with(Serving {
        records: Arc::clone(&records),
        ..Serving::default()
    });
    other.send(ClientMessage::Report { back: 0 });
    let ServerMessage::Report { record: Some(record) } = other.control() else {
        panic!("expected a record")
    };
    assert_eq!(read(&record).unwrap().0, about);
    other.send(ClientMessage::Report { back: 1 });
    assert_eq!(other.control(), ServerMessage::Report { record: None });

    assert_eq!(
        happened,
        [
            Event::Rate {
                bitrate: 2_000_000,
                frames_per_second: 30
            },
            Event::Direct { connected: false },
            Event::Sent {
                timestamp_us: 7,
                bytes: 16
            },
            Event::Keyframe { timestamp_us: 7 },
            Event::Shown { timestamp_us: 7 },
            Event::Arrived {
                timestamp_us: 7,
                client_us: 123
            },
            Event::Incomplete {
                timestamp_us: Some(8),
                received: 3,
                pieces: 4
            },
            Event::Gaps {
                timestamp_us: 8,
                runs: vec![(2, 1)]
            },
            Event::KeyframeAsked {},
        ]
    );
}

#[test]
fn nothing_more_is_sent_while_what_was_sent_goes_unreported() {
    let mut client = Client::connect();
    let (_, sink) = client.open(2);
    let keyframes_asked = |client: &Client| client.provider.log().iter().filter(|line| *line == "keyframe").count();
    // Statistics come every second by themselves, so they can turn up anywhere.
    fn video(client: &mut Client) -> VideoFrame {
        loop {
            let (kind, payload) = client.next();
            if kind == FRAME_VIDEO {
                return VideoFrame::decode(payload).expect("a video frame");
            }
            assert!(matches!(
                ServerMessage::decode(&payload),
                Some(ServerMessage::Stats { .. })
            ));
        }
    }

    sink.frame(frame(true, 1));
    assert_eq!(video(&mut client).timestamp_us, 1);
    client.send(ClientMessage::Shown { timestamp_us: 1 });
    assert!(matches!(client.control(), ServerMessage::Stats { steady: true, .. }));

    // A frame that is sent and not reported: after a while, no more follow it.
    sink.frame(frame(false, 2));
    assert_eq!(video(&mut client).timestamp_us, 2);
    // Longer than the default pacer waits for a report before it stops the sending.
    std::thread::sleep(Duration::from_millis(1300));
    sink.frame(frame(false, 3));
    sink.frame(frame(true, 4));
    let asked = keyframes_asked(&client);

    // Reported at last. Sending starts again, lower, from a keyframe that is asked for.
    client.send(ClientMessage::Shown { timestamp_us: 2 });
    client.send(ClientMessage::List);
    loop {
        match client.control() {
            ServerMessage::Windows { .. } => break,
            ServerMessage::Stats { .. } => {}
            other => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!(keyframes_asked(&client), asked + 1);
    let (bitrate, _) = *client.provider.rates.lock().unwrap().last().unwrap();
    assert_eq!(
        bitrate, 2_000_000,
        "held up once and let go says nothing about what gets through"
    );
    sink.frame(frame(false, 5));
    sink.frame(frame(true, 6));
    assert_eq!(video(&mut client).timestamp_us, 6, "frames 3 to 5 were never sent");
}

#[test]
fn lists_windows() {
    let mut client = Client::connect();
    client.send(ClientMessage::List);
    let ServerMessage::Windows { windows, locked } = client.control() else {
        panic!("expected windows")
    };
    assert_eq!(windows.iter().map(|window| window.id).collect::<Vec<_>>(), [1, 2]);
    assert_eq!(locked, None);
}

#[test]
fn whether_the_host_is_locked_is_looked_at_each_time_the_windows_are_asked_for() {
    let mut client = Client::connect();
    for now in [Some(true), Some(false), None] {
        *client.provider.locked.lock().unwrap() = now;
        client.send(ClientMessage::List);
        let ServerMessage::Windows { windows, locked } = client.control() else {
            panic!("expected windows")
        };
        assert_eq!((windows.len(), locked), (2, now));
    }
}

#[test]
fn a_stream_is_announced_and_starts_at_a_keyframe() {
    let mut client = Client::connect();
    let (_, sink) = client.open(2);

    sink.frame(frame(false, 1)); // produced before the client could decode it
    sink.frame(frame(true, 2));
    sink.frame(frame(false, 3));
    assert_eq!(client.video(), frame(true, 2));
    assert_eq!(client.video(), frame(false, 3));
    assert_eq!(client.provider.log(), ["start window 2", "will mend", "keyframe"]);
}

#[test]
fn opening_another_window_ends_the_first_stream() {
    let mut client = Client::connect();
    let (_, first) = client.open(1);
    let (_, second) = client.open(2);

    first.frame(frame(true, 1)); // a straggler from the capture that was replaced
    second.frame(frame(true, 2));
    assert_eq!(client.video(), frame(true, 2));
    assert_eq!(
        client.provider.log(),
        [
            "start window 1",
            "will mend",
            "keyframe",
            "stop",
            "start window 2",
            "will mend",
            "keyframe"
        ]
    );
}

#[test]
fn input_reaches_the_open_window_and_failures_are_reported() {
    let mut client = Client::connect();
    client.send(ClientMessage::Input {
        event: InputEvent::Text {
            text: "ignored: nothing is open".into(),
        },
    });
    client.open(1);
    client.send(ClientMessage::Input {
        event: InputEvent::Key {
            usage: 0x28,
            down: true,
            modifiers: 0,
        },
    });
    client.send(ClientMessage::Input {
        event: InputEvent::Text { text: "fail".into() },
    });

    assert_eq!(
        client.control(),
        ServerMessage::Error {
            message: "cannot type here".into(),
            code: Some("noControl".into()),
        }
    );
    assert_eq!(
        client.provider.log(),
        [
            "start window 1",
            "will mend",
            "keyframe",
            "input Key { usage: 40, down: true, modifiers: 0 }"
        ]
    );
}

#[test]
fn what_the_person_copies_comes_back_and_nothing_else_does() {
    use yonda_protocol::keys::modifier::META;
    let mut client = Client::connect();
    client.open(1);
    let key = |down| ClientMessage::Input {
        event: InputEvent::Key {
            usage: 0x06,
            down,
            modifiers: META,
        },
    };
    let quiet = |client: &mut Client| {
        client
            .stream
            .set_read_timeout(Some(Duration::from_millis(250)))
            .unwrap();
        let mut byte = [0];
        let silent = client.stream.read(&mut byte).is_err();
        client.stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        silent
    };

    // A program copies, and nobody here did anything.
    client.provider.put_on_clipboard(holding("an agent's"));
    assert!(quiet(&mut client));

    // The person does, and it takes the program a moment.
    client.send(key(true));
    client.send(key(false));
    std::thread::sleep(Duration::from_millis(150));
    client.provider.put_on_clipboard(holding("the person's"));
    let copied = |text| ServerMessage::Clipboard {
        clipboard: holding(text),
    };
    assert_eq!(client.control(), copied("the person's"));

    // What they bring along to paste is not told back to them, though they also press keys.
    client.send(ClientMessage::Input {
        event: InputEvent::Clipboard {
            clipboard: holding("from here"),
        },
    });
    client.send(key(true));
    assert!(quiet(&mut client));
    assert_eq!(client.provider.clipboard(), holding("from here"));

    client.provider.put_on_clipboard(holding("another"));
    assert_eq!(client.control(), copied("another"));
}

#[test]
fn closing_and_a_window_going_away_are_both_reported() {
    let mut client = Client::connect();
    client.open(1);
    client.send(ClientMessage::Close);
    assert_eq!(
        client.control(),
        ServerMessage::Closed {
            reason: "closed".into()
        }
    );

    let (_, sink) = client.open(2);
    sink.ended("the window was closed".into());
    assert_eq!(
        client.control(),
        ServerMessage::Closed {
            reason: "the window was closed".into()
        }
    );
    sink.frame(frame(true, 9)); // nothing follows the end
    client.send(ClientMessage::List);
    assert!(matches!(client.control(), ServerMessage::Windows { .. }));
}

#[test]
fn it_is_told_that_a_window_is_sent_until_either_side_ends_it() {
    let (mut client, told) = telling();
    let comes_to = |expected: &[bool]| comes_to(&told, expected);
    let open = |client: &mut Client, window| {
        client.send(ClientMessage::Open {
            window,
            options: CaptureOptions::default(),
        });
    };
    open(&mut client, 1);
    comes_to(&[true]);
    client.provider.sink().1.ended("the window was closed".into());
    comes_to(&[true, false]);
    open(&mut client, 2);
    comes_to(&[true, false, true]);
    client.send(ClientMessage::Close);
    comes_to(&[true, false, true, false]);
    open(&mut client, 1);
    comes_to(&[true, false, true, false, true]);
    drop(client);
    comes_to(&[true, false, true, false, true, false]);
}

#[test]
fn a_window_that_cannot_be_opened_leaves_the_connection_usable() {
    let mut client = Client::connect();
    client.send(ClientMessage::Open {
        window: 99,
        options: CaptureOptions::default(),
    });
    assert_eq!(
        client.control(),
        ServerMessage::Error {
            message: "no window 99".into(),
            code: None,
        }
    );
    client.open(1);
}

#[test]
fn a_slow_client_gets_the_present_not_a_backlog() {
    let mut client = Client::connect();
    let (_, sink) = client.open(1);

    // Far more than the connection's buffers hold, while the client reads nothing.
    sink.frame(frame(true, 0));
    for number in 1..400 {
        sink.frame(VideoFrame {
            keyframe: false,
            mends: false,
            timestamp_us: number,
            data: vec![0; 64 * 1024],
        });
    }
    sink.frame(frame(true, 1000));
    let asked = client
        .provider
        .log()
        .iter()
        .filter(|entry| *entry == "keyframe")
        .count();
    assert!(asked >= 2, "a fresh keyframe is requested when frames are dropped");
    assert!(asked <= 3, "and not one for each frame left out: {asked}");

    let mut received = Vec::new();
    client
        .stream
        .set_read_timeout(Some(Duration::from_millis(300)))
        .unwrap();
    while let Ok(Some((FRAME_VIDEO, payload))) = read_frame(&mut client.stream) {
        received.push(VideoFrame::decode(payload).unwrap());
    }
    assert!(received.len() < 100, "{} frames were delivered", received.len());
    // After a gap, the stream resumes at a keyframe.
    for pair in received.windows(2) {
        let contiguous = pair[1].timestamp_us == pair[0].timestamp_us + 1;
        assert!(
            contiguous || pair[1].keyframe,
            "gap before {} without a keyframe",
            pair[1].timestamp_us
        );
    }
}

#[test]
fn the_server_lets_go_when_the_client_stops_sending() {
    let mut client = Client::connect();
    let (_, sink) = client.open(1); // the test keeps this sink, as a careless provider might
    sink.frame(frame(true, 1));
    assert_eq!(client.video(), frame(true, 1));

    client.stream.shutdown(std::net::Shutdown::Write).unwrap();
    assert_eq!(
        read_frame(&mut client.stream).unwrap(),
        None,
        "the server closes its side too"
    );
    sink.frame(frame(true, 2)); // and a late frame goes nowhere, harmlessly
}

#[test]
fn disconnecting_stops_the_capture() {
    let client = {
        let mut client = Client::connect();
        client.open(1);
        client
    };
    let provider = Arc::clone(&client.provider);
    drop(client);
    for _ in 0..100 {
        if provider.log().last().map(String::as_str) == Some("stop") {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("capture was not stopped: {:?}", provider.log());
}

fn key(usage: u16, down: bool) -> ClientMessage {
    ClientMessage::Input {
        event: InputEvent::Key {
            usage,
            down,
            modifiers: 0,
        },
    }
}

/// What the provider was asked to do from the first input on.
fn since_input(provider: &FakeProvider) -> Vec<String> {
    let log = provider.log();
    let first = log.iter().position(|line| line.starts_with("input"));
    log[first.expect("some input")..].to_vec()
}

fn eventually(what: &str, is_so: impl Fn() -> bool) {
    let waited = Instant::now();
    while !is_so() {
        assert!(waited.elapsed() < Duration::from_secs(1), "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn what_is_still_held_comes_up_before_a_window_is_let_go_of() {
    let mut client = Client::connect();
    client.open(1);
    // Command and a letter stay down. Return came up, and Caps Lock is a state.
    for (usage, down) in [(0xE3, true), (0x28, true), (0x04, true), (0x28, false), (0x39, true)] {
        client.send(key(usage, down));
    }
    client.send(ClientMessage::Close);
    assert!(matches!(client.control(), ServerMessage::Closed { .. }));
    assert_eq!(
        since_input(&client.provider)[5..],
        [
            "input Key { usage: 4, down: false, modifiers: 0 }",
            "input Key { usage: 227, down: false, modifiers: 0 }",
            "stop"
        ]
    );

    // Said once: nothing is owed for the window opened next.
    client.open(2);
    client.send(ClientMessage::Close);
    assert!(matches!(client.control(), ServerMessage::Closed { .. }));
    assert_eq!(client.provider.log().last().unwrap(), "stop");
    let ups = client
        .provider
        .log()
        .iter()
        .filter(|line| line.contains("down: false"))
        .count();
    assert_eq!(ups, 3);
}

#[test]
fn a_connection_lost_during_a_drag_lets_go_of_the_button_where_it_was() {
    let mut client = Client::connect();
    client.open(1);
    client.send(ClientMessage::Input {
        event: InputEvent::PointerDown {
            x: 0.1,
            y: 0.2,
            button: 0,
            clicks: 1,
        },
    });
    client.send(ClientMessage::Input {
        event: InputEvent::PointerMove { x: 0.5, y: 0.75 },
    });
    let provider = Arc::clone(&client.provider);
    drop(client);
    eventually("the capture goes on", || provider.log().last().unwrap() == "stop");
    assert_eq!(
        since_input(&provider)[2..],
        ["input PointerUp { x: 0.5, y: 0.75, button: 0 }", "stop"]
    );
}

fn stops(provider: &FakeProvider) -> usize {
    provider.log().iter().filter(|line| *line == "stop").count()
}

/// Longer than three beats of the pulse.
const THREE_PULSES: Duration = Duration::from_millis(900);

/// A client whose `on_streaming` is kept, in order.
fn telling() -> (Client, Arc<Mutex<Vec<bool>>>) {
    let told = Arc::new(Mutex::new(Vec::new()));
    let tells = Arc::clone(&told);
    let client = Client::served_with(Serving {
        on_streaming: Some(Arc::new(move |is_streaming| tells.lock().unwrap().push(is_streaming))),
        ..Serving::default()
    });
    (client, told)
}

/// It is said by the pulse, and so a moment later.
fn comes_to(told: &Mutex<Vec<bool>>, expected: &[bool]) {
    let is_so = (0..200).any(|_| {
        std::thread::sleep(Duration::from_millis(10));
        *told.lock().unwrap() == expected
    });
    assert!(is_so, "{:?} and not {expected:?}", told.lock().unwrap());
}

#[test]
fn a_window_closed_by_the_client_is_stopped_once() {
    let (mut client, told) = telling();
    client.open(1);
    comes_to(&told, &[true]);
    client.send(ClientMessage::Close);
    assert!(matches!(client.control(), ServerMessage::Closed { .. }));
    assert_eq!(stops(&client.provider), 1);
    std::thread::sleep(THREE_PULSES);
    assert_eq!(stops(&client.provider), 1);
    comes_to(&told, &[true, false]);
}

#[test]
fn a_window_that_goes_away_is_let_go_of_too() {
    let (mut client, told) = telling();
    let (_, sink) = client.open(1);
    comes_to(&told, &[true]);
    client.send(key(0xE3, true));
    client.send(ClientMessage::List);
    assert!(matches!(client.control(), ServerMessage::Windows { .. }));
    sink.ended("the window was closed".into());
    assert!(matches!(client.control(), ServerMessage::Closed { .. }));
    eventually("the capture is kept", || stops(&client.provider) == 1);
    comes_to(&told, &[true, false]);
    let log = client.provider.log();
    assert_eq!(
        log[log.len() - 2..],
        ["input Key { usage: 227, down: false, modifiers: 0 }", "stop"]
    );
    std::thread::sleep(THREE_PULSES);
    assert_eq!(stops(&client.provider), 1);
}

#[test]
fn opening_a_window_after_one_went_away_stops_only_the_old_one() {
    let mut client = Client::connect();
    let (_, sink) = client.open(1);
    sink.ended("the window was closed".into());
    assert!(matches!(client.control(), ServerMessage::Closed { .. }));
    let (_, sink) = client.open(2);
    std::thread::sleep(THREE_PULSES);
    assert_eq!(stops(&client.provider), 1);
    sink.frame(frame(true, 1));
    assert_eq!(client.video().timestamp_us, 1, "and the new one goes on");
}

/// A session with nothing around it that would do anything by itself. What it has to say goes
/// nowhere.
fn session(provider: &Arc<FakeProvider>) -> (Session, Receiver<Outgoing>) {
    let (sender, outgoing) = channel();
    let session = Session {
        provider: Arc::clone(provider) as Arc<dyn WindowProvider>,
        outbox: Arc::new(Outbox {
            queue: Mutex::new(Some(sender)),
            queued_frames: Arc::default(),
            sound: Arc::default(),
            direct: Mutex::new(None),
        }),
        current: Arc::default(),
        current_sink: Mutex::new(None),
        connection: Mutex::default(),
        resting: Arc::default(),
        background: Arc::default(),
        hears: Mutex::default(),
        turn: Mutex::new(()),
        pacing: Chosen::new(None),
        offers: None,
        records: Arc::default(),
        copying: Arc::default(),
        held: Mutex::default(),
        deeds: Deeds::default(),
    };
    (session, outgoing)
}

/// Longer than a client that gives signs of life may be silent.
const LONG: Duration = Duration::from_secs(31);

#[test]
fn a_person_who_is_back_counts_before_the_next_sign_of_life() {
    let (session, _outgoing) = session(&Arc::default());
    session.handle(ClientMessage::Open {
        window: 1,
        options: CaptureOptions::default(),
    });
    session.handle(ClientMessage::Here);
    let falls_silent = || {
        let long_ago = Instant::now().checked_sub(LONG).unwrap();
        session.connection.lock().unwrap().heard(long_ago);
        assert!(!session.is_streaming(Instant::now()));
    };
    falls_silent();
    session.handle(ClientMessage::Rest { resting: false });
    assert!(session.is_streaming(Instant::now()), "the lid is open");
    falls_silent();
    session.handle(key(0x04, true));
    assert!(session.is_streaming(Instant::now()), "and somebody types");
    // It is there, and says itself that nobody looks.
    falls_silent();
    session.handle(ClientMessage::Rest { resting: true });
    assert!(!session.is_streaming(Instant::now()));
}

#[test]
fn a_client_that_falls_silent_holds_nothing_down_and_keeps_its_window() {
    let provider = Arc::default();
    let (session, _outgoing) = session(&provider);
    session.handle(ClientMessage::Open {
        window: 1,
        options: CaptureOptions::default(),
    });
    session.handle(key(0xE3, true));
    // One that never gave a sign may only be holding it for long.
    session.release_if_gone(Instant::now() + LONG);
    session.handle(ClientMessage::Here);
    session.release_if_gone(Instant::now());
    assert_eq!(since_input(&provider).len(), 1);
    for _ in 0..2 {
        session.release_if_gone(Instant::now() + LONG);
        assert_eq!(
            since_input(&provider)[1..],
            ["input Key { usage: 227, down: false, modifiers: 0 }"]
        );
    }
    assert!(session.sink().is_some());
}

#[test]
fn a_client_that_never_gave_a_sign_may_be_silent_for_long() {
    let (session, _outgoing) = session(&Arc::default());
    session.handle(ClientMessage::Open {
        window: 1,
        options: CaptureOptions::default(),
    });
    session.handle(key(0x04, true));
    assert!(session.is_streaming(Instant::now() + LONG));
}

#[test]
fn a_window_that_takes_long_to_open_is_waited_for_by_nobody_else() {
    let provider = Arc::new(FakeProvider::default());
    *provider.starting_takes.lock().unwrap() = Duration::from_secs(1);
    // Asked of the session itself: with a window opening, the pulse has nothing else to do.
    let (session, _outgoing) = session(&provider);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            session.handle(ClientMessage::Open {
                window: 1,
                options: CaptureOptions::default(),
            });
        });
        eventually("it does not start", || !provider.log().is_empty());
        let asked = Instant::now();
        session.stop_ended();
        assert!(asked.elapsed() < Duration::from_millis(500));
    });
    assert!(session.sink().is_some());
    assert_eq!(stops(&provider), 0);
}

impl Client {
    /// Until what was said before has been dealt with, passing over statistics, which come
    /// by themselves.
    fn settled(&mut self) {
        self.send(ClientMessage::List);
        loop {
            match self.control() {
                ServerMessage::Windows { .. } => return,
                ServerMessage::Stats { .. } => {}
                other => panic!("unexpected {other:?}"),
            }
        }
    }

    fn rest(&mut self, resting: bool) {
        self.send(ClientMessage::Rest { resting });
        self.settled();
    }

    fn asked(&self, what: &str) -> usize {
        self.provider.log().iter().filter(|line| *line == what).count()
    }

    fn frames_per_second(&self) -> u32 {
        self.provider.rates.lock().unwrap().last().unwrap().1
    }

    /// The next frame, passing over statistics.
    fn next_video(&mut self) -> VideoFrame {
        loop {
            let (kind, payload) = self.next();
            if kind == FRAME_VIDEO {
                return VideoFrame::decode(payload).expect("a video frame");
            }
            let message = ServerMessage::decode(&payload);
            assert!(matches!(message, Some(ServerMessage::Stats { .. })), "{message:?}");
        }
    }
}

#[test]
fn a_client_that_nobody_looks_at_is_sent_nothing_until_somebody_does() {
    let (mut client, told) = telling();
    let (_, sink) = client.open(2);
    sink.frame(frame(true, 1));
    assert_eq!(client.next_video().timestamp_us, 1);
    client.send(ClientMessage::Shown { timestamp_us: 1 });
    comes_to(&told, &[true]);

    client.rest(true);
    assert_eq!(client.frames_per_second(), 1);
    comes_to(&told, &[true, false]);
    let asked = client.asked("keyframe");
    sink.frame(frame(false, 2));
    sink.frame(frame(true, 3));
    client.send(ClientMessage::Keyframe { mend: false });
    client.send(ClientMessage::Keyframe { mend: true });
    // Said twice, it is said once.
    client.rest(true);
    assert_eq!(client.asked("keyframe"), asked);
    comes_to(&told, &[true, false]);
    // The capture itself goes on, and so does what says the connection carries.
    assert_eq!(stops(&client.provider), 0);
    for _ in 0..2 {
        assert!(matches!(client.control(), ServerMessage::Stats { steady: true, .. }));
    }

    let rates = client.provider.rates.lock().unwrap().len();
    client.rest(false);
    assert_eq!(client.provider.rates.lock().unwrap()[rates..], [(2_000_000, 30)]);
    assert_eq!(client.asked("keyframe"), asked + 1);
    // It goes on from a frame that builds on none that was left out.
    sink.frame(frame(false, 4));
    sink.frame(frame(true, 5));
    sink.frame(frame(false, 6));
    assert_eq!(client.next_video().timestamp_us, 5);
    assert_eq!(client.next_video().timestamp_us, 6);
    comes_to(&told, &[true, false, true]);
    client.rest(false);
    assert_eq!(client.asked("keyframe"), asked + 1);

    client.rest(true);
    client.send(ClientMessage::Close);
    while !matches!(client.control(), ServerMessage::Closed { .. }) {}
    comes_to(&told, &[true, false, true, false]);
}

#[test]
fn a_pacer_that_changes_its_mind_does_not_end_the_rest() {
    let serving = Serving {
        pacing: Chosen::new(None),
        ..Serving::default()
    };
    let mut client = Client::served_with(serving.clone());
    client.open(2);
    client.rest(true);
    let before = client.provider.rates.lock().unwrap().len();
    // Another strategy is chosen, which a running stream follows with a rate of its own.
    let mut other = Client::served_with(serving);
    other.send(ClientMessage::Choose {
        pacing: Some("gcc:start=1000000".to_string()),
        transport: None,
        repair: None,
    });
    assert!(matches!(other.control(), ServerMessage::Chosen { problem: None, .. }));
    let provider = Arc::clone(&client.provider);
    eventually("the choice is not followed", || {
        provider.rates.lock().unwrap().len() > before
    });
    assert_eq!(client.provider.rates.lock().unwrap()[before..], [(1_000_000, 1)]);
    client.rest(false);
    assert_eq!(client.provider.rates.lock().unwrap().last(), Some(&(1_000_000, 30)));
}

#[test]
fn a_window_opened_while_nobody_looks_waits_for_somebody() {
    let (mut client, told) = telling();
    client.rest(true);
    assert!(told.lock().unwrap().is_empty(), "there is no window yet");
    let (_, sink) = client.open(2);
    client.settled();
    assert_eq!(client.asked("keyframe"), 0);
    assert_eq!(client.frames_per_second(), 1);
    for _ in 0..2 {
        assert!(matches!(client.control(), ServerMessage::Stats { steady: true, .. }));
    }
    assert!(told.lock().unwrap().is_empty());
    sink.frame(frame(true, 1));
    client.rest(false);
    assert_eq!(client.asked("keyframe"), 1);
    assert_eq!(client.frames_per_second(), 30);
    comes_to(&told, &[true]);
    sink.frame(frame(true, 2));
    assert_eq!(client.next_video().timestamp_us, 2);
}

#[test]
fn the_first_picture_after_a_rest_is_asked_for_until_it_comes() {
    let mut client = Client::connect();
    let (_, sink) = client.open(2);
    client.rest(true);
    client.rest(false);
    let asked = client.asked("keyframe");
    // What was asked for does not come, and a picture that does not change sends nothing.
    let provider = Arc::clone(&client.provider);
    let keyframes = move || provider.log().iter().filter(|line| *line == "keyframe").count();
    eventually("it is not asked for again", || keyframes() > asked);
    sink.frame(frame(true, 1));
    assert_eq!(client.next_video().timestamp_us, 1);
    let asked = client.asked("keyframe");
    std::thread::sleep(THREE_PULSES);
    assert_eq!(client.asked("keyframe"), asked, "it has come");
}
