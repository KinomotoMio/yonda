//! `yonda windows` and `yonda window`: the window channel from a terminal. They show what a
//! host offers and whether a window's stream arrives; looking at the picture is an app's job.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use yonda_client::window::{ConnectionFailure, WindowClient, WindowObserver};
use yonda_protocol::attach::{ActCame, CaptureOptions, InputEvent, VideoFrame, WindowInfo};
use yonda_unix::connect::{over_socket, over_system_ssh};
use yonda_unix::ssh_control::SshControl;

use crate::record_commands::describe;
use crate::support::{fail, say};

pub enum Event {
    Connected,
    Locked(bool),
    Windows(Vec<WindowInfo>),
    Opened {
        window: u32,
        width: u32,
        height: u32,
        codec: String,
    },
    Frame(VideoFrame),
    Closed(String),
    Failed(String),
    Disconnected(Option<String>),
    Report(Option<String>),
    Acted(u32, ActCame, Option<String>),
    Chosen(String, Option<String>, Option<String>, Option<String>),
}

struct Forwarder(Mutex<Sender<Event>>);

impl Forwarder {
    fn send(&self, event: Event) {
        let _ = self.0.lock().unwrap().send(event);
    }
}

impl WindowObserver for Forwarder {
    fn connected(&self, _hostname: Option<String>) {
        self.send(Event::Connected);
    }
    fn windows(&self, windows: Vec<WindowInfo>) {
        self.send(Event::Windows(windows));
    }
    fn locked(&self, is_locked: bool) {
        self.send(Event::Locked(is_locked));
    }
    fn acted(&self, window: u32, _what: String, came: ActCame, message: Option<String>) {
        self.send(Event::Acted(window, came, message));
    }
    fn opened(&self, window: u32, width: u32, height: u32, codec: String) {
        self.send(Event::Opened {
            window,
            width,
            height,
            codec,
        });
    }
    fn frame(&self, frame: VideoFrame) {
        self.send(Event::Frame(frame));
    }
    fn closed(&self, reason: String) {
        self.send(Event::Closed(reason));
    }
    fn failed(&self, message: String, _: Option<String>) {
        self.send(Event::Failed(message));
    }
    fn disconnected(&self, failure: Option<ConnectionFailure>) {
        self.send(Event::Disconnected(failure.map(|failure| failure.message)));
    }
    fn chosen(&self, pacing: String, transport: Option<String>, repair: Option<String>, problem: Option<String>) {
        self.send(Event::Chosen(pacing, transport, repair, problem));
    }

    fn report(&self, record: Option<String>) {
        self.send(Event::Report(record));
    }
}

const PATIENCE: Duration = Duration::from_secs(20);

pub struct Connection {
    host: String,
    pub client: Arc<WindowClient>,
    events: Receiver<Event>,
}

impl Connection {
    pub fn open(host: &str, ssh_args: &[String], remote_yonda: Option<&str>) -> Self {
        let control = SshControl::new(host, ssh_args, &SshControl::default_state_directory());
        let (sender, events) = channel();
        let client = over_system_ssh(
            &control,
            remote_yonda,
            Arc::new(Forwarder(Mutex::new(sender))),
            &yonda_unix::settings::client(),
        )
        .unwrap_or_else(|error| fail(&format!("could not start ssh: {error}"), 1));
        let connection = Connection {
            host: host.to_string(),
            client,
            events,
        };
        match connection.next() {
            Event::Connected => connection,
            _ => fail(&format!("{host} did not answer as a Yonda host"), 1),
        }
    }

    /// To the host program on this machine, at its socket.
    fn open_here(socket: &std::path::Path) -> Self {
        let (sender, events) = channel();
        let client = over_socket(socket, Arc::new(Forwarder(Mutex::new(sender)))).unwrap_or_else(|_| {
            fail(
                "this machine is not sharing its windows: open Yonda and switch on sharing in its settings",
                1,
            )
        });
        let connection = Connection {
            host: "this machine".to_string(),
            client,
            events,
        };
        match connection.next() {
            Event::Connected => connection,
            _ => fail("what listens there did not answer as a Yonda host", 1),
        }
    }

    /// The next thing the host says. Ends the command when the host says it cannot help or
    /// goes away, since nothing useful can follow.
    pub fn next(&self) -> Event {
        match self.events.recv_timeout(PATIENCE) {
            Ok(Event::Failed(message)) => fail(&message, 1),
            Ok(Event::Disconnected(reason)) => fail(
                &format!(
                    "lost the connection to {}: {}",
                    self.host,
                    reason.unwrap_or_else(|| "closed".to_string())
                ),
                1,
            ),
            Ok(event) => event,
            Err(_) => fail(
                &format!("{} did not answer within {} seconds", self.host, PATIENCE.as_secs()),
                1,
            ),
        }
    }

    pub fn send(&self, sent: std::io::Result<()>) {
        if let Err(error) = sent {
            fail(&format!("could not reach {}: {error}", self.host), 1);
        }
    }
}

/// `yonda windows <host>`: the windows that can be opened.
pub fn run_list(host: &str, ssh_args: &[String], remote_yonda: Option<&str>) {
    let connection = Connection::open(host, ssh_args, remote_yonda);
    connection.send(connection.client.list());
    let windows = loop {
        if let Event::Windows(windows) = connection.next() {
            break windows;
        }
    };
    connection.client.disconnect();
    if windows.is_empty() {
        say("No windows to open.");
        return;
    }
    let width = |text: &dyn Fn(&WindowInfo) -> String, title: &str| {
        windows
            .iter()
            .map(|window| text(window).chars().count())
            .max()
            .unwrap_or(0)
            .max(title.len())
    };
    let size = |window: &WindowInfo| format!("{}x{}", window.width, window.height);
    let (id_width, app_width, size_width) = (
        width(&|w| w.id.to_string(), "ID"),
        width(&|w| w.app.clone(), "APP"),
        width(&size, "SIZE"),
    );
    let pad = |text: &str, width: usize| format!("{text}{}", " ".repeat(width - text.chars().count() + 2));
    say(&format!(
        "{}{}{}TITLE",
        pad("ID", id_width),
        pad("APP", app_width),
        pad("SIZE", size_width)
    ));
    for window in &windows {
        say(&format!(
            "{}{}{}{}",
            pad(&window.id.to_string(), id_width),
            pad(&window.app, app_width),
            pad(&size(window), size_width),
            window.title
        ));
    }
}

/// `yonda window <host> <id>`: open a window, count what arrives, optionally type into it,
/// and optionally say after `lose_after` frames that frames were lost, to see what the
/// host sends a client on its way with.
pub fn run_probe(
    host: &str,
    window: u32,
    frames: usize,
    lose_after: Option<usize>,
    text: Option<&str>,
    ssh_args: &[String],
    remote_yonda: Option<&str>,
) {
    let connection = Connection::open(host, ssh_args, remote_yonda);
    connection.send(connection.client.open(window, CaptureOptions::default()));
    let codec = loop {
        if let Event::Opened {
            window,
            width,
            height,
            codec,
        } = connection.next()
        {
            say(&format!("opened window {window}: {width}x{height} {codec}"));
            break codec;
        }
    };
    if let Some(text) = text {
        connection.send(connection.client.input(InputEvent::Text { text: text.to_string() }));
    }

    let started = Instant::now();
    let (mut received, mut keyframes, mut mending, mut bytes) = (0usize, 0usize, 0usize, 0usize);
    let mut last = None;
    while received < frames {
        match connection.next() {
            Event::Frame(frame) => {
                if received == 0 && !frame.keyframe {
                    fail("the stream did not start with a keyframe", 1);
                }
                received += 1;
                keyframes += usize::from(frame.keyframe);
                mending += usize::from(frame.mends);
                if lose_after == Some(received) {
                    connection.send(connection.client.lost_frames());
                }
                bytes += frame.data.len();
                last = Some(frame);
            }
            Event::Closed(reason) => fail(&format!("the window's stream ended: {reason}"), 1),
            _ => {}
        }
    }
    connection.client.disconnect();
    let mended = match lose_after {
        Some(_) => format!(", {mending} that mend"),
        None => String::new(),
    };
    say(&format!(
        "received {received} frames ({keyframes} keyframes{mended}, {bytes} bytes) in {:.1}s",
        started.elapsed().as_secs_f64()
    ));
    // The test codec's frames are text; show the last one so a script can check it.
    if codec == "test"
        && let Some(frame) = last
    {
        say(&format!("last frame: {}", String::from_utf8_lossy(&frame.data)));
    }
}

/// How long a host is given to hand over a record. One that keeps none says nothing.
const REPORT_PATIENCE: Duration = Duration::from_secs(10);

/// `yonda report <host>`: fetch the record of a stream the host sent, save it, sum it up.
pub fn run_report(
    host: &str,
    back: u32,
    output: Option<&str>,
    every: u64,
    ssh_args: &[String],
    remote_yonda: Option<&str>,
) {
    fetch_record(&Connection::open(host, ssh_args, remote_yonda), back, output, every);
}

/// `yonda host report`: the same, asked of the host program on this machine.
pub fn run_report_here(socket: &std::path::Path, back: u32, output: Option<&str>, every: u64) {
    fetch_record(&Connection::open_here(socket), back, output, every);
}

/// What a host program is asked to use from now on: at most one of the three.
#[derive(Default)]
pub struct Asked<'a> {
    pub pacing: Option<&'a str>,
    pub transport: Option<&'a str>,
    pub repair: Option<&'a str>,
}

/// `yonda host pacing|transport|repair [<strategy>]`: what the host program on this
/// machine paces its streams by, carries its direct connections with and answers a loss
/// with, after having it use what is `asked` for, if anything is.
pub fn run_choose_here(socket: &std::path::Path, asked: &Asked) {
    let connection = Connection::open_here(socket);
    connection.send(connection.client.choose(
        asked.pacing.map(str::to_string),
        asked.transport.map(str::to_string),
        asked.repair.map(str::to_string),
    ));
    let began = Instant::now();
    let (paced_by, carried_by, mended_by, problem) = loop {
        match connection
            .events
            .recv_timeout(REPORT_PATIENCE.saturating_sub(began.elapsed()))
        {
            Ok(Event::Chosen(pacing, transport, repair, problem)) => break (pacing, transport, repair, problem),
            Ok(Event::Failed(message)) => fail(&message, 1),
            Ok(Event::Disconnected(reason)) => fail(
                &format!(
                    "lost the connection to the host program: {}",
                    reason.unwrap_or_else(|| "closed".to_string())
                ),
                1,
            ),
            Ok(_) => {}
            Err(_) => fail(
                "the host program did not answer: the Yonda running here may be one that uses only what it was \
                 started with",
                1,
            ),
        }
    };
    connection.client.disconnect();
    let mut stands = format!("Streams are paced by {paced_by}");
    if let Some(mended_by) = &mended_by {
        stands.push_str(&format!(", a loss is answered with {mended_by}"));
    }
    if let Some(carried_by) = &carried_by {
        stands.push_str(&format!(", and direct connections carried with {carried_by}"));
    }
    if let Some(problem) = problem {
        fail(&format!("{problem}\nNothing changed for that. {stands}."), 2);
    }
    if asked.transport.is_some() && carried_by.is_none() {
        fail(
            &format!("the Yonda running here is one that cannot be given another transport. {stands}."),
            2,
        );
    }
    if asked.repair.is_some() && mended_by.is_none() {
        fail(
            &format!("the Yonda running here is one that answers a loss with a keyframe and nothing else. {stands}."),
            2,
        );
    }
    if asked.pacing.is_some() || asked.transport.is_some() || asked.repair.is_some() {
        say(&format!(
            "{stands}, from now until the host program is started again. A stream being sent begins afresh under \
             it, with a record of its own from here: `yonda host report --back 1` is what went before."
        ));
    } else {
        say(&format!("{stands}."));
    }
}

fn fetch_record(connection: &Connection, back: u32, output: Option<&str>, every: u64) {
    let host = connection.host.as_str();
    connection.send(connection.client.report(back));
    let asked = Instant::now();
    let record = loop {
        match connection
            .events
            .recv_timeout(REPORT_PATIENCE.saturating_sub(asked.elapsed()))
        {
            Ok(Event::Report(record)) => break record,
            Ok(Event::Failed(message)) => fail(&message, 1),
            Ok(Event::Disconnected(reason)) => fail(
                &format!(
                    "lost the connection to {host}: {}",
                    reason.unwrap_or_else(|| "closed".to_string())
                ),
                1,
            ),
            Ok(_) => {}
            Err(_) => fail(
                &format!("{host} did not hand over a record: the Yonda running there may be one that keeps none"),
                1,
            ),
        }
    };
    connection.client.disconnect();
    let Some(text) = record else {
        fail(
            &match back {
                0 => format!("{host} has not sent a stream since its Yonda was started"),
                back => format!("{host} has no record of a stream {back} before the latest"),
            },
            1,
        )
    };
    let (about, lines) = yonda_protocol::record::read(&text)
        .unwrap_or_else(|error| fail(&format!("what {host} handed over cannot be read: {error}"), 1));
    let file = output.map_or_else(
        || {
            let (year, month, day, hour, minute, second) = yonda_unix::system::local(std::time::SystemTime::now());
            format!("yonda-record-{year:04}{month:02}{day:02}-{hour:02}{minute:02}{second:02}.jsonl")
        },
        str::to_string,
    );
    // As the host wrote it, lines this version does not know included.
    std::fs::write(&file, &text).unwrap_or_else(|error| fail(&format!("{file}: {error}"), 1));
    describe(&about, &lines, None, every);
    say(&format!(
        "\nSaved as {file}: numbers only, nothing of what was on screen and no names or addresses.\n\
         `yonda replay {file} --pacing <strategy>` plays it back to another strategy."
    ));
}
