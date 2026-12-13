//! The application's name and version, the engine version, and the credits the
//! About section lists (issue #38).

/// The product name, used as the window title.
pub const APP_NAME: &str = "Relatitor";

/// The version of this build, from the workspace manifest.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The version of the Relate engine embedded in this build (ADR-0005, ADR-0045).
pub fn engine_version() -> &'static str {
    crate::engine::ENGINE_VERSION
}

/// Work by others that the app ships or draws, as the About section credits it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Credit {
    /// What it is called.
    pub name: &'static str,
    /// What it is and what the app uses it for.
    pub what: &'static str,
    /// Its licence or the terms of its use.
    pub licence: &'static str,
}

/// The credits, in the order the About section lists them.
pub const CREDITS: [Credit; 4] = [
    Credit {
        name: "Natural Earth",
        what: "Made with Natural Earth. Map data: the 2-degree land mask and the basemap tiers",
        licence: "Public domain",
    },
    Credit {
        name: "NVL",
        what: "Neo4j Visualization Library, which draws the graph surface",
        licence: "Used with Neo4j's permission",
    },
    Credit {
        name: "Fira Code",
        what: "The mono typeface",
        licence: "SIL OFL 1.1",
    },
    Credit {
        name: "Public Sans",
        what: "The interface typeface",
        licence: "SIL OFL 1.1",
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_is_relatitor() {
        assert_eq!(APP_NAME, "Relatitor");
    }

    #[test]
    fn version_is_semver_shaped() {
        let parts: Vec<&str> = VERSION.split('.').collect();
        assert_eq!(
            parts.len(),
            3,
            "version {VERSION:?} should have three parts"
        );
        assert!(parts.iter().all(|p| p.parse::<u64>().is_ok()));
    }

    #[test]
    fn engine_version_is_the_embedded_engine() {
        assert_eq!(engine_version(), crate::engine::ENGINE_VERSION);
        assert!(!engine_version().is_empty());
    }

    #[test]
    fn the_four_credits_are_listed() {
        let names: Vec<&str> = CREDITS.iter().map(|c| c.name).collect();
        assert_eq!(names, ["Natural Earth", "NVL", "Fira Code", "Public Sans"]);
    }

    #[test]
    fn no_credit_has_an_empty_field() {
        for credit in CREDITS {
            assert!(!credit.name.trim().is_empty(), "{credit:?}");
            assert!(!credit.what.trim().is_empty(), "{credit:?}");
            assert!(!credit.licence.trim().is_empty(), "{credit:?}");
        }
    }

    #[test]
    fn natural_earth_is_credited_as_public_domain() {
        // ADR-0021: the app credits the basemap with "Made with Natural Earth".
        let credit = CREDITS.iter().find(|c| c.name == "Natural Earth").unwrap();
        assert!(credit.what.starts_with("Made with Natural Earth"));
        assert!(credit.what.contains("basemap"));
        assert_eq!(credit.licence, "Public domain");
    }

    #[test]
    fn the_fonts_are_under_the_ofl() {
        for name in ["Fira Code", "Public Sans"] {
            let credit = CREDITS.iter().find(|c| c.name == name).unwrap();
            assert_eq!(credit.licence, "SIL OFL 1.1");
        }
    }
}
