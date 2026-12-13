//! What this build is: the app's version and the commit it was built from
//! (issue #461).
//!
//! `build.rs` sets `RELATITOR_BUILD_COMMIT` for the compiler from the checkout,
//! with `build/commit.rs`. It is read with `option_env!`, so a build without it
//! still compiles and says `unknown`.

/// The app's version, from the core ([`relatitor_core::about::VERSION`]).
#[allow(dead_code, reason = "About reads the core's own constant")]
pub const VERSION: &str = relatitor_core::about::VERSION;

/// The commit this build was made from: seven lowercase hex characters, with
/// `-dirty` when a tracked file had changes, or `unknown` without git.
pub const COMMIT: &str = match option_env!("RELATITOR_BUILD_COMMIT") {
    Some(commit) => commit,
    None => "unknown",
};

#[cfg(test)]
#[path = "../build/commit.rs"]
mod commit;

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    /// Whether `commit` has the shape of a known commit: seven lowercase hex
    /// characters, then `-dirty` or nothing.
    fn is_short_commit(commit: &str) -> bool {
        let short = commit.strip_suffix("-dirty").unwrap_or(commit);
        short.len() == 7
            && short
                .chars()
                .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
    }

    #[test]
    fn the_commit_is_seven_hex_digits_or_unknown() {
        assert!(
            COMMIT == commit::UNKNOWN || is_short_commit(COMMIT),
            "{COMMIT:?}"
        );
        assert_eq!(VERSION, relatitor_core::about::VERSION);
    }

    #[test]
    fn the_commit_is_the_checkout_in_ci() {
        let Ok(sha) = std::env::var("GITHUB_SHA") else {
            println!("GITHUB_SHA is not set: not in CI, nothing to compare with");
            return;
        };
        let short = COMMIT.trim_end_matches("-dirty");
        assert!(is_short_commit(short), "{COMMIT:?}");
        assert!(
            sha.to_ascii_lowercase().starts_with(short),
            "the build says {COMMIT}, CI checked out {sha}"
        );
    }

    #[test]
    fn a_folder_without_a_repository_is_unknown() {
        // A new folder under the system's temporary folder; git may look no
        // higher than `root`, so a repository around it is not found.
        let root = std::env::temp_dir().join(format!(
            "relatitor-build-info-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let folder = root.join("source-archive");
        std::fs::create_dir_all(&folder).unwrap();
        let state = commit::read(&folder, Some(&root));
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(state.commit, commit::UNKNOWN);
        assert!(state.watch.is_empty());
    }

    #[test]
    fn a_repository_gives_its_head() {
        let state = commit::read(Path::new(env!("CARGO_MANIFEST_DIR")), None);
        if state.commit == commit::UNKNOWN {
            println!("no git repository here (a source archive?): nothing to check");
            return;
        }
        assert!(is_short_commit(&state.commit), "{:?}", state.commit);
        assert!(!state.watch.is_empty());
        for path in &state.watch {
            assert!(path.exists(), "{}", path.display());
        }
        assert!(
            state.watch.iter().any(|path| path.ends_with("HEAD")),
            "{:?}",
            state.watch
        );
    }
}
