//! Whether somebody is at this machine.

use yonda_host::away::Presence;

/// `None` where there is no telling: another system than macOS, so far.
pub fn here() -> Option<Presence> {
    let elsewhere = std::env::var_os("SSH_CONNECTION").is_some();
    #[cfg(target_os = "macos")]
    {
        let idle = macos::idle();
        match macos::is_locked() {
            Some(locked) => Some(Presence::new(locked, elsewhere, idle)),
            // No session with a screen, as over SSH.
            None => elsewhere.then(|| Presence::new(false, true, idle)),
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        elsewhere.then(|| Presence::new(false, true, std::time::Duration::ZERO))
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::{CStr, c_char, c_void};
    use std::time::Duration;

    type Reference = *const c_void;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceSecondsSinceLastEventType(state: i32, event: u32) -> f64;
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

    /// Since the last input to this login session. What somebody does here from another Mac
    /// counts: they see the screen.
    pub fn idle() -> Duration {
        const COMBINED_SESSION: i32 = 0;
        const ANY_INPUT: u32 = !0;
        // SAFETY: takes two numbers and returns one.
        let seconds = unsafe { CGEventSourceSecondsSinceLastEventType(COMBINED_SESSION, ANY_INPUT) };
        Duration::try_from_secs_f64(seconds).unwrap_or_default()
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
