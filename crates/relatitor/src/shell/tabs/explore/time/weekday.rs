//! The system's first day of the week (ADR-0026, #412). The heatmap and
//! both date pickers use the same day. If the setting is unavailable or
//! invalid, weeks start on Monday.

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

/// Windows numbers the days from Monday (0) to Sunday (6).
#[cfg(any(target_os = "windows", test))]
fn windows_weekday(number: u32) -> Weekday {
    Weekday::ALL
        .get(number as usize)
        .copied()
        .unwrap_or(Weekday::Monday)
}

#[cfg(target_os = "windows")]
pub fn system_first_weekday() -> Weekday {
    use windows::Win32::Globalization::{
        GetLocaleInfoEx, LOCALE_IFIRSTDAYOFWEEK, LOCALE_RETURN_NUMBER,
    };
    use windows::core::PCWSTR;

    let mut number = 0u32;
    // SAFETY: a null name selects the user's locale, including overrides.
    // LOCALE_RETURN_NUMBER writes one DWORD, with the buffer size in WCHARs.
    let written = unsafe {
        GetLocaleInfoEx(
            PCWSTR::null(),
            LOCALE_IFIRSTDAYOFWEEK | LOCALE_RETURN_NUMBER,
            Some(std::slice::from_raw_parts_mut(
                (&raw mut number).cast::<u16>(),
                2,
            )),
        )
    };
    if written == 2 {
        windows_weekday(number)
    } else {
        Weekday::Monday
    }
}

/// glibc stores WEEK_1STDAY in the unsigned int member of a union,
/// but nl_langinfo_l returns the pointer member. On 64-bit systems the
/// other four bytes can vary between reads of the same locale. Use the
/// first four bytes in memory on both little- and big-endian machines.
#[cfg(any(all(target_os = "linux", target_env = "gnu"), test))]
fn linux_week_origin(raw: usize) -> u32 {
    let [a, b, c, d, ..] = raw.to_ne_bytes();
    u32::from_ne_bytes([a, b, c, d])
}

/// glibc's first_weekday is one-based relative to the locale's week origin
/// (locale(5)). Most locales use Sunday, but Monday is also defined.
#[cfg(any(all(target_os = "linux", target_env = "gnu"), test))]
fn linux_weekday(origin: u32, first: u8) -> Weekday {
    match origin {
        19971130 => Weekday::from_sunday_one(i64::from(first)),
        19971201 if (1..=7).contains(&first) => Some(Weekday::ALL[usize::from(first - 1)]),
        _ => None,
    }
    .unwrap_or(Weekday::Monday)
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub fn system_first_weekday() -> Weekday {
    // glibc <langinfo.h> LC_TIME item indices, not exported by the libc crate.
    const WEEK_1STDAY: libc::nl_item = (libc::LC_TIME << 16) | 102;
    const FIRST_WEEKDAY: libc::nl_item = (libc::LC_TIME << 16) | 104;

    // SAFETY: the empty locale name asks for LC_TIME from the environment
    // without changing the process locale. glibc returns the word item in
    // the pointer value itself, and the byte item by address. Copy the byte
    // before freeing this private locale.
    unsafe {
        let locale = libc::newlocale(libc::LC_TIME_MASK, c"".as_ptr(), std::ptr::null_mut());
        if locale.is_null() {
            return Weekday::Monday;
        }
        let origin = linux_week_origin(libc::nl_langinfo_l(WEEK_1STDAY, locale) as usize);
        let first = libc::nl_langinfo_l(FIRST_WEEKDAY, locale)
            .cast::<u8>()
            .as_ref()
            .copied();
        libc::freelocale(locale);
        linux_weekday(origin, first.unwrap_or_default())
    }
}

#[cfg(not(any(
    target_os = "macos",
    target_os = "windows",
    all(target_os = "linux", target_env = "gnu")
)))]
pub fn system_first_weekday() -> Weekday {
    Weekday::Monday
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_counts_from_monday_at_zero() {
        for (i, day) in Weekday::ALL.into_iter().enumerate() {
            assert_eq!(windows_weekday(i as u32), day);
        }
        assert_eq!(windows_weekday(7), Weekday::Monday);
        assert_eq!(windows_weekday(u32::MAX), Weekday::Monday);
    }

    #[test]
    fn linux_week_start_ignores_padding_in_the_locale_word() {
        for padding in [0, 1, 255] {
            let mut bytes = [padding; size_of::<usize>()];
            bytes[..4].copy_from_slice(&19971130_u32.to_ne_bytes());
            let origin = linux_week_origin(usize::from_ne_bytes(bytes));
            assert_eq!(linux_weekday(origin, 1), Weekday::Sunday);
        }
    }

    #[test]
    fn linux_counts_from_the_locale_origin_at_one() {
        for (i, day) in Weekday::ALL.into_iter().enumerate() {
            assert_eq!(linux_weekday(19971201, i as u8 + 1), day);
            assert_eq!(linux_weekday(19971130, (i as u8 + 1) % 7 + 1), day);
        }
        for origin in [19971130, 19971201] {
            assert_eq!(linux_weekday(origin, 0), Weekday::Monday);
            assert_eq!(linux_weekday(origin, 8), Weekday::Monday);
        }
        assert_eq!(linux_weekday(0, 1), Weekday::Monday);
    }
}
