//! The About section, at the end of the settings page (issue #38): the app's
//! version, the embedded engine's version, the NVL version, the commit the build
//! was made from (issue #461), and the credits.
//!
//! The app menu's "About Relatitor" runs [`ShowAbout`], which shows the settings
//! page. The versions and credits are data from the core
//! ([`relatitor_core::about`]); the NVL version is read from `web/package.json` by
//! `build.rs`, and the commit from git by `build.rs` ([`crate::build_info`]).

use gpui::{actions, div, prelude::*, px};
use relatitor_core::about::{APP_NAME, CREDITS, VERSION, engine_version};

use super::registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError};
use crate::typography::HEADING;
use crate::ui::key_value::KeyValueRow;
use crate::ui::section_caption::SectionCaption;

/// The NVL version the graph surface bundle is built from, as pinned in
/// `web/package.json`.
pub const NVL_VERSION: &str = env!("RELATITOR_NVL_VERSION");

actions!(
    app,
    [
        /// Show the About section, at the end of the settings page.
        ShowAbout
    ]
);

/// The version rows: what, and its version.
fn versions() -> [(&'static str, &'static str); 4] {
    [
        (APP_NAME, VERSION),
        ("Relate engine", engine_version()),
        ("NVL", NVL_VERSION),
        ("Build", crate::build_info::COMMIT),
    ]
}

/// The About section: the versions, then the credits, each credit's licence in
/// the muted line under it.
pub fn section() -> impl IntoElement + use<> {
    let versions = versions()
        .into_iter()
        .map(|(what, version)| KeyValueRow::new(what, version).mono());
    let credits = CREDITS
        .iter()
        .map(|credit| KeyValueRow::new(credit.name, credit.what).note(credit.licence));
    div()
        .id("about")
        .flex()
        .flex_col()
        .gap(px(8.))
        .pt(px(16.))
        .child(HEADING.text("About"))
        .child(
            div()
                .flex()
                .flex_col()
                .child(SectionCaption::new("Versions"))
                .children(versions),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .child(SectionCaption::new("Credits"))
                .children(credits),
        )
}

/// The About action. It changes only the app's view (`docs/design/cli-map.md`).
pub fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    r.register(ActionEntry::new::<ShowAbout>(
        "app.about",
        "About Relatitor",
        ActionScope::Always,
        MapsTo::AppOnly,
    ))
}

#[cfg(test)]
mod tests {
    use gpui::Action as _;

    use super::*;

    #[test]
    fn the_nvl_version_is_the_one_package_json_pins() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/web/package.json");
        let text = std::fs::read_to_string(path).expect("web/package.json");
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        for package in ["@neo4j-nvl/base", "@neo4j-nvl/interaction-handlers"] {
            assert_eq!(
                json["dependencies"][package].as_str(),
                Some(NVL_VERSION),
                "{package}"
            );
        }
    }

    #[test]
    fn the_versions_name_the_app_the_engine_and_nvl() {
        let versions = versions();
        assert_eq!(versions[0], ("Relatitor", VERSION));
        assert_eq!(
            versions[1],
            ("Relate engine", relatitor_core::engine::ENGINE_VERSION)
        );
        assert_eq!(versions[2], ("NVL", NVL_VERSION));
        assert!(versions.iter().all(|(_, version)| !version.is_empty()));
    }

    #[test]
    fn about_is_registered_as_an_app_only_action() {
        let mut registry = ActionRegistry::new();
        register_actions(&mut registry).unwrap();
        let entry = registry.get("app.about").unwrap();
        assert_eq!(entry.title, "About Relatitor");
        assert_eq!(entry.scope, ActionScope::Always);
        assert_eq!(entry.maps_to, MapsTo::AppOnly);
        assert_eq!(entry.action().name(), ShowAbout.name());
        assert!(entry.shortcuts.is_empty());
    }

    #[test]
    fn the_last_version_row_is_the_build_commit() {
        let versions = versions();
        assert_eq!(versions.last(), Some(&("Build", crate::build_info::COMMIT)));
        assert!(!crate::build_info::COMMIT.is_empty());
    }
}
