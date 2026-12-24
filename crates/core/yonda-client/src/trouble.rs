//! Why a host could not be reached, as far as that can be told, whatever it was tried with.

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
    Other,
}
