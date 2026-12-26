//! Sound beside the pictures of a session.

use super::*;

fn packet(number: u32) -> SoundPacket {
    SoundPacket {
        number,
        timestamp_us: 1,
        data: vec![number as u8; 240],
    }
}

fn hear(wanted: bool) -> ClientMessage {
    ClientMessage::Hear {
        codecs: if wanted {
            vec!["flac".to_string(), OPUS.to_string()]
        } else {
            Vec::new()
        },
    }
}

#[derive(Debug, PartialEq)]
enum Got {
    /// Whether sound comes, and why not.
    Said(bool, Option<String>),
    Sound(u32),
    Picture(u64),
}

impl Client {
    /// The next thing that is not statistics.
    fn got(&mut self) -> Got {
        loop {
            let (kind, payload) = self.next();
            match kind {
                FRAME_VIDEO => return Got::Picture(VideoFrame::decode(payload).unwrap().timestamp_us),
                FRAME_SOUND => return Got::Sound(SoundPacket::decode(payload).unwrap().1.number),
                _ => match ServerMessage::decode(&payload) {
                    Some(ServerMessage::Stats { .. }) => {}
                    Some(ServerMessage::Sound { codec, problem, .. }) => {
                        assert!(codec.as_deref().is_none_or(|codec| codec == OPUS));
                        return Got::Said(codec.is_some(), problem);
                    }
                    other => panic!("unexpected {other:?}"),
                },
            }
        }
    }

    /// Opens a window whose sound comes.
    fn listen(&mut self) -> Arc<dyn FrameSink> {
        self.send(hear(true));
        let (_, sink) = self.open(2);
        assert_eq!(self.got(), Got::Said(true, None));
        sink
    }

    fn asked_of_sound(&self) -> Vec<String> {
        let log = self.provider.log().into_iter();
        log.filter(|line| line.starts_with("hear") || line == "stop").collect()
    }
}

#[test]
fn a_client_that_never_asked_hears_nothing_and_is_told_nothing() {
    let mut client = Client::connect();
    let (_, sink) = client.open(2);
    sink.sound(packet(1), 1.0);
    sink.sound_ended("nobody wants to know".to_string());
    sink.frame(frame(true, 1));
    assert_eq!(client.got(), Got::Picture(1));
    client.send(ClientMessage::Close);
    assert!(matches!(client.control(), ServerMessage::Closed { .. }));
    assert_eq!(client.asked_of_sound(), ["stop"]);
}

#[test]
fn whether_sound_comes_is_said_after_each_window_is_open_and_when_it_is_asked_for() {
    let mut client = Client::connect();
    client.send(hear(true));
    client.settled();
    assert!(client.asked_of_sound().is_empty(), "there is no window yet");
    let (capture, sink) = client.open(1);
    // The frame it is in says which stream it is, as the message does.
    let message = client.control();
    let said = |comes: bool| ServerMessage::Sound {
        stream: capture as u8,
        codec: comes.then(|| OPUS.to_string()),
        problem: None,
    };
    assert_eq!(message, said(true));
    sink.sound(packet(7), 0.5);
    let (kind, payload) = client.next();
    assert_eq!(kind, FRAME_SOUND);
    assert_eq!(SoundPacket::decode(payload), Some((capture as u8, packet(7))));

    client.send(hear(false));
    assert_eq!(client.control(), said(false));
    sink.sound(packet(8), 0.5);
    client.send(hear(true));
    assert_eq!(client.got(), Got::Said(true, None));
    sink.sound(packet(9), 0.5);
    assert_eq!(client.got(), Got::Sound(9));
    // Said twice, the provider is asked once.
    client.send(hear(true));
    assert_eq!(client.got(), Got::Said(true, None));
    let asked = ["hear Some(96000)", "hear None", "hear Some(96000)"];
    assert_eq!(client.asked_of_sound(), asked);

    // It holds for the window opened next, and ends before the pictures do.
    client.open(2);
    assert_eq!(client.got(), Got::Said(true, None));
    assert_eq!(client.asked_of_sound()[3..], ["hear None", "stop", "hear Some(96000)"]);
}

#[test]
fn a_provider_without_sound_says_why_and_the_pictures_go_on() {
    let mut client = Client::connect();
    *client.provider.no_sound.lock().unwrap() = Some("not of this one".to_string());
    client.send(hear(true));
    let (_, sink) = client.open(2);
    assert_eq!(client.got(), Got::Said(false, Some("not of this one".to_string())));
    sink.sound(packet(1), 1.0);
    sink.frame(frame(true, 1));
    assert_eq!(client.got(), Got::Picture(1));

    // It may also turn out later, and once.
    *client.provider.no_sound.lock().unwrap() = None;
    client.send(hear(true));
    assert_eq!(client.got(), Got::Said(true, None));
    sink.sound_ended("no longer".to_string());
    sink.sound_ended("no longer".to_string());
    assert_eq!(client.got(), Got::Said(false, Some("no longer".to_string())));
    sink.sound(packet(2), 1.0);
    sink.frame(frame(false, 2));
    assert_eq!(client.got(), Got::Picture(2));
}

#[test]
fn silence_is_not_sent_and_a_picture_does_not_wait_for_it() {
    let mut client = Client::connect();
    let sink = client.listen();
    sink.sound(packet(1), 0.0);
    sink.sound(packet(2), 0.5);
    sink.sound(packet(3), 0.0);
    std::thread::sleep(Duration::from_millis(450));
    sink.sound(packet(23), 0.0);
    sink.sound(packet(24), 0.5);
    for number in [2, 3, 24] {
        assert_eq!(client.got(), Got::Sound(number));
    }
}

#[test]
fn sound_fits_the_background_allowance_and_keeps_playing() {
    let mut client = Client::connect();
    client.send(ClientMessage::Background { bitrate: Some(250_000) });
    let sink = client.listen();
    assert_eq!(client.asked_of_sound(), ["hear Some(24000)"]);
    sink.sound(packet(1), 0.5);
    assert_eq!(client.got(), Got::Sound(1));
    client.send(ClientMessage::Background { bitrate: None });
    client.rest(true);
    sink.sound(packet(2), 0.5);
    assert_eq!(client.got(), Got::Sound(2));
}

#[test]
fn sound_goes_on_while_nobody_looks() {
    let mut client = Client::connect();
    let sink = client.listen();
    client.rest(true);
    sink.frame(frame(true, 1));
    sink.sound(packet(1), 0.5);
    assert_eq!(client.got(), Got::Sound(1));
}

#[test]
fn nothing_is_heard_while_what_was_sent_is_not_arriving() {
    let mut client = Client::connect();
    let sink = client.listen();
    sink.frame(frame(true, 1));
    assert_eq!(client.got(), Got::Picture(1));
    client.send(ClientMessage::Shown { timestamp_us: 1 });
    sink.frame(frame(false, 2));
    // Longer than the default pacer waits for a report before it stops the sending.
    std::thread::sleep(Duration::from_millis(1500));
    sink.sound(packet(1), 0.5);
    client.send(ClientMessage::Shown { timestamp_us: 2 });
    client.settled_passing_pictures();
    sink.sound(packet(2), 0.5);
    assert_eq!(client.got(), Got::Sound(2));
}

impl Client {
    fn settled_passing_pictures(&mut self) {
        self.send(ClientMessage::List);
        loop {
            let (kind, payload) = self.next();
            assert_ne!(kind, FRAME_SOUND);
            if matches!(ServerMessage::decode(&payload), Some(ServerMessage::Windows { .. })) {
                return;
            }
        }
    }
}

#[test]
fn a_client_that_does_not_read_gets_the_latest_sound_and_not_all_of_it() {
    let mut client = Client::connect();
    let sink = client.listen();
    // More than the connection holds, so that nothing after it can leave.
    sink.frame(VideoFrame {
        data: vec![0; 4 * 1024 * 1024],
        ..frame(true, 1)
    });
    std::thread::sleep(Duration::from_millis(100));
    for number in 0..200 {
        sink.sound(packet(number), 0.5);
    }
    sink.frame(frame(false, 2));
    assert_eq!(client.got(), Got::Picture(1));
    let got: Vec<Got> = (0..11).map(|_| client.got()).collect();
    let mut wanted: Vec<Got> = (190..200).map(Got::Sound).collect();
    wanted.push(Got::Picture(2));
    assert_eq!(got, wanted);
}

/// A client with a direct connection, which it took before it opened anything.
fn directly() -> (Client, Arc<Taking>, Sender<ClientMessage>, Arc<Records>) {
    let (hand_over, links) = channel();
    let records = Arc::new(Records::default());
    let mut client = Client::served_with(Serving {
        direct: Some(Arc::new(Offering {
            links: Mutex::new(Some(links)),
        })),
        records: Arc::clone(&records),
        ..Serving::default()
    });
    assert!(matches!(client.control(), ServerMessage::Direct { .. }));
    let link = Arc::new(Taking::default());
    let (says, messages) = channel();
    *link.messages.lock().unwrap() = Some(messages);
    hand_over.send(Arc::clone(&link) as Arc<dyn Link>).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    (client, link, says, records)
}

#[test]
fn sound_takes_the_direct_connection_and_goes_twice_where_that_loses_some() {
    let (mut client, link, says, records) = directly();
    let sink = client.listen();
    sink.sound(packet(1), 0.5);
    sink.sound(packet(2), 0.5);
    link.lost.store(1, Ordering::SeqCst);
    sink.sound(packet(3), 0.5);
    sink.sound(packet(4), 0.5);
    assert_eq!(*link.sound.lock().unwrap(), [vec![1], vec![2], vec![2, 3], vec![3, 4]]);

    // How much of it there was is on record, for whoever wonders where the bits went.
    let on_record = || {
        let (_, lines) = yonda_protocol::record::read(&records.text(0).unwrap()).unwrap();
        let sound = |event: &Event| matches!(event, Event::Sound { .. });
        lines.into_iter().map(|line| line.event).find(sound)
    };
    eventually("it is not on record", || on_record().is_some());
    let bytes = 4 * 60 + 6 * 240;
    let packets = 4;
    assert_eq!(
        on_record(),
        Some(Event::Sound {
            packets,
            bytes,
            twice: 2
        })
    );

    // The connection goes: it is heard over the first one.
    drop(says);
    std::thread::sleep(Duration::from_millis(100));
    sink.sound(packet(5), 0.5);
    assert_eq!(client.got(), Got::Sound(5));
    assert_eq!(link.sound.lock().unwrap().len(), 4);
}

#[test]
fn the_bits_of_sound_are_taken_from_the_pictures_and_given_back() {
    let mut client = Client::connect();
    let sink = client.listen();
    let provider = Arc::clone(&client.provider);
    let encoded_at = move || provider.rates.lock().unwrap().last().unwrap().0;
    assert_eq!(encoded_at(), 2_000_000);
    let playing = Instant::now();
    let mut number = 0;
    while playing.elapsed() < Duration::from_millis(1500) {
        sink.sound(packet(number), 0.5);
        number += 1;
        // Until its time and not for a time: a busy machine sleeps longer, and would send less.
        let due = playing + Duration::from_millis(20) * number;
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
    }
    // About 50 packets a second of 240 bytes and 60 of headers.
    let without = encoded_at();
    assert!((1_860_000..1_950_000).contains(&without), "{without}");
    let waited = Instant::now();
    while encoded_at() != 2_000_000 {
        assert!(waited.elapsed() < Duration::from_secs(3), "still {}", encoded_at());
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn sound_is_encoded_at_less_on_a_path_that_carries_less() {
    let serving = Serving {
        pacing: Chosen::new(None),
        ..Serving::default()
    };
    let mut client = Client::served_with(serving.clone());
    client.listen();
    let mut other = Client::served_with(serving);
    for (pacing, asked) in [
        ("gcc:start=300000", 24_000),
        ("gcc:start=1000000", 48_000),
        ("steps", 96_000),
    ] {
        other.send(ClientMessage::Choose {
            pacing: Some(pacing.to_string()),
            transport: None,
            repair: None,
        });
        assert!(matches!(other.control(), ServerMessage::Chosen { problem: None, .. }));
        let waited = Instant::now();
        while client.asked_of_sound().last().unwrap() != &format!("hear Some({asked})") {
            assert!(
                waited.elapsed() < Duration::from_secs(3),
                "{:?}",
                client.asked_of_sound()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    assert_eq!(client.asked_of_sound().len(), 4, "each once");
}
