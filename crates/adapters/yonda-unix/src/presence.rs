//! Whether somebody is at this machine.

use yonda_host::away::Presence;

/// Where it cannot be told whether the screen is locked, it is taken not to be.
pub fn here() -> Presence {
    Presence::new(
        crate::connected::is_anybody(),
        crate::attach::is_streaming(),
        is_locked().unwrap_or(false),
    )
}

/// Whether the screen is locked or shows somebody else's session. `None` where that cannot be
/// told: on another system than macOS, so far, and without a session that has a screen, as
/// over SSH.
pub fn is_locked() -> Option<bool> {
    #[cfg(target_os = "macos")]
    return macos::is_locked();
    #[cfg(not(target_os = "macos"))]
    None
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
