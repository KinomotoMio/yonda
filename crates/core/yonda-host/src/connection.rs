//! Whether a client that is connected to this machine is still there. Its connection, and what
//! it runs here, can outlive it by minutes: a laptop whose lid was closed, or that lost its
//! network, does not say goodbye, and nothing here notices. Decided here: when such a client no
//! longer counts, as connected or as looking at a window.

use std::time::{Duration, Instant};

/// A client that gave signs of life and has given none for so long is gone. Several times as
/// long as it leaves between two of them.
const GONE_AFTER: Duration = Duration::from_secs(30);

/// One connection of a client, for as long as it is open here.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Connection {
    heard: Option<Instant>,
    has_ended: bool,
}

impl Connection {
    /// The client gave a sign of life.
    ///
    /// Seam (entry): a platform says when, and that no more can come, and asks whether the client
    /// is there.
    pub fn heard(&mut self, now: Instant) {
        self.heard = Some(now);
    }

    /// Something else came from the client. From one that gives signs of life that is as good
    /// as one, and may come seconds before the next. One that never gave any may be silent for
    /// as long as it likes, and this must not change that.
    pub fn heard_otherwise(&mut self, now: Instant) {
        if self.heard.is_some() {
            self.heard(now);
        }
    }

    /// Nothing more can come from it. One of version 0.2.0 begins with that.
    pub fn ended(&mut self) {
        self.has_ended = true;
    }

    /// One that never gave a sign is of version 0.2.0, and there until its connection ends.
    pub fn is_there(&self, now: Instant) -> bool {
        self.heard.is_none() || self.gone_in(now).is_some()
    }

    /// How long until it counts as gone if nothing is heard. `None` if time changes nothing.
    pub fn gone_in(&self, now: Instant) -> Option<Duration> {
        let heard = self.heard.filter(|_| !self.has_ended)?;
        let left = GONE_AFTER.checked_sub(now.saturating_duration_since(heard))?;
        (!left.is_zero()).then_some(left)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_client_is_there_until_it_is_silent_for_long_and_again_once_it_is_heard() {
        let start = Instant::now();
        let after = |seconds| start + Duration::from_secs(seconds);
        let mut connection = Connection::default();
        connection.heard(start);
        assert!(connection.is_there(after(29)));
        assert_eq!(connection.gone_in(after(29)), Some(Duration::from_secs(1)));
        assert!(!connection.is_there(after(30)));
        assert_eq!(connection.gone_in(after(30)), None);
        connection.heard(after(300));
        assert!(connection.is_there(after(301)));
    }

    #[test]
    fn a_client_that_gives_no_signs_is_there_for_as_long_as_its_connection() {
        let start = Instant::now();
        let mut old = Connection::default();
        assert!(old.is_there(start));
        old.ended();
        assert!(old.is_there(start + Duration::from_secs(24 * 60 * 60)));
        assert_eq!(old.gone_in(start), None);
    }

    #[test]
    fn whatever_a_client_that_gives_signs_says_brings_it_back() {
        let start = Instant::now();
        let after = |seconds| start + Duration::from_secs(seconds);
        let mut connection = Connection::default();
        connection.heard(start);
        assert!(!connection.is_there(after(31)));
        connection.heard_otherwise(after(31));
        assert!(connection.is_there(after(32)));
        assert!(!connection.is_there(after(61)));

        let mut old = Connection::default();
        old.heard_otherwise(start);
        assert!(
            old.is_there(after(24 * 60 * 60)),
            "it is never expected to say anything"
        );
    }

    #[test]
    fn a_client_that_gave_signs_is_gone_once_it_can_give_none() {
        let start = Instant::now();
        let mut connection = Connection::default();
        connection.heard(start);
        connection.ended();
        assert!(!connection.is_there(start));
    }
}
