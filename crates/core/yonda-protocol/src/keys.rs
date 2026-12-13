//! Keys, in the numbering no platform owns: USB HID keyboard usages (usage page 0x07).
//!
//! A client turns its platform's key codes into usages before sending, and a host turns
//! them back, so a Mac can drive a Windows machine and the other way round. Each platform's
//! table lives here, next to the others, so the two ends of a connection cannot disagree.

/// Bits of `InputEvent::Key::modifiers`.
pub mod modifier {
    pub const SHIFT: u8 = 1 << 0;
    pub const CONTROL: u8 = 1 << 1;
    /// Option on a Mac.
    pub const ALT: u8 = 1 << 2;
    /// Command on a Mac, the Windows key on a PC.
    pub const META: u8 = 1 << 3;
    pub const CAPS_LOCK: u8 = 1 << 4;
    pub const FUNCTION: u8 = 1 << 5;
}

/// (macOS virtual key code, HID usage). From `Carbon/HIToolbox/Events.h` and the HID usage
/// tables; the ANSI codes are positions on the keyboard, not letters.
const MAC: &[(u16, u16)] = &[
    (0x00, 0x04), // A
    (0x0B, 0x05), // B
    (0x08, 0x06), // C
    (0x02, 0x07), // D
    (0x0E, 0x08), // E
    (0x03, 0x09), // F
    (0x05, 0x0A), // G
    (0x04, 0x0B), // H
    (0x22, 0x0C), // I
    (0x26, 0x0D), // J
    (0x28, 0x0E), // K
    (0x25, 0x0F), // L
    (0x2E, 0x10), // M
    (0x2D, 0x11), // N
    (0x1F, 0x12), // O
    (0x23, 0x13), // P
    (0x0C, 0x14), // Q
    (0x0F, 0x15), // R
    (0x01, 0x16), // S
    (0x11, 0x17), // T
    (0x20, 0x18), // U
    (0x09, 0x19), // V
    (0x0D, 0x1A), // W
    (0x07, 0x1B), // X
    (0x10, 0x1C), // Y
    (0x06, 0x1D), // Z
    (0x12, 0x1E), // 1
    (0x13, 0x1F), // 2
    (0x14, 0x20), // 3
    (0x15, 0x21), // 4
    (0x17, 0x22), // 5
    (0x16, 0x23), // 6
    (0x1A, 0x24), // 7
    (0x1C, 0x25), // 8
    (0x19, 0x26), // 9
    (0x1D, 0x27), // 0
    (0x24, 0x28), // Return
    (0x35, 0x29), // Escape
    (0x33, 0x2A), // Delete (backspace)
    (0x30, 0x2B), // Tab
    (0x31, 0x2C), // Space
    (0x1B, 0x2D), // -
    (0x18, 0x2E), // =
    (0x21, 0x2F), // [
    (0x1E, 0x30), // ]
    (0x2A, 0x31), // \
    (0x29, 0x33), // ;
    (0x27, 0x34), // '
    (0x32, 0x35), // `
    (0x2B, 0x36), // ,
    (0x2F, 0x37), // .
    (0x2C, 0x38), // /
    (0x39, 0x39), // Caps Lock
    (0x7A, 0x3A), // F1
    (0x78, 0x3B), // F2
    (0x63, 0x3C), // F3
    (0x76, 0x3D), // F4
    (0x60, 0x3E), // F5
    (0x61, 0x3F), // F6
    (0x62, 0x40), // F7
    (0x64, 0x41), // F8
    (0x65, 0x42), // F9
    (0x6D, 0x43), // F10
    (0x67, 0x44), // F11
    (0x6F, 0x45), // F12
    (0x72, 0x49), // Help / Insert
    (0x73, 0x4A), // Home
    (0x74, 0x4B), // Page Up
    (0x75, 0x4C), // Forward Delete
    (0x77, 0x4D), // End
    (0x79, 0x4E), // Page Down
    (0x7C, 0x4F), // Right Arrow
    (0x7B, 0x50), // Left Arrow
    (0x7D, 0x51), // Down Arrow
    (0x7E, 0x52), // Up Arrow
    (0x47, 0x53), // Keypad Clear / Num Lock
    (0x4B, 0x54), // Keypad /
    (0x43, 0x55), // Keypad *
    (0x4E, 0x56), // Keypad -
    (0x45, 0x57), // Keypad +
    (0x4C, 0x58), // Keypad Enter
    (0x53, 0x59), // Keypad 1
    (0x54, 0x5A), // Keypad 2
    (0x55, 0x5B), // Keypad 3
    (0x56, 0x5C), // Keypad 4
    (0x57, 0x5D), // Keypad 5
    (0x58, 0x5E), // Keypad 6
    (0x59, 0x5F), // Keypad 7
    (0x5B, 0x60), // Keypad 8
    (0x5C, 0x61), // Keypad 9
    (0x52, 0x62), // Keypad 0
    (0x41, 0x63), // Keypad .
    (0x0A, 0x64), // ISO section key (non-US \)
    (0x51, 0x67), // Keypad =
    (0x3B, 0xE0), // Left Control
    (0x38, 0xE1), // Left Shift
    (0x3A, 0xE2), // Left Option
    (0x37, 0xE3), // Left Command
    (0x3E, 0xE4), // Right Control
    (0x3C, 0xE5), // Right Shift
    (0x3D, 0xE6), // Right Option
    (0x36, 0xE7), // Right Command
];

/// The HID usage for a macOS virtual key code (`NSEvent.keyCode`), if it has one.
pub fn usage_for_mac_key(key_code: u16) -> Option<u16> {
    MAC.iter().find(|(mac, _)| *mac == key_code).map(|(_, usage)| *usage)
}

/// The macOS virtual key code for a HID usage, if the Mac has such a key.
pub fn mac_key_for_usage(usage: u16) -> Option<u16> {
    MAC.iter().find(|(_, hid)| *hid == usage).map(|(mac, _)| *mac)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn every_entry_maps_back_to_itself() {
        for &(mac, usage) in MAC {
            assert_eq!(usage_for_mac_key(mac), Some(usage), "mac key {mac:#x}");
            assert_eq!(mac_key_for_usage(usage), Some(mac), "usage {usage:#x}");
        }
        let macs: BTreeSet<u16> = MAC.iter().map(|entry| entry.0).collect();
        let usages: BTreeSet<u16> = MAC.iter().map(|entry| entry.1).collect();
        assert_eq!(macs.len(), MAC.len(), "a mac key code appears twice");
        assert_eq!(usages.len(), MAC.len(), "a usage appears twice");
    }

    #[test]
    fn the_keys_people_reach_for_first() {
        assert_eq!(usage_for_mac_key(0x00), Some(0x04)); // A
        assert_eq!(usage_for_mac_key(0x24), Some(0x28)); // Return
        assert_eq!(usage_for_mac_key(0x35), Some(0x29)); // Escape
        assert_eq!(usage_for_mac_key(0x31), Some(0x2C)); // Space
        assert_eq!(usage_for_mac_key(0x33), Some(0x2A)); // Backspace
        assert_eq!(usage_for_mac_key(0x7E), Some(0x52)); // Up
        assert_eq!(usage_for_mac_key(0x37), Some(0xE3)); // Command
        assert_eq!(usage_for_mac_key(0x7F), None);
        assert_eq!(mac_key_for_usage(0x65), None); // the PC "menu" key
    }
}
