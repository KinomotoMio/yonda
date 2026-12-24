//! The same value types the Rust caller uses. Describe their fields to UniFFI
//! here so the client crate has no dependency on a binding generator.

pub use yonda_client::Trouble;
pub use yonda_client::viewer::{ConnectionPhase, ViewerEvent, ViewerState};
pub use yonda_client::window::{ConnectionFailure, ConnectionFailureKind};

#[uniffi::remote(Enum)]
pub enum ConnectionFailureKind {
    HelperUnavailable,
    Transport,
    ChannelRead,
    HostClosed,
    Refused,
}

/// What stands in the way of reaching a host.
#[uniffi::remote(Enum)]
pub enum Trouble {
    /// The name leads nowhere.
    NoSuchName,
    /// It is not known yet that this machine is the host.
    HostKey,
    /// The machine that answers is not the one that was there before.
    HostKeyChanged,
    /// The host asks for something, such as a password.
    NeedsAnswer,
    /// The machine is there, and nothing answers at its door.
    Refused,
    /// Nothing answers.
    Unreachable,
    /// Nothing answers on a machine that the way leads through.
    WayBlocked,
    /// The host has no Yonda that could be run.
    NotInstalled,
    /// Another program of this machine holds the connection to the host.
    AlreadyConnected,
    Other,
}

#[uniffi::remote(Record)]
pub struct ConnectionFailure {
    pub kind: ConnectionFailureKind,
    pub message: String,
    #[uniffi(default = None)]
    pub trouble: Option<Trouble>,
    #[uniffi(default = None)]
    pub code: Option<String>,
}

#[uniffi::remote(Enum)]
pub enum ConnectionPhase {
    Idle,
    Connecting,
    Connected,
}

#[uniffi::remote(Record)]
pub struct ViewerState {
    pub phase: ConnectionPhase,
    pub attempt: u64,
    pub open_window: Option<u32>,
    pub opening: Option<u32>,
}

#[uniffi::remote(Enum)]
pub enum ViewerEvent {
    Connect,
    Connected { attempt: u64 },
    Disconnect,
    Open { window: u32 },
    Opened { window: u32 },
    StopOpening,
    Closed,
}

#[uniffi::export]
pub fn initial_viewer_state() -> ViewerState {
    ViewerState::default()
}

#[uniffi::export]
pub fn viewer_accepts(state: ViewerState, attempt: u64) -> bool {
    state.accepts(attempt)
}

#[uniffi::export]
pub fn viewer_selection(state: ViewerState) -> Option<u32> {
    state.selection()
}

#[uniffi::export]
pub fn viewer_silent_seconds(state: ViewerState, steady: bool, elapsed: f64) -> Option<u32> {
    state.silent_seconds(steady, elapsed)
}

#[uniffi::export]
pub fn next_viewer_state(state: ViewerState, event: ViewerEvent) -> ViewerState {
    state.after(event)
}
