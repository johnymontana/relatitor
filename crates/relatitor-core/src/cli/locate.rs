//! Finding the installed `relate` CLI on `PATH`.

use std::path::{Path, PathBuf};

/// The CLI's file name on this platform: `relate`, or `relate.exe` on Windows.
pub fn executable_name() -> String {
    format!("relate{}", std::env::consts::EXE_SUFFIX)
}

/// The first `relate` on the process's `PATH`, or `None` when there is none.
pub fn find_relate() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    find_relate_in(std::env::split_paths(&path))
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
}
