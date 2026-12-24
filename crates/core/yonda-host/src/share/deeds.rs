//! What a client has done to a window of this machine besides working in it: closing it, or
//! quitting its application.

use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};

use yonda_protocol::attach::{ActCame, ServerMessage, WindowInfo};

use super::{Outbox, Refusal, WindowProvider};

/// One thing asked for with [`ClientMessage::Act`](yonda_protocol::attach::ClientMessage::Act).
pub(super) struct Deed {
    pub window: u32,
    pub app: String,
    pub what: String,
    pub sure: bool,
}

/// What one client asked for, done one after the other beside everything else: it takes
/// seconds until it is known what came of it, and keys must not wait for that.
#[derive(Default)]
pub(super) struct Deeds(Mutex<Option<Sender<Deed>>>);

impl Deeds {
    pub fn ask(&self, deed: Deed, provider: &Arc<dyn WindowProvider>, outbox: &Arc<Outbox>) {
        let mut asked = self.0.lock().unwrap();
        // The thread is there from the first one on, and ends with the session.
        let sender = asked.get_or_insert_with(|| {
            let (sender, receiver) = channel();
            let (provider, outbox) = (Arc::clone(provider), Arc::clone(outbox));
            std::thread::spawn(move || {
                for deed in receiver {
                    // Whoever asked is gone. What is begun is finished; no more is begun.
                    if outbox.is_closed() {
                        return;
                    }
                    carry_out(deed, provider.as_ref(), &outbox);
                }
            });
            sender
        });
        let _ = sender.send(deed);
    }
}

fn carry_out(deed: Deed, provider: &dyn WindowProvider, outbox: &Outbox) {
    let Deed {
        window,
        app,
        what,
        sure,
    } = deed;
    let done = match provider.is_locked() {
        Some(true) => Err("The host is locked.".to_string()),
        _ => provider.act(window, &app, &what, sure),
    };
    let (came, message) = done.unwrap_or_else(|problem| (ActCame::Stays, Some(problem)));
    outbox.control(ServerMessage::Acted {
        window,
        what,
        came,
        message,
    });
    // The list the client has shows what is not there any more.
    if matches!(came, ActCame::Done | ActCame::Gone)
        && let Ok(list) = list(provider)
    {
        outbox.control(list);
    }
}

/// The windows there are, as a client is told of them.
pub(super) fn list(provider: &dyn WindowProvider) -> Result<ServerMessage, Refusal> {
    let mut windows: Vec<WindowInfo> = provider.list_windows()?;
    let locked = provider.is_locked();
    if locked == Some(true) {
        // Nobody at the machine could do it either.
        windows.iter_mut().for_each(|window| window.deeds.clear());
    }
    Ok(ServerMessage::Windows { windows, locked })
}
