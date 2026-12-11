//! The application's name and version.

/// The product name, used as the window title.
pub const APP_NAME: &str = "Relatitor";

/// The version of this build, from the workspace manifest.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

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
}
