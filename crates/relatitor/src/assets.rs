//! The app's asset source: fonts, icons and the Relate app icon embedded in the
//! binary, so the app looks the same on every platform and needs no files beside it.
//!
//! Paths are `fonts/<file>.ttf`, `icons/<name>.svg` and [`APP_ICON`]. GPUI reads
//! icons through this source when an `svg()` element names a path, and the app
//! icon when an `img()` names it.

use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};

use crate::icons::Icon;
use crate::typography::{FONT_DIR, FONT_FILES};

/// The Relate app icon, drawn in the title bar. It is the unchanged file from
/// `assets/brand/` (ADR-0044) and is drawn as an image, in its own colours: never
/// as a mask, which would recolour it.
pub const APP_ICON: &str = "brand/relate-app-icon.svg";

const APP_ICON_SVG: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/brand/relate-app-icon.svg"
));

/// Serves the embedded fonts, icons and app icon.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(icon) = Icon::from_path(path) {
            return Ok(Some(Cow::Borrowed(icon.svg())));
        }
        if path == APP_ICON {
            return Ok(Some(Cow::Borrowed(APP_ICON_SVG)));
        }
        let font = path.strip_prefix(FONT_DIR).and_then(|file| {
            FONT_FILES
                .iter()
                .find(|font| font.file == file)
                .map(|font| Cow::Borrowed(font.bytes))
        });
        Ok(font)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let icons = Icon::ALL.iter().map(|icon| icon.path());
        let fonts = FONT_FILES
            .iter()
            .map(|font| SharedString::from(format!("{FONT_DIR}{}", font.file)));
        Ok(icons
            .chain(fonts)
            .chain(std::iter::once(SharedString::new_static(APP_ICON)))
            .filter(|asset| asset.starts_with(path))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serves_icons_and_fonts() {
        let icon = Assets.load("icons/play.svg").unwrap().expect("play icon");
        assert_eq!(icon.as_ref(), Icon::Play.svg());
        let font = Assets
            .load("fonts/FiraCode-Regular.ttf")
            .unwrap()
            .expect("Fira Code");
        assert!(font.len() > 100_000);
    }

    #[test]
    fn serves_the_unchanged_app_icon() {
        let served = Assets.load(APP_ICON).unwrap().expect("the app icon");
        let on_disk = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../assets/brand/relate-app-icon.svg"),
        )
        .unwrap();
        assert_eq!(served.as_ref(), on_disk.as_slice());
        assert!(served.starts_with(b"<svg"));
    }

    #[test]
    fn unknown_paths_are_not_found() {
        for path in [
            "",
            "icons/",
            "icons/nope.svg",
            "fonts/",
            "fonts/Arial.ttf",
            "play.svg",
            "brand/",
            "brand/relate-logo-white.svg",
        ] {
            assert!(Assets.load(path).unwrap().is_none(), "{path:?}");
        }
    }

    #[test]
    fn lists_by_prefix() {
        assert_eq!(Assets.list("icons/").unwrap().len(), Icon::ALL.len());
        assert_eq!(Assets.list("fonts/").unwrap().len(), FONT_FILES.len());
        assert_eq!(Assets.list("brand/").unwrap(), [APP_ICON]);
        assert_eq!(
            Assets.list("").unwrap().len(),
            Icon::ALL.len() + FONT_FILES.len() + 1
        );
        for path in Assets.list("").unwrap() {
            assert!(Assets.load(&path).unwrap().is_some(), "{path} is listed");
        }
    }
}
