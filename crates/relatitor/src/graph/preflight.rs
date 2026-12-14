//! Whether the graph self-test can run at all, decided before its stages start
//! (issue #122).
//!
//! The self-test needs a window that is drawn and that is the key window: with the
//! screen locked, or the session not on the console, no window is drawn and the run
//! would only time out; with another app keeping the keyboard, posted keys never
//! reach the window. The self-test asks [`session`] before it opens its window, then
//! activates the app and waits briefly for the window to become key, and [`verdict`]
//! turns both answers into run or stop. During the run [`recovery`] decides when to
//! take the key window back, at most [`TAKE_BACKS`] times.
//!
//! [`verdict`] is plain logic and is tested on every platform; [`session`] reads the
//! macOS login session and returns [`Session::Unknown`] elsewhere.

/// The login session the app runs in, as far as drawing a window goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Session {
    /// On the console with the screen unlocked: windows are drawn.
    Unlocked,
    /// The screen is locked: no window is drawn.
    Locked,
    /// Not the console session (fast user switching, a remote login) or no GUI
    /// session at all: no window is drawn.
    NotOnConsole,
    /// The session could not be read. The run goes on; its watchdog still ends it.
    Unknown,
}

impl Session {
    /// The word printed in the self-test's `preflight` line.
    pub fn name(self) -> &'static str {
        match self {
            Self::Unlocked => "unlocked",
            Self::Locked => "locked",
            Self::NotOnConsole => "not-on-console",
            Self::Unknown => "unknown",
        }
    }
}

/// Whether the self-test runs, or stops at once with an exit code and its reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Run,
    Stop { code: i32, reason: &'static str },
}

/// Exit code: the screen is locked or the session is not on the console.
pub const LOCKED: i32 = 12;
/// Exit code: the window could not become the key window after activating the app.
pub const NOT_KEY: i32 = 13;

/// How many times a run takes the key window back.
pub const TAKE_BACKS: u32 = 3;

/// GPUI delivers activation changes asynchronously. By the time it reports a
/// deactivation the self-test window may already be key again (#454).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recovery {
    AlreadyKey,
    TakeBack,
    Stop,
}

/// Another window in this app can divert posted keys just as another app can.
/// Count either loss, but only when AppKit still reports the window is not key.
pub fn recovery(is_key: bool, taken_back: u32) -> Recovery {
    if is_key {
        Recovery::AlreadyKey
    } else if taken_back < TAKE_BACKS {
        Recovery::TakeBack
    } else {
        Recovery::Stop
    }
}

/// Decides whether the self-test can run. `key_after_activation` is whether the
/// window became the key window after the app was activated, or `None` before the
/// window exists.
pub fn verdict(session: Session, key_after_activation: Option<bool>) -> Verdict {
    match (session, key_after_activation) {
        (Session::Locked, _) => Verdict::Stop {
            code: LOCKED,
            reason: "the screen is locked, so no window is drawn; unlock it and run again",
        },
        (Session::NotOnConsole, _) => Verdict::Stop {
            code: LOCKED,
            reason: "the session is not on the console (another user is active, or this is a remote login), so no window is drawn",
        },
        (_, Some(false)) => Verdict::Stop {
            code: NOT_KEY,
            reason: "the self-test window could not become the key window after activating the app",
        },
        _ => Verdict::Run,
    }
}

/// Reads the login session from CoreGraphics (`CGSessionCopyCurrentDictionary`).
#[cfg(target_os = "macos")]
pub fn session() -> Session {
    use objc2::msg_send;
    use objc2::runtime::{AnyObject, Bool};
    use std::ffi::c_void;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGSessionCopyCurrentDictionary() -> *const c_void;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(cf: *const c_void);
    }

    /// The boolean under `key`, or `None` when the key is absent.
    ///
    /// SAFETY: `dict` must be a live NSDictionary.
    unsafe fn flag(dict: *mut AnyObject, key: &std::ffi::CStr) -> Option<bool> {
        // SAFETY: `stringWithUTF8String:` copies the NUL-terminated UTF-8 it is given
        // and returns an autoreleased NSString, or nil; `objectForKey:` exists on
        // NSDictionary; the session values are CFBooleans, bridged to NSNumber, which
        // answers `boolValue`. Null results are checked.
        unsafe {
            let name: *mut AnyObject =
                msg_send![objc2::class!(NSString), stringWithUTF8String: key.as_ptr()];
            if name.is_null() {
                return None;
            }
            let value: *mut AnyObject = msg_send![dict, objectForKey: name];
            if value.is_null() {
                return None;
            }
            let on: Bool = msg_send![value, boolValue];
            Some(on.as_bool())
        }
    }

    // SAFETY: the function takes no arguments and returns a dictionary the caller
    // owns, or null when the process is not in a GUI session. CFDictionary is
    // toll-free bridged to NSDictionary, so `flag` may message it. It is released
    // once read.
    unsafe {
        let dict = CGSessionCopyCurrentDictionary();
        if dict.is_null() {
            return Session::NotOnConsole;
        }
        let object = dict as *mut AnyObject;
        let locked = flag(object, c"CGSSessionScreenIsLocked");
        let on_console = flag(object, c"kCGSSessionOnConsoleKey");
        CFRelease(dict);
        match (locked, on_console) {
            (Some(true), _) => Session::Locked,
            (_, Some(false)) => Session::NotOnConsole,
            (_, Some(true)) => Session::Unlocked,
            _ => Session::Unknown,
        }
    }
}

/// Report both the frontmost process and this process's actual key window.
/// Class and window number identify a panel without logging any window titles.
#[cfg(target_os = "macos")]
pub fn key_window_report() -> String {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;

    let front = match frontmost_app() {
        Some((_, true)) => "this app".to_owned(),
        Some((name, false)) => name,
        None => "none".to_owned(),
    };
    // SAFETY: on the main thread the shared NSApplication is live. Its keyWindow
    // is nil or a live NSWindow, whose windowNumber is an NSInteger.
    let key = unsafe {
        let app: *mut AnyObject = msg_send![objc2::class!(NSApplication), sharedApplication];
        let window: *mut AnyObject = msg_send![app, keyWindow];
        if let Some(window) = window.as_ref() {
            let number: isize = msg_send![window, windowNumber];
            let class = window.class().name().to_string_lossy();
            format!("{class}#{number}")
        } else {
            "none".to_owned()
        }
    };
    format!("front app: {front}, this app's key window: {key}")
}

/// The app AppKit has in front: its bundle identifier (or its process id when it has
/// none), and whether it is this process. `None` when no app is in front.
#[cfg(target_os = "macos")]
fn frontmost_app() -> Option<(String, bool)> {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;

    // SAFETY: NSWorkspace's shared instance always exists; `frontmostApplication`,
    // `processIdentifier` and `bundleIdentifier` exist on NSWorkspace and
    // NSRunningApplication; `UTF8String` returns a NUL-terminated string the
    // NSString owns, copied at once. Null results are checked.
    unsafe {
        let workspace: *mut AnyObject = msg_send![objc2::class!(NSWorkspace), sharedWorkspace];
        let app: *mut AnyObject = msg_send![workspace, frontmostApplication];
        if app.is_null() {
            return None;
        }
        let pid: i32 = msg_send![app, processIdentifier];
        let ours = u32::try_from(pid).is_ok_and(|pid| pid == std::process::id());
        let id: *mut AnyObject = msg_send![app, bundleIdentifier];
        let text: *const std::ffi::c_char = if id.is_null() {
            std::ptr::null()
        } else {
            msg_send![id, UTF8String]
        };
        let name = if text.is_null() {
            format!("pid {pid}")
        } else {
            std::ffi::CStr::from_ptr(text)
                .to_string_lossy()
                .into_owned()
        };
        Some((name, ours))
    }
}

/// Off macOS the self-test does not run; the session is not read.
#[cfg(not(target_os = "macos"))]
pub fn session() -> Session {
    Session::Unknown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_verdict_follows_the_session_then_the_key_window() {
        let stop = |v: Verdict| match v {
            Verdict::Stop { code, .. } => Some(code),
            Verdict::Run => None,
        };
        let cases = [
            (Session::Unlocked, None, None),
            (Session::Unlocked, Some(true), None),
            (Session::Unlocked, Some(false), Some(NOT_KEY)),
            (Session::Unknown, None, None),
            (Session::Unknown, Some(true), None),
            (Session::Unknown, Some(false), Some(NOT_KEY)),
            (Session::Locked, None, Some(LOCKED)),
            (Session::Locked, Some(true), Some(LOCKED)),
            (Session::Locked, Some(false), Some(LOCKED)),
            (Session::NotOnConsole, None, Some(LOCKED)),
            (Session::NotOnConsole, Some(false), Some(LOCKED)),
        ];
        for (session, key, want) in cases {
            assert_eq!(stop(verdict(session, key)), want, "{session:?} key={key:?}");
        }
    }

    #[test]
    fn only_a_current_key_loss_needs_a_take_back() {
        for taken_back in 0..TAKE_BACKS {
            assert_eq!(recovery(true, taken_back), Recovery::AlreadyKey);
            assert_eq!(recovery(false, taken_back), Recovery::TakeBack);
        }
        assert_eq!(recovery(true, TAKE_BACKS), Recovery::AlreadyKey);
        assert_eq!(recovery(false, TAKE_BACKS), Recovery::Stop);
    }

    #[test]
    fn every_stop_names_its_cause() {
        for session in [Session::Locked, Session::NotOnConsole] {
            let Verdict::Stop { reason, .. } = verdict(session, None) else {
                panic!("{session:?} must stop");
            };
            assert!(reason.contains("no window is drawn"), "{reason}");
        }
        let Verdict::Stop { reason, .. } = verdict(Session::Unlocked, Some(false)) else {
            panic!("a window that is not key must stop");
        };
        assert!(reason.contains("key window"), "{reason}");
    }

    #[test]
    fn the_session_reads_without_failing() {
        // On macOS this reads the real session; elsewhere it is always unknown.
        let session = session();
        if cfg!(not(target_os = "macos")) {
            assert_eq!(session, Session::Unknown);
        }
        assert!(!session.name().is_empty());
    }
}
