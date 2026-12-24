//! What a client holds down in the window it was given.

use std::collections::BTreeSet;

use yonda_protocol::attach::InputEvent;

/// A key that is a state and not something held: it goes down and comes up to change it.
const CAPS_LOCK: u16 = 0x39;
/// Control, Shift, Alt and Meta, left and right.
const MODIFIERS: std::ops::RangeInclusive<u16> = 0xE0..=0xE7;

/// The keys and buttons that went down on this machine and have not come up. A client that
/// goes away in the middle of a drag, or whose window closes under it, cannot say so any
/// more, and whoever sits here next would find Command or a button held.
#[derive(Default)]
pub(super) struct Held {
    keys: BTreeSet<u16>,
    buttons: BTreeSet<u8>,
    pointer: (f64, f64),
}

impl Held {
    /// Takes note of an event that was carried out.
    pub(super) fn saw(&mut self, event: &InputEvent) {
        match *event {
            InputEvent::PointerMove { x, y } | InputEvent::Scroll { x, y, .. } => self.pointer = (x, y),
            InputEvent::PointerDown { x, y, button, .. } => {
                self.pointer = (x, y);
                self.buttons.insert(button);
            }
            InputEvent::PointerUp { x, y, button } => {
                self.pointer = (x, y);
                self.buttons.remove(&button);
            }
            InputEvent::Key { usage: CAPS_LOCK, .. } => {}
            InputEvent::Key { usage, down: true, .. } => {
                self.keys.insert(usage);
            }
            InputEvent::Key { usage, down: false, .. } => {
                self.keys.remove(&usage);
            }
            InputEvent::Text { .. } | InputEvent::Clipboard { .. } => {}
        }
    }

    /// What lets go of everything held, after which nothing is: the buttons where the
    /// pointer was last, then the keys, and the modifiers after the keys they were held for.
    pub(super) fn owed(&mut self) -> Vec<InputEvent> {
        let (x, y) = self.pointer;
        let buttons = std::mem::take(&mut self.buttons);
        let (modifiers, keys): (Vec<u16>, Vec<u16>) = std::mem::take(&mut self.keys)
            .into_iter()
            .partition(|usage| MODIFIERS.contains(usage));
        let up = |usage| InputEvent::Key {
            usage,
            down: false,
            modifiers: 0,
        };
        let buttons = buttons.into_iter().map(|button| InputEvent::PointerUp { x, y, button });
        buttons.chain(keys.into_iter().chain(modifiers).map(up)).collect()
    }
}
