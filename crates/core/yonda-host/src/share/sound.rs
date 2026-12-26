//! What becomes of the sound a provider hands over: what of it is sent, how, and what that
//! leaves for the pictures. Sound is never sent again and never waits behind pictures; its
//! bits come out of theirs, and the pacer is told nothing of it.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use yonda_protocol::attach::ServerMessage;
use yonda_protocol::record::Event;
use yonda_protocol::sound::{OPUS, SoundPacket};

use super::{CaptureSink, Outgoing};

/// Below this, of 1, nobody hears anything.
const SILENT: f32 = 3e-5;
/// How long silence is sent on, so that what fades out or pauses is not cut up.
const SILENCE_SENT: Duration = Duration::from_millis(400);
/// A path is taken to lose packets if more than one in this many was lost in that long.
const ONE_LOST_IN: u64 = 200;
const LOSS_WITHIN: Duration = Duration::from_secs(30);
const SECOND: Duration = Duration::from_secs(1);
/// What the headers of a datagram take, those of the layers below included.
const HEADERS: usize = 60;
/// Of what the pacer aims for, sound takes one part in this many at most.
const MOST_TAKEN: u32 = 4;
/// The encoder of the pictures is told of a change in what sound takes from this on.
const TAKES_OTHERWISE: u32 = 16_000;
/// Packets that wait to go inside SSH at most: a fifth of a second.
const MOST_WAITING: usize = 10;

/// What sound is encoded at beside pictures the pacer allows so many bits a second.
fn encoded_at(pacer: u32) -> u32 {
    match pacer {
        2_000_000.. => 96_000,
        600_000.. => 48_000,
        _ => 24_000,
    }
}

/// How far the provider is with what it was asked for.
#[derive(Debug, Default, PartialEq)]
enum State {
    #[default]
    Off,
    /// Being asked. It may already say, from another thread, why nothing comes of it.
    Starting(Option<String>),
    On,
}

/// The sound of one capture. Told the time.
#[derive(Default)]
pub(super) struct Sounding {
    state: State,
    /// What the provider encodes at, and since when.
    encoded: Option<(u32, Instant)>,
    heard: Option<Instant>,
    before: Option<SoundPacket>,
    /// Packets lost and sent by the path so far, about once a second.
    path: VecDeque<(Instant, u64, u64)>,
    loses: bool,
    /// The bytes of each datagram of the last second.
    sent: VecDeque<(Instant, usize)>,
    /// The bits a second the encoder of the pictures was last left without.
    taken: u32,
    /// Packets, their bytes, and those sent twice, since they were last put on record.
    unnoted: (u32, u32, u32),
    noted: Option<Instant>,
}

impl Sounding {
    /// Whether to send a packet as loud as this.
    fn is_worth_sending(&mut self, peak: f32, now: Instant) -> bool {
        if peak >= SILENT {
            self.heard = Some(now);
        }
        self.heard
            .is_some_and(|heard| now.saturating_duration_since(heard) < SILENCE_SENT)
    }

    /// What the path has lost and sent since it began.
    fn path(&mut self, lost: u64, sent: u64, now: Instant) {
        if self.path.back().is_some_and(|last| lost < last.1 || sent < last.2) {
            // Another connection than before.
            self.path.clear();
        }
        let is_past = |at: Instant, long: Duration| now.saturating_duration_since(at) >= long;
        while self.path.front().is_some_and(|first| is_past(first.0, LOSS_WITHIN)) {
            self.path.pop_front();
        }
        if self.path.back().is_none_or(|last| is_past(last.0, SECOND)) {
            self.path.push_back((now, lost, sent));
        }
        let (_, lost_before, sent_before) = self.path[0];
        self.loses = (lost - lost_before) * ONE_LOST_IN > sent - sent_before;
    }

    /// What goes into a datagram with `packet`: on a path that loses some, the one before too.
    fn with_the_one_before(&mut self, packet: SoundPacket) -> Vec<SoundPacket> {
        let before = self.before.replace(packet.clone());
        let before = before.filter(|before| self.loses && before.number.checked_add(1) == Some(packet.number));
        before.into_iter().chain([packet]).collect()
    }

    fn went(&mut self, packets: &[SoundPacket], now: Instant) {
        let bytes = HEADERS + packets.iter().map(|packet| packet.data.len()).sum::<usize>();
        self.sent.push_back((now, bytes));
        let (count, all, twice) = &mut self.unnoted;
        *count += 1;
        *all = all.saturating_add(bytes as u32);
        *twice += u32::from(packets.len() > 1);
    }

    /// What it took of the last second, of the `rate` that is for everything.
    fn takes(&mut self, rate: u32, now: Instant) -> u32 {
        let is_past = |at: Instant| now.saturating_duration_since(at) >= SECOND;
        while self.sent.front().is_some_and(|first| is_past(first.0)) {
            self.sent.pop_front();
        }
        let bits = 8 * self.sent.iter().map(|(_, bytes)| bytes).sum::<usize>();
        (bits as u32).min(rate / MOST_TAKEN)
    }

    /// The same, to be taken off what the pictures are encoded at.
    pub(super) fn take(&mut self, rate: u32, now: Instant) -> u32 {
        self.taken = self.takes(rate, now);
        self.taken
    }

    /// Whether that would be another amount by now. Once it takes nothing, all is given back.
    fn takes_otherwise(&mut self, rate: u32, now: Instant) -> bool {
        let takes = self.takes(rate, now);
        takes.abs_diff(self.taken) > TAKES_OTHERWISE || (takes == 0 && self.taken > 0)
    }

    /// What to encode it at from now on, if that is something else than before. Not said
    /// again within a second.
    fn encode_at(&mut self, pacer: u32, now: Instant) -> Option<u32> {
        let (bitrate, since) = self.encoded.filter(|_| self.state == State::On)?;
        let wanted = encoded_at(pacer);
        if wanted == bitrate || now.saturating_duration_since(since) < SECOND {
            return None;
        }
        self.encoded = Some((wanted, now));
        Some(wanted)
    }

    fn note(&mut self, now: Instant) -> Option<Event> {
        let lately = |noted| now.saturating_duration_since(noted) < SECOND;
        if self.unnoted.0 == 0 || self.noted.is_some_and(lately) {
            return None;
        }
        self.noted = Some(now);
        let (packets, bytes, twice) = std::mem::take(&mut self.unnoted);
        Some(Event::Sound { packets, bytes, twice })
    }
}

/// Sound that waits to go inside SSH.
#[derive(Default)]
pub(super) struct Waiting(Mutex<(VecDeque<(u8, SoundPacket)>, bool)>);

impl Waiting {
    /// Adds a packet, in the place of the oldest if there are too many. Returns whether the
    /// writer has to be told: not while it has yet to come to what it was told last.
    pub(super) fn add(&self, stream: u8, packet: SoundPacket) -> bool {
        let mut waiting = self.0.lock().unwrap();
        if waiting.0.len() >= MOST_WAITING {
            waiting.0.pop_front();
        }
        waiting.0.push_back((stream, packet));
        !std::mem::replace(&mut waiting.1, true)
    }

    /// All of it. `told`: because the writer was told of it.
    pub(super) fn take(&self, told: bool) -> VecDeque<(u8, SoundPacket)> {
        let mut waiting = self.0.lock().unwrap();
        waiting.1 &= !told;
        std::mem::take(&mut waiting.0)
    }
}

impl CaptureSink {
    /// Has the provider begin or stop, and tells the client what will come. With the
    /// session's `turn` held, as everything here that asks the provider.
    pub(super) fn hear(&self, wanted: bool) {
        if !wanted {
            self.stop_sound();
            return self.say_sound(false, None);
        }
        if self.sound.lock().unwrap().state == State::On {
            return self.say_sound(true, None);
        }
        let bitrate = encoded_at(self.paced_at().unwrap_or(0));
        {
            let mut sound = self.sound.lock().unwrap();
            sound.state = State::Starting(None);
            sound.encoded = Some((bitrate, Instant::now()));
        }
        // It may call back in here, so no lock is held.
        let asked = self.provider.hear(self.capture, Some(bitrate));
        // Held until it is said, so that the end is not said before the beginning.
        let mut sound = self.sound.lock().unwrap();
        let problem = match std::mem::take(&mut sound.state) {
            State::Starting(reason) => asked.err().or(reason),
            _ => None,
        };
        if problem.is_none() {
            sound.state = State::On;
        }
        self.say_sound(problem.is_none(), problem);
    }

    /// Before the capture itself is stopped, and when the client would hear no more.
    pub(super) fn stop_sound(&self) {
        let state = std::mem::take(&mut self.sound.lock().unwrap().state);
        if state != State::Off {
            let _ = self.provider.hear(self.capture, None);
        }
    }

    /// The provider has no more of it. The pictures go on.
    pub(super) fn end_sound(&self, reason: String) {
        if self.current.load(Ordering::SeqCst) != self.capture {
            return;
        }
        let mut sound = self.sound.lock().unwrap();
        match &mut sound.state {
            State::Off => {}
            State::Starting(why) => *why = Some(reason),
            State::On => {
                sound.state = State::Off;
                self.say_sound(false, Some(reason));
            }
        }
    }

    fn say_sound(&self, comes: bool, problem: Option<String>) {
        self.outbox.control(ServerMessage::Sound {
            stream: self.capture as u8,
            codec: comes.then(|| OPUS.to_string()),
            problem,
        });
    }

    fn paced_at(&self) -> Option<u32> {
        let paced = self.pacing.lock().unwrap();
        paced
            .as_ref()
            .map(|paced| super::limited(paced.pacer.rate(), self.background()).bitrate)
    }

    /// Several times a second: what changes with time alone, or with what the pacer decided.
    pub(super) fn keep_sound(&self) {
        let Some(rate) = self.paced_at() else { return };
        let now = Instant::now();
        let (encode_at, takes_otherwise, event) = {
            let mut sound = self.sound.lock().unwrap();
            (
                sound.encode_at(rate, now),
                sound.takes_otherwise(rate, now),
                sound.note(now),
            )
        };
        if encode_at.is_some()
            && let Err(reason) = self.provider.hear(self.capture, encode_at)
        {
            self.end_sound(reason);
        }
        if let Some(event) = event {
            self.note(event);
        }
        if takes_otherwise {
            self.aim_again();
        }
    }

    /// Sends a packet, if it is to be heard at all. Also at rest: whoever does not look may
    /// still listen.
    pub(super) fn send_sound(&self, packet: SoundPacket, peak: f32) {
        if self.current.load(Ordering::SeqCst) != self.capture {
            return;
        }
        let now = Instant::now();
        let stopped = {
            let paced = self.pacing.lock().unwrap();
            paced.as_ref().is_none_or(|paced| paced.pacer.stopped())
        };
        let link = self.outbox.direct.lock().unwrap().clone();
        let path = link.as_ref().map(|link| link.path());
        let packets = {
            let mut sound = self.sound.lock().unwrap();
            if let Some(path) = path {
                sound.path(path.lost_packets, path.sent_packets, now);
            }
            if sound.state != State::On || !sound.is_worth_sending(peak, now) || stopped {
                return;
            }
            sound.with_the_one_before(packet)
        };
        let stream = self.capture as u8;
        match link.map(|link| link.send_sound(stream, &packets)) {
            Some(Ok(0)) => {}
            Some(Ok(_)) => self.sound.lock().unwrap().went(&packets, now),
            // A connection that has gone is found out to be where its messages end.
            Some(Err(_)) | None => {
                // Nothing is lost inside SSH.
                let last = &packets[packets.len() - 1..];
                self.sound.lock().unwrap().went(last, now);
                if self.outbox.sound.add(stream, last[0].clone()) {
                    self.outbox.send(Outgoing::Sound);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(number: u32, size: usize) -> SoundPacket {
        SoundPacket {
            number,
            timestamp_us: 0,
            data: vec![0; size],
        }
    }

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    #[test]
    fn silence_is_sent_for_a_moment_and_what_follows_it_at_once() {
        let (mut sound, began) = (Sounding::default(), Instant::now());
        assert!(!sound.is_worth_sending(0.0, began), "nothing has sounded yet");
        assert!(sound.is_worth_sending(0.1, began + ms(20)));
        assert!(sound.is_worth_sending(2e-5, began + ms(40)));
        assert!(sound.is_worth_sending(0.0, began + ms(400)));
        assert!(!sound.is_worth_sending(0.0, began + ms(420)));
        assert!(!sound.is_worth_sending(f32::NAN, began + ms(9000)));
        assert!(sound.is_worth_sending(4e-5, began + ms(9020)));
    }

    #[test]
    fn a_packet_goes_twice_while_the_path_loses_some() {
        let (mut sound, began) = (Sounding::default(), Instant::now());
        let mut number = 0;
        let mut goes = |sound: &mut Sounding, second: u64, lost, sent| {
            sound.path(lost, sent, began + Duration::from_secs(second));
            number += 1;
            sound.with_the_one_before(packet(number, 10)).len()
        };
        assert_eq!(goes(&mut sound, 0, 40, 1000), 1, "what was lost before is past");
        assert_eq!(goes(&mut sound, 1, 40, 2000), 1);
        assert_eq!(goes(&mut sound, 2, 45, 2000), 1, "one in two hundred is not enough");
        assert_eq!(goes(&mut sound, 3, 51, 3000), 2);
        assert_eq!(goes(&mut sound, 20, 51, 3100), 2, "for as long as it was lately");
        assert_eq!(goes(&mut sound, 34, 51, 5000), 1);
        // Another connection, which counts from the start.
        assert_eq!(goes(&mut sound, 35, 3, 100), 1);
        assert_eq!(goes(&mut sound, 36, 4, 200), 2);

        // Not one that is not the one before.
        assert_eq!(sound.with_the_one_before(packet(100, 10)).len(), 1);
        assert_eq!(sound.with_the_one_before(packet(101, 10)).len(), 2);
    }

    #[test]
    fn what_it_takes_is_that_of_the_last_second_and_a_quarter_at_most() {
        let (mut sound, began) = (Sounding::default(), Instant::now());
        for number in 0..50u32 {
            sound.went(&[packet(number, 240)], began + ms(20 * u64::from(number)));
        }
        let end = began + ms(990);
        assert!(sound.takes_otherwise(2_000_000, end));
        assert_eq!(sound.take(2_000_000, end), 120_000);
        assert!(!sound.takes_otherwise(2_000_000, end));
        assert_eq!(sound.take(250_000, end), 62_500);
        assert_eq!(sound.take(2_000_000, end), 120_000);
        // It stops: less and less, and then nothing.
        assert!(!sound.takes_otherwise(2_000_000, began + ms(1100)));
        assert!(sound.takes_otherwise(2_000_000, began + ms(1200)));
        assert_eq!(sound.take(2_000_000, began + ms(1950)), 4_800);
        assert!(!sound.takes_otherwise(2_000_000, began + ms(1970)));
        assert!(sound.takes_otherwise(2_000_000, began + ms(1990)));
        assert_eq!(sound.take(2_000_000, began + ms(3000)), 0);
        assert!(!sound.takes_otherwise(2_000_000, began + ms(3000)));
    }

    #[test]
    fn it_is_encoded_at_less_where_the_pictures_get_less_and_told_so_once_a_second() {
        let (mut sound, began) = (Sounding::default(), Instant::now());
        assert_eq!(sound.encode_at(2_000_000, began), None, "not asked for");
        sound.state = State::On;
        sound.encoded = Some((encoded_at(2_000_000), began));
        assert_eq!(sound.encode_at(16_000_000, began + ms(5000)), None);
        assert_eq!(sound.encode_at(1_900_000, began + ms(5000)), Some(48_000));
        assert_eq!(sound.encode_at(250_000, began + ms(5500)), None);
        assert_eq!(sound.encode_at(250_000, began + ms(6000)), Some(24_000));
        assert_eq!(sound.encode_at(2_000_000, began + ms(7000)), Some(96_000));
    }

    #[test]
    fn it_is_put_on_record_once_a_second_while_there_is_any() {
        let (mut sound, began) = (Sounding::default(), Instant::now());
        assert_eq!(sound.note(began), None);
        sound.went(&[packet(1, 40)], began);
        sound.went(&[packet(1, 40), packet(2, 20)], began);
        let event = |packets, bytes, twice| Some(Event::Sound { packets, bytes, twice });
        assert_eq!(sound.note(began), event(2, 220, 1));
        sound.went(&[packet(3, 40)], began + ms(20));
        assert_eq!(sound.note(began + ms(900)), None);
        assert_eq!(sound.note(began + ms(1000)), event(1, 100, 0));
        assert_eq!(sound.note(began + ms(5000)), None);
    }

    #[test]
    fn what_waits_is_the_latest_and_the_writer_is_told_once() {
        let waiting = Waiting::default();
        assert!(waiting.add(1, packet(0, 1)));
        for number in 1..100 {
            assert!(!waiting.add(1, packet(number, 1)));
        }
        let numbers =
            |taken: VecDeque<(u8, SoundPacket)>| taken.iter().map(|(_, packet)| packet.number).collect::<Vec<_>>();
        // Taken along before a picture, the writer still comes to what it was told.
        assert_eq!(numbers(waiting.take(false)), (90..100).collect::<Vec<_>>());
        assert!(!waiting.add(1, packet(100, 1)));
        assert_eq!(numbers(waiting.take(true)), [100]);
        assert!(waiting.add(1, packet(101, 1)));
    }
}
