//! The device's time zone, read once at start (issue #278).
//!
//! Table cells and the inspector show a zoned date-time on this zone's clock
//! ([`relatitor_core::result::readable_datetime_in`]). When the zone cannot be
//! read or is not a name the rules know, values are shown as stored and one
//! warning is logged. Tests and the gallery never call [`init`], so they see no
//! zone and draw the same text on every machine.

use gpui::{App, Global};
use relatitor_core::result::{self as result, Tz};

/// The device's zone, or `None` when it could not be read.
pub struct DeviceZone(pub Option<Tz>);

impl Global for DeviceZone {}

/// Reads the device's zone. Called once, before the first window opens.
pub fn init(cx: &mut App) {
    let zone = match iana_time_zone::get_timezone() {
        Ok(name) => {
            let zone = result::parse_zone(&name);
            if zone.is_none() {
                crate::log_file::notice("The device's time zone is unknown. Times show as stored.");
            }
            zone
        }
        Err(_) => {
            crate::log_file::notice("Could not read the device's time zone. Times show as stored.");
            None
        }
    };
    cx.set_global(DeviceZone(zone));
}

/// The zone to show zoned date-times in: `None` when [`init`] has not run or
/// could not read one.
pub fn zone(cx: &App) -> Option<Tz> {
    cx.try_global::<DeviceZone>().and_then(|z| z.0)
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;

    use super::*;

    #[gpui::test]
    fn without_init_there_is_no_zone(cx: &mut TestAppContext) {
        cx.update(|cx| {
            assert_eq!(zone(cx), None);
            cx.set_global(DeviceZone(Some(Tz::Asia__Tokyo)));
            assert_eq!(zone(cx), Some(Tz::Asia__Tokyo));
            cx.set_global(DeviceZone(None));
            assert_eq!(zone(cx), None);
        });
    }
}
