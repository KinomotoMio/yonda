use yonda_protocol::attach::{CLOSE, QUIT};

use super::*;

/// What the provider is asked to do to windows, which takes until the test lets it go on.
#[derive(Default)]
pub(super) struct Acting {
    held: Mutex<()>,
    log: Mutex<Vec<String>>,
}

impl Acting {
    /// Agents are at work in `Codex`, and the window of nobody else is closed.
    pub(super) fn act(
        &self,
        window: u32,
        app: &str,
        what: &str,
        sure: bool,
    ) -> Result<(ActCame, Option<String>), String> {
        self.log.lock().unwrap().push(format!("{what} {window} of {app}"));
        let _held = self.held.lock().unwrap();
        self.log.lock().unwrap().push(format!("{window} is over"));
        match (what, app) {
            (CLOSE, "Codex") if !sure => Ok((ActCame::Agent, Some("Codex".to_string()))),
            (CLOSE, "otty" | "Codex") => Ok((ActCame::Done, None)),
            (CLOSE, _) => Ok((ActCame::Gone, None)),
            _ => Err("cannot do that".to_string()),
        }
    }

    fn log(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }

    fn wait_for(&self, done: usize) {
        let limit = Instant::now() + Duration::from_secs(5);
        while self.log().len() < done {
            assert!(Instant::now() < limit, "only {:?}", self.log());
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Client {
    fn act(&mut self, window: u32, app: &str, what: &str, sure: bool) {
        self.send(ClientMessage::Act {
            window,
            app: app.to_string(),
            what: what.to_string(),
            sure,
        });
    }

    fn acted(&mut self) -> (u32, ActCame, Option<String>) {
        match self.control() {
            ServerMessage::Acted {
                window, came, message, ..
            } => (window, came, message),
            other => panic!("expected what came of it, got {other:?}"),
        }
    }
}

#[test]
fn a_window_is_closed_beside_everything_else_and_the_list_follows() {
    let mut client = Client::connect();
    let provider = Arc::clone(&client.provider);
    client.open(2);
    let held = provider.acting.held.lock().unwrap();
    client.act(1, "otty", CLOSE, false);
    provider.acting.wait_for(1);

    // Keys go on meanwhile, and so does asking for the windows.
    client.send(ClientMessage::Input {
        event: InputEvent::Text { text: "hi".into() },
    });
    client.send(ClientMessage::List);
    assert!(matches!(client.control(), ServerMessage::Windows { .. }));
    assert!(provider.log().iter().any(|line| line.contains("hi")));
    // Another waits until it is known what came of the first.
    client.act(7, "otty", CLOSE, false);
    client.send(ClientMessage::List);
    assert!(matches!(client.control(), ServerMessage::Windows { .. }));
    assert_eq!(provider.acting.log(), ["close 1 of otty"]);

    drop(held);
    for window in [1, 7] {
        assert_eq!(client.acted(), (window, ActCame::Done, None));
        assert!(matches!(client.control(), ServerMessage::Windows { .. }));
    }
    assert_eq!(
        provider.acting.log(),
        ["close 1 of otty", "1 is over", "close 7 of otty", "7 is over"]
    );
}

#[test]
fn what_was_not_done_is_said_and_why() {
    let mut client = Client::connect();
    client.act(2, "Codex", CLOSE, false);
    assert_eq!(client.acted(), (2, ActCame::Agent, Some("Codex".to_string())));
    client.act(1, "otty", QUIT, false);
    assert_eq!(client.acted(), (1, ActCame::Stays, Some("cannot do that".to_string())));
    client.act(2, "Codex", CLOSE, true);
    assert_eq!(client.acted(), (2, ActCame::Done, None), "asked about once");
    assert!(matches!(client.control(), ServerMessage::Windows { .. }));
    // The number is another application's by now: the list the client has is an old one.
    client.act(1, "Notes", CLOSE, false);
    assert_eq!(client.acted(), (1, ActCame::Gone, None));
    assert!(matches!(client.control(), ServerMessage::Windows { .. }));
}

#[test]
fn nothing_is_offered_or_done_while_the_host_is_locked() {
    let mut client = Client::connect();
    let mut offered = |locked| {
        *client.provider.locked.lock().unwrap() = locked;
        client.send(ClientMessage::List);
        let ServerMessage::Windows { windows, .. } = client.control() else {
            panic!("expected windows")
        };
        windows.into_iter().map(|window| window.deeds.len()).collect::<Vec<_>>()
    };
    assert_eq!(offered(None), [1, 0]);
    assert_eq!(offered(Some(false)), [1, 0]);
    assert_eq!(offered(Some(true)), [0, 0]);
    client.act(1, "otty", CLOSE, true);
    let said = Some("The host is locked.".to_string());
    assert_eq!(client.acted(), (1, ActCame::Stays, said));
    assert_eq!(client.provider.acting.log(), [""; 0]);
}

#[test]
fn hanging_up_finishes_what_is_begun_and_begins_no_more() {
    let mut client = Client::connect();
    let provider = Arc::clone(&client.provider);
    let held = provider.acting.held.lock().unwrap();
    client.open(2);
    client.act(1, "otty", CLOSE, false);
    client.act(2, "otty", CLOSE, false);
    provider.acting.wait_for(1);
    drop(client);
    // The session is over: it has let go of the window that was open, and of the provider,
    // which the test and the one thing under way still hold.
    let limit = Instant::now() + Duration::from_secs(5);
    while Arc::strong_count(&provider) > 2 {
        assert!(Instant::now() < limit, "the session waits for what is under way");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(provider.log().last().unwrap(), "stop");
    drop(held);
    provider.acting.wait_for(2);
    while Arc::strong_count(&provider) > 1 {
        assert!(Instant::now() < limit, "something still waits");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(provider.acting.log(), ["close 1 of otty", "1 is over"]);
}

#[test]
fn a_window_that_is_shown_and_closes_ends_its_stream() {
    let (ours, theirs) = UnixStream::pair().unwrap();
    ours.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let reader = theirs.try_clone().unwrap();
    let demo = Arc::new(crate::demo::DemoProvider::default());
    std::thread::spawn(move || serve(demo, reader, theirs, Serving::default()));
    let mut client = Client {
        stream: ours,
        provider: Arc::default(),
    };
    client.control();
    client.send(ClientMessage::Open {
        window: 3,
        options: CaptureOptions::default(),
    });
    assert!(matches!(client.control(), ServerMessage::Opened { window: 3, .. }));
    client.act(3, "Yonda demo", CLOSE, false);
    let mut said = Vec::new();
    while said.len() < 3 {
        let (kind, payload) = client.next();
        said.extend((kind == FRAME_CONTROL).then(|| ServerMessage::decode(&payload).unwrap()));
    }
    let [
        ServerMessage::Closed { .. },
        ServerMessage::Acted {
            came: ActCame::Done, ..
        },
        ServerMessage::Windows { windows, .. },
    ] = said.as_slice()
    else {
        panic!("unexpected: {said:?}")
    };
    assert!(windows.iter().all(|window| window.id != 3));
}
