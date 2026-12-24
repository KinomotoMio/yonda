//! Why a host could not be reached, as far as that can be told, whatever it was tried with,
//! and whether trying again may help.

use std::time::Duration;

/// What stands in the way. Whoever reaches the host judges it, and a caller finds the words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trouble {
    /// The name leads nowhere: there is no such host, or no network that would know it.
    NoSuchName,
    /// It is not known yet that this machine is the host.
    HostKey,
    /// The machine that answers is not the one that was there before.
    HostKeyChanged,
    /// The host asks for something, such as a password, that nobody is there to give.
    NeedsAnswer,
    /// The machine is there, and nothing answers at its door.
    Refused,
    /// Nothing answers: it is asleep, off, or on another network.
    Unreachable,
    /// The same of a machine that the way to the host leads through.
    WayBlocked,
    /// The host is reached, and has no Yonda that could be run.
    NotInstalled,
    /// Another program of this machine holds the connection to the host, and there is one for both.
    AlreadyConnected,
    Other,
}

impl Trouble {
    /// Whether it may be over by itself, for a host that was reached before: this machine has no
    /// network yet, or the host is asleep. A name that was good once is unknown as long as there
    /// is no network that knows it. What takes a person to change is not tried again.
    pub fn may_pass(self) -> bool {
        match self {
            Trouble::NoSuchName | Trouble::Refused | Trouble::Unreachable | Trouble::WayBlocked => true,
            Trouble::HostKey
            | Trouble::HostKeyChanged
            | Trouble::NeedsAnswer
            | Trouble::NotInstalled
            | Trouble::AlreadyConnected
            | Trouble::Other => false,
        }
    }
}

/// How long to wait before a host is tried again that was never reached so often in a row: soon
/// at first, since the network may only just be coming up, and then as often as costs nothing.
pub fn wait_after(failures: u32) -> Duration {
    Duration::from_secs(match failures {
        0 | 1 => 2,
        2 => 5,
        3 => 10,
        _ => 30,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_person_has_to_change_is_not_tried_again() {
        use Trouble::*;
        for trouble in [NoSuchName, Refused, Unreachable, WayBlocked] {
            assert!(trouble.may_pass(), "{trouble:?}");
        }
        for trouble in [
            HostKey,
            HostKeyChanged,
            NeedsAnswer,
            NotInstalled,
            AlreadyConnected,
            Other,
        ] {
            assert!(!trouble.may_pass(), "{trouble:?}");
        }
    }

    #[test]
    fn it_is_tried_soon_and_then_less_often() {
        let waits: Vec<_> = (1..=6).map(|failures| wait_after(failures).as_secs()).collect();
        assert_eq!(waits, [2, 5, 10, 30, 30, 30]);
    }
}
