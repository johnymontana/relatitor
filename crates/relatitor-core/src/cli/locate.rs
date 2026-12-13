//! Finding the installed `relate` CLI on `PATH`, then in the usual install
//! folders.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// The CLI's file name on this platform: `relate`, or `relate.exe` on Windows.
pub fn executable_name() -> String {
    format!("relate{}", std::env::consts::EXE_SUFFIX)
}

/// The first `relate` on the process's `PATH`, then in the usual install
/// folders ([`install_dirs`]), or `None` when there is none.
///
/// An app opened from Finder or the Dock gets the system's short `PATH`, which
/// does not hold the folder the Relate installer uses, so the install folders
/// are searched too. An unset `PATH` does not stop the search.
pub fn find_relate() -> Option<PathBuf> {
    find_relate_with(std::env::var_os("PATH").as_deref(), install_dirs())
}

/// The first `relate` in the entries of `path` (a `PATH` value), then in
/// `install`, searched in order.
pub fn find_relate_with(path: Option<&OsStr>, install: Vec<PathBuf>) -> Option<PathBuf> {
    let on_path: Vec<PathBuf> = path
        .map(|path| std::env::split_paths(path).collect())
        .unwrap_or_default();
    find_relate_in(on_path.into_iter().chain(install))
}

/// The usual install folders of the `relate` CLI on this machine, searched
/// after `PATH`; see [`install_dirs_for`]. The home folder is
/// [`std::env::home_dir`], and on Windows `LOCALAPPDATA` is read from the
/// environment.
pub fn install_dirs() -> Vec<PathBuf> {
    let local_app_data = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    install_dirs_for(
        cfg!(windows),
        std::env::home_dir().as_deref(),
        local_app_data.as_deref(),
    )
}

/// The usual install folders, in the order they are searched after `PATH`.
/// The list and its order are provisional (issue #460).
///
/// - macOS and Linux: `~/.local/bin` (where the Relate installer puts the
///   CLI), `~/.cargo/bin`, `/opt/homebrew/bin`, `/usr/local/bin`. The two
///   home folders are left out when `home` is missing, empty or not absolute.
/// - Windows: `%LOCALAPPDATA%\Programs\relate`, left out when
///   `local_app_data` is missing, empty or not absolute.
pub fn install_dirs_for(
    windows: bool,
    home: Option<&Path>,
    local_app_data: Option<&Path>,
) -> Vec<PathBuf> {
    fn usable(dir: Option<&Path>) -> Option<&Path> {
        dir.filter(|dir| !dir.as_os_str().is_empty() && dir.is_absolute())
    }
    if windows {
        return usable(local_app_data)
            .map(|dir| vec![dir.join("Programs").join("relate")])
            .unwrap_or_default();
    }
    let mut dirs = Vec::new();
    if let Some(home) = usable(home) {
        dirs.push(home.join(".local").join("bin"));
        dirs.push(home.join(".cargo").join("bin"));
    }
    dirs.push(PathBuf::from("/opt/homebrew/bin"));
    dirs.push(PathBuf::from("/usr/local/bin"));
    dirs
}

/// The first `relate` in `dirs`, searched in order. Empty entries are skipped,
/// and on Unix a file counts only when it is executable.
pub fn find_relate_in(dirs: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    let name = executable_name();
    dirs.into_iter()
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(|dir| dir.join(&name))
        .find(|candidate| is_executable(candidate))
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, b"stub").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        path
    }

    #[test]
    fn the_name_carries_the_platform_suffix() {
        let name = executable_name();
        assert!(name.starts_with("relate"));
        assert!(name.ends_with(std::env::consts::EXE_SUFFIX));
    }

    #[test]
    fn the_first_directory_holding_relate_wins() {
        let empty = tempfile::tempdir().unwrap();
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let found = place(first.path(), &executable_name());
        place(second.path(), &executable_name());
        let dirs = vec![
            PathBuf::new(),
            empty.path().to_path_buf(),
            first.path().to_path_buf(),
            second.path().to_path_buf(),
        ];
        assert_eq!(find_relate_in(dirs), Some(found));
    }

    #[test]
    fn nothing_is_found_in_directories_without_relate() {
        let dir = tempfile::tempdir().unwrap();
        place(dir.path(), "relate-other");
        // A directory with the CLI's name is not the CLI.
        std::fs::create_dir(dir.path().join(executable_name())).unwrap();
        assert_eq!(find_relate_in(vec![dir.path().to_path_buf()]), None);
        assert_eq!(find_relate_in(Vec::new()), None);
    }

    #[test]
    fn a_path_list_is_split_as_the_platform_does() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let found = place(b.path(), &executable_name());
        let joined = std::env::join_paths([a.path(), b.path()]).unwrap();
        assert_eq!(find_relate_in(std::env::split_paths(&joined)), Some(found));
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_is_not_executable_is_skipped() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(executable_name()), b"text").unwrap();
        assert_eq!(find_relate_in(vec![dir.path().to_path_buf()]), None);
    }

    #[test]
    fn the_path_wins_over_an_install_folder() {
        let on_path = tempfile::tempdir().unwrap();
        let installed = tempfile::tempdir().unwrap();
        let found = place(on_path.path(), &executable_name());
        place(installed.path(), &executable_name());
        let path = std::env::join_paths([on_path.path()]).unwrap();
        assert_eq!(
            find_relate_with(Some(&path), vec![installed.path().to_path_buf()]),
            Some(found)
        );
    }

    #[test]
    fn an_install_folder_is_searched_when_path_has_none() {
        let on_path = tempfile::tempdir().unwrap();
        let installed = tempfile::tempdir().unwrap();
        let found = place(installed.path(), &executable_name());
        let path = std::env::join_paths([on_path.path()]).unwrap();
        assert_eq!(
            find_relate_with(Some(&path), vec![installed.path().to_path_buf()]),
            Some(found)
        );
    }

    #[test]
    fn no_path_still_searches_the_install_folders() {
        let installed = tempfile::tempdir().unwrap();
        let found = place(installed.path(), &executable_name());
        assert_eq!(
            find_relate_with(None, vec![installed.path().to_path_buf()]),
            Some(found)
        );
    }

    #[test]
    fn with_no_cli_anywhere_nothing_is_found() {
        let on_path = tempfile::tempdir().unwrap();
        let installed = tempfile::tempdir().unwrap();
        let path = std::env::join_paths([on_path.path()]).unwrap();
        assert_eq!(
            find_relate_with(Some(&path), vec![installed.path().to_path_buf()]),
            None
        );
        assert_eq!(find_relate_with(None, Vec::new()), None);
    }

    #[test]
    fn install_dirs_follow_the_stated_order_on_unix() {
        let home = std::env::temp_dir().join("made-up-home");
        assert_eq!(
            install_dirs_for(false, Some(&home), None),
            vec![
                home.join(".local").join("bin"),
                home.join(".cargo").join("bin"),
                PathBuf::from("/opt/homebrew/bin"),
                PathBuf::from("/usr/local/bin"),
            ]
        );
    }

    #[test]
    fn install_dirs_on_windows_use_local_app_data() {
        let home = std::env::temp_dir().join("made-up-home");
        let local_app_data = std::env::temp_dir().join("made-up-local-app-data");
        assert_eq!(
            install_dirs_for(true, Some(&home), Some(&local_app_data)),
            vec![local_app_data.join("Programs").join("relate")]
        );
        assert!(install_dirs_for(true, Some(&home), None).is_empty());
        assert!(install_dirs_for(true, None, Some(Path::new(""))).is_empty());
        assert!(install_dirs_for(true, None, Some(Path::new("relative"))).is_empty());
    }

    #[test]
    fn a_missing_or_relative_home_adds_no_home_folders() {
        let system = vec![
            PathBuf::from("/opt/homebrew/bin"),
            PathBuf::from("/usr/local/bin"),
        ];
        assert_eq!(install_dirs_for(false, None, None), system);
        assert_eq!(install_dirs_for(false, Some(Path::new("")), None), system);
        assert_eq!(
            install_dirs_for(false, Some(Path::new("rel")), None),
            system
        );
    }

    #[test]
    fn each_install_folder_is_found() {
        // The two home folders, in a made-up home. `/opt/homebrew/bin` and
        // `/usr/local/bin` cannot be made in a test; the order test covers them.
        for parts in [[".local", "bin"], [".cargo", "bin"]] {
            let home = tempfile::tempdir().unwrap();
            let dir = home.path().join(parts[0]).join(parts[1]);
            std::fs::create_dir_all(&dir).unwrap();
            let found = place(&dir, &executable_name());
            let install = install_dirs_for(false, Some(home.path()), None);
            assert_eq!(find_relate_with(None, install), Some(found), "{parts:?}");
        }
    }

    #[test]
    fn install_dirs_does_not_panic() {
        // Reads the real environment, so nothing is decided on its result.
        let _ = install_dirs();
    }

    #[cfg(unix)]
    #[test]
    fn a_non_executable_file_in_an_install_folder_is_skipped() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".local").join("bin");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(executable_name()), b"text").unwrap();
        assert_eq!(find_relate_with(None, vec![dir]), None);
    }
}
