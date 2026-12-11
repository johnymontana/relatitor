//! The app's asset source: fonts and icons embedded in the binary, so the app looks
//! the same on every platform and needs no files beside it.
//!
//! Paths are `fonts/<file>.ttf` and `icons/<name>.svg`. GPUI reads icons through
//! this source when an `svg()` element names a path.

use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};

use crate::icons::Icon;
use crate::typography::{FONT_DIR, FONT_FILES};

/// Serves the embedded fonts and icons.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(icon) = Icon::from_path(path) {
            return Ok(Some(Cow::Borrowed(icon.svg())));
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
    fn unknown_paths_are_not_found() {
        for path in [
            "",
            "icons/",
            "icons/nope.svg",
            "fonts/",
            "fonts/Arial.ttf",
            "play.svg",
        ] {
            assert!(Assets.load(path).unwrap().is_none(), "{path:?}");
        }
    }

    #[test]
    fn lists_by_prefix() {
        assert_eq!(Assets.list("icons/").unwrap().len(), Icon::ALL.len());
        assert_eq!(Assets.list("fonts/").unwrap().len(), FONT_FILES.len());
        assert_eq!(
            Assets.list("").unwrap().len(),
            Icon::ALL.len() + FONT_FILES.len()
        );
        for path in Assets.list("").unwrap() {
            assert!(Assets.load(&path).unwrap().is_some(), "{path} is listed");
        }
    }
}
