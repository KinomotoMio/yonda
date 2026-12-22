//! Bringing back what the person copies in the window they are shown.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use yonda_protocol::attach::{InputEvent, ServerMessage};
use yonda_protocol::keys::modifier;

use super::{COPYING_TAKES, Outbox, WindowProvider};

/// How often the clipboard is looked at while something may be copied.
const LOOK_AGAIN: Duration = Duration::from_millis(60);

/// One session's watch over the host's clipboard.
#[derive(Default)]
pub(super) struct Copying(Mutex<State>);

#[derive(Default)]
struct State {
    /// The clipboard as the client knows it.
    known: Option<u64>,
    /// Look until then.
    until: Option<Instant>,
    watching: bool,
}

/// Whether this can be the person copying: a shortcut, or a click on a button or a menu.
pub(super) fn may_copy(event: &InputEvent) -> bool {
    match event {
        InputEvent::Key { down, modifiers, .. } => *down && modifiers & (modifier::META | modifier::CONTROL) != 0,
        InputEvent::PointerUp { .. } => true,
        _ => false,
    }
}

impl Copying {
    /// Before the event is acted on, so that what comes of it is a change.
    pub(super) fn begin(&self, provider: &dyn WindowProvider) {
        let mut state = self.0.lock().unwrap();
        if state.until.is_none() {
            state.known = provider.clipboard_changes();
        }
        state.until = Some(Instant::now() + COPYING_TAKES);
    }

    /// The clipboard holds what the client put there, which is no news to it.
    pub(super) fn seen(&self, provider: &dyn WindowProvider) {
        self.0.lock().unwrap().known = provider.clipboard_changes();
    }

    /// Whether there is news, or nothing more to wait for.
    fn look(&self, provider: &dyn WindowProvider) -> Look {
        let mut state = self.0.lock().unwrap();
        let now = provider.clipboard_changes();
        if now.is_some() && now != state.known {
            state.known = now;
            return Look::Changed;
        }
        if state.until.is_none_or(|until| Instant::now() >= until) {
            (state.until, state.watching) = (None, false);
            return Look::Over;
        }
        Look::Same
    }
}

enum Look {
    Same,
    Changed,
    Over,
}

/// Looks for a while, on a thread of its own, and tells the client what was copied.
pub(super) fn watch(copying: &Arc<Copying>, provider: &Arc<dyn WindowProvider>, outbox: &Arc<Outbox>) {
    {
        let mut state = copying.0.lock().unwrap();
        if state.watching || state.known.is_none() {
            return;
        }
        state.watching = true;
    }
    let (copying, provider, outbox) = (Arc::clone(copying), Arc::clone(provider), Arc::clone(outbox));
    std::thread::spawn(move || {
        loop {
            match copying.look(provider.as_ref()) {
                Look::Over => return,
                Look::Same => {}
                Look::Changed => {
                    let clipboard = provider.clipboard();
                    if clipboard.is_worth_carrying() {
                        outbox.control(ServerMessage::Clipboard { clipboard });
                    }
                }
            }
            std::thread::sleep(LOOK_AGAIN);
        }
    });
}
