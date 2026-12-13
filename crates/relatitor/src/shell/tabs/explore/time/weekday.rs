//! The day the system says a week starts on (ADR-0026).
//!
//! On macOS it is the current calendar's `firstWeekday`, which follows
//! System Settings > General > Language & Region > First day of week. On
//! Windows and Linux the lens starts weeks on Monday until the owner decides
//! how to read the setting there; nothing is logged.
//!
//! The Time lens reads it once, when it first draws for a database, not on
//! every frame.

use relatitor_core::explore::time::Weekday;

/// The first day of the week in the system's settings.
#[cfg(target_os = "macos")]
pub fn system_first_weekday() -> Weekday {
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};

    let number: usize = objc2::rc::autoreleasepool(|_| {
        // SAFETY: NSCalendar is part of Foundation, always loaded in an AppKit
        // app. `currentCalendar` returns an autoreleased calendar, used only
        // inside this pool; `firstWeekday` returns an NSUInteger.
        unsafe {
            let calendar: *mut AnyObject = msg_send![class!(NSCalendar), currentCalendar];
            if calendar.is_null() {
                return 0;
            }
            msg_send![calendar, firstWeekday]
        }
    });
    i64::try_from(number)
        .ok()
        .and_then(Weekday::from_sunday_one)
        .unwrap_or(Weekday::Monday)
}

/// The first day of the week: Monday, until the owner decides how to read
/// the system's setting on this platform.
#[cfg(not(target_os = "macos"))]
pub fn system_first_weekday() -> Weekday {
    Weekday::Monday
}
