//! The scale bar reads the system's measurement preference when the map
//! opens (#393). Keep metric units if the preference is unavailable.

use relatitor_core::basemap::scale::ScaleUnits;

#[cfg(target_os = "macos")]
pub(super) fn system_scale_units() -> ScaleUnits {
    use objc2_foundation::{NSLocale, NSLocaleMeasurementSystem, NSString};

    // usesMetricSystem is also true for the UK setting, which uses miles
    // for map distances. Read the named system to distinguish it.
    // SAFETY: Foundation exports this immutable key for the process lifetime.
    let key = unsafe { NSLocaleMeasurementSystem };
    let system = NSLocale::currentLocale()
        .objectForKey(key)
        .and_then(|value| value.downcast::<NSString>().ok())
        .map(|name| name.to_string());
    match system.as_deref() {
        Some("U.S." | "U.K.") => ScaleUnits::Imperial,
        _ => ScaleUnits::Metric,
    }
}

#[cfg(target_os = "windows")]
pub(super) fn system_scale_units() -> ScaleUnits {
    use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_IMEASURE};
    use windows::core::PCWSTR;

    let mut value = [0; 2];
    // SAFETY: a null locale selects the user's settings including overrides.
    // LOCALE_IMEASURE returns a single digit and its terminating NUL.
    let written = unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_IMEASURE, Some(&mut value)) };
    if written == 2 && value[0] == u16::from(b'1') {
        ScaleUnits::Imperial
    } else {
        ScaleUnits::Metric
    }
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub(super) fn system_scale_units() -> ScaleUnits {
    // _NL_MEASUREMENT_MEASUREMENT in glibc's langinfo.h, item 0 in this category.
    const MEASUREMENT: libc::nl_item = libc::LC_MEASUREMENT << 16;
    // SAFETY: use the environment's LC_MEASUREMENT in a private locale.
    // Copy the measurement byte (1 metric, 2 US) before freeing the locale.
    unsafe {
        let locale = libc::newlocale(
            libc::LC_MEASUREMENT_MASK,
            c"".as_ptr(),
            std::ptr::null_mut(),
        );
        if locale.is_null() {
            return ScaleUnits::Metric;
        }
        let measurement = libc::nl_langinfo_l(MEASUREMENT, locale).as_ref().copied();
        libc::freelocale(locale);
        if measurement == Some(2) {
            ScaleUnits::Imperial
        } else {
            ScaleUnits::Metric
        }
    }
}

#[cfg(not(any(
    target_os = "macos",
    target_os = "windows",
    all(target_os = "linux", target_env = "gnu")
)))]
pub(super) fn system_scale_units() -> ScaleUnits {
    ScaleUnits::Metric
}
