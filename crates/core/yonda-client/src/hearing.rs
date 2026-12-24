//! The sound of the window that is open, from when it arrives to when it is played.

use yonda_protocol::playout::{Playout, Turn};
use yonda_protocol::sound::SoundPacket;

pub(crate) struct Hearing {
    /// The stream the app has been told about.
    stream: Option<u8>,
    /// The host said that no more of it comes. What is still on its way then does not
    /// belong to what may be asked for next, which is numbered afresh.
    is_over: bool,
    playout: Playout,
    /// The app has nothing to play, or was not told yet that it has: it asks only from being
    /// told until there has been nothing for a while, or it stops of its own accord.
    is_quiet: bool,
}

impl Default for Hearing {
    fn default() -> Self {
        Hearing {
            stream: None,
            is_over: false,
            playout: Playout::default(),
            is_quiet: true,
        }
    }
}

impl Hearing {
    /// Another window is open now, or none.
    pub(crate) fn follow(&mut self, stream: Option<u8>) {
        self.stream = stream;
        self.is_over = false;
        self.is_quiet = true;
        self.playout.forget();
    }

    /// The host said whether the sound of `stream` comes. Returns whether that is about the
    /// window that is open.
    pub(crate) fn told(&mut self, stream: u8, comes: bool) -> bool {
        if self.stream != Some(stream) {
            return false;
        }
        self.is_over = !comes;
        // Whoever had it stopped has stopped asking too, in the middle of what was playing.
        self.is_quiet = true;
        if !comes {
            self.playout.forget();
        }
        true
    }

    /// Returns whether there is something to play after there was not.
    pub(crate) fn arrived(&mut self, stream: u8, packets: Vec<SoundPacket>, now_us: u64) -> bool {
        if self.stream != Some(stream) || self.is_over || packets.is_empty() {
            return false;
        }
        for packet in packets {
            self.playout.arrived(packet, now_us);
        }
        std::mem::take(&mut self.is_quiet)
    }

    pub(crate) fn next(&mut self, now_us: u64) -> Turn {
        let turn = self.playout.next(now_us);
        self.is_quiet = turn == Turn::Rest;
        turn
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(number: u32) -> Vec<SoundPacket> {
        vec![SoundPacket {
            number,
            timestamp_us: 0,
            data: vec![number as u8],
        }]
    }

    fn played(turn: Turn) -> Option<u8> {
        match turn {
            Turn::Packet { data, .. } => Some(data[0]),
            _ => None,
        }
    }

    #[test]
    fn it_is_said_once_that_there_is_something_to_play() {
        let mut hearing = Hearing::default();
        assert!(!hearing.arrived(3, packet(0), 0), "no window is open");
        hearing.follow(Some(3));
        assert!(!hearing.arrived(2, packet(0), 0), "of the window before");
        assert!(hearing.arrived(3, packet(0), 0));
        assert!(!hearing.arrived(3, packet(1), 20_000));
        assert_eq!(played(hearing.next(20_000)), Some(0));
        assert_eq!(played(hearing.next(40_000)), Some(1));
        while hearing.next(60_000) != Turn::Rest {}
        assert!(hearing.arrived(3, packet(9), 180_000));
    }

    /// The app stops playing, and asking, as soon as the person wants no sound.
    #[test]
    fn it_is_said_again_after_it_was_stopped_in_the_middle_of_playing() {
        let mut hearing = Hearing::default();
        hearing.follow(Some(3));
        assert!(hearing.arrived(3, packet(0), 0));
        assert_eq!(played(hearing.next(10_000)), Some(0));
        assert!(!hearing.arrived(3, packet(1), 20_000));
        hearing.told(3, false);
        assert!(!hearing.arrived(3, packet(2), 40_000), "still on its way");
        hearing.told(3, true);
        assert!(hearing.arrived(3, packet(0), 1_000_000));
        assert!(!hearing.arrived(3, packet(1), 1_020_000));

        // Another window, while nobody asks.
        hearing.follow(Some(4));
        assert!(hearing.arrived(4, packet(0), 2_000_000));
    }

    #[test]
    fn what_is_still_on_its_way_when_it_ends_is_not_taken_for_what_begins_next() {
        let mut hearing = Hearing::default();
        hearing.follow(Some(3));
        hearing.arrived(3, packet(100), 0);
        assert!(!hearing.told(2, false), "of the window before");
        assert_eq!(played(hearing.next(10_000)), Some(100));
        assert!(hearing.told(3, false));
        hearing.arrived(3, packet(101), 20_000);
        assert_eq!(hearing.next(30_000), Turn::Rest);
        assert!(hearing.told(3, true));
        assert!(hearing.arrived(3, packet(0), 1_000_000));
        assert_eq!(played(hearing.next(1_010_000)), Some(0));

        // Another window forgets it all, and hears its own without being told first.
        hearing.told(3, false);
        hearing.follow(Some(4));
        assert_eq!(hearing.next(1_020_000), Turn::Rest);
        assert!(hearing.arrived(4, packet(1), 2_000_000));
    }
}
