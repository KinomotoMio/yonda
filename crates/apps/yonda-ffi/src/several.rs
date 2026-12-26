//! What the core decides about several windows that are open here at once.

use yonda_client::several;
use yonda_protocol::attach;

use crate::WindowInfo;

/// A window that is open here.
#[derive(uniffi::Record)]
pub struct OpenWindow {
    pub window: WindowInfo,
    /// Higher for one that was used later.
    pub last_used: u64,
}

/// How many windows of a host are open at once at most.
#[uniffi::export]
pub fn most_windows() -> u32 {
    several::MOST_WINDOWS as u32
}

/// The window that was open before, among those there are now, by the id it has now.
#[uniffi::export]
pub fn same_window(before: WindowInfo, now: Vec<WindowInfo>) -> Option<u32> {
    let now: Vec<attach::WindowInfo> = now.into_iter().map(Into::into).collect();
    several::same_window(&before.into(), &now)
}

/// How much of the connection the other visible picture may take.
#[uniffi::export]
pub fn background_bitrate(target: u32, sent: u32, delay_ms: u32) -> u32 {
    several::background_bitrate(target, sent, delay_ms)
}

/// Which of the open windows are heard, so that nothing is heard twice.
#[uniffi::export]
pub fn heard_from(open: Vec<OpenWindow>) -> Vec<u32> {
    let open: Vec<_> = (open.into_iter())
        .map(|open| several::OpenWindow {
            window: open.window.into(),
            last_used: open.last_used,
        })
        .collect();
    several::heard_from(&open)
}
