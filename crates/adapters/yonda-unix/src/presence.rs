//! Whether somebody is at this machine.

use yonda_host::away::Presence;

/// Whether the screen is locked cannot be told on another system than macOS, so far, nor
/// without a session that has one, as over SSH. It is then taken not to be.
pub fn here() -> Presence {
    #[cfg(target_os = "macos")]
    let is_locked = macos::is_locked().unwrap_or(false);
    #[cfg(not(target_os = "macos"))]
    let is_locked = false;
    Presence::new(crate::connected::is_anybody(), crate::attach::is_streaming(), is_locked)
}

#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::{CStr, c_char, c_void};

    type Reference = *const c_void;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGSessionCopyCurrentDictionary() -> Reference;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFStringCreateWithCString(allocator: Reference, text: *const c_char, encoding: u32) -> Reference;
        fn CFDictionaryGetValue(dictionary: Reference, key: Reference) -> Reference;
        fn CFGetTypeID(value: Reference) -> usize;
        fn CFBooleanGetTypeID() -> usize;
        fn CFBooleanGetValue(value: Reference) -> u8;
        fn CFRelease(value: Reference);
    }

    /// Whether the screen is locked or shows somebody else's session. `None` without a session.
    pub fn is_locked() -> Option<bool> {
        // SAFETY: returns a dictionary that is released below, or null.
        let session = unsafe { CGSessionCopyCurrentDictionary() };
        if session.is_null() {
            return None;
        }
        let locked = truth(session, c"CGSSessionScreenIsLocked") == Some(true);
        let on_screen = truth(session, c"kCGSSessionOnConsoleKey") != Some(false);
        // SAFETY: owned by this function, and nothing taken out of it is used after this.
        unsafe { CFRelease(session) };
        Some(locked || !on_screen)
    }

    fn truth(dictionary: Reference, key: &CStr) -> Option<bool> {
        const UTF8: u32 = 0x0800_0100;
        // SAFETY: `key` is NUL-terminated and copied. The string is released here; the value
        // belongs to the dictionary, which outlives this call, and is read as a boolean only
        // if it is one.
        unsafe {
            let name = CFStringCreateWithCString(std::ptr::null(), key.as_ptr(), UTF8);
            if name.is_null() {
                return None;
            }
            let value = CFDictionaryGetValue(dictionary, name);
            CFRelease(name);
            (!value.is_null() && CFGetTypeID(value) == CFBooleanGetTypeID()).then(|| CFBooleanGetValue(value) != 0)
        }
    }
}
