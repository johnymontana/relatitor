//! Translate WebView file drags into graph hover and shell drop events.

/// The native slot can show a file hover. Both hosts deliver drops,
/// including empty ones so a lost pasteboard still ends the hover.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum FileDrag {
    Hover(bool),
    Drop(Vec<std::path::PathBuf>),
}

impl FileDrag {
    /// A drop always clears hover, even if the pasteboard lost its paths.
    pub(super) fn apply(self, hover: &mut bool) -> Option<DroppedPaths> {
        match self {
            Self::Hover(active) => {
                *hover = active;
                None
            }
            Self::Drop(paths) => {
                *hover = false;
                dropped(paths)
            }
        }
    }
}

/// Files or folders dropped on the web view, in the order the system gave them. The
/// native drop handler takes them before WebKit can navigate to one, so the owner can
/// open them as it opens a drop on the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DroppedPaths(pub Vec<std::path::PathBuf>);

/// What a drop on the web view becomes: nothing when it carried no paths, as a drag
/// of text does.
fn dropped(paths: Vec<std::path::PathBuf>) -> Option<DroppedPaths> {
    (!paths.is_empty()).then_some(DroppedPaths(paths))
}

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
pub(super) fn file_drag(event: wry::DragDropEvent, track_hover: bool) -> Option<FileDrag> {
    use wry::DragDropEvent::{Drop, Enter, Leave};
    match event {
        Drop { paths, .. } => Some(FileDrag::Drop(paths)),
        Enter { paths, .. } if track_hover => Some(FileDrag::Hover(!paths.is_empty())),
        Leave if track_hover => Some(FileDrag::Hover(false)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    use std::path::PathBuf;
    #[test]
    fn a_file_drop_finishes_the_hover_even_without_paths() {
        let mut hover = false;
        for paths in [vec!["basic.rl".into()], Vec::new()] {
            assert_eq!(FileDrag::Hover(true).apply(&mut hover), None);
            assert!(hover);
            let expected = dropped(paths.clone());
            assert_eq!(FileDrag::Drop(paths).apply(&mut hover), expected);
            assert!(!hover);
        }
    }

    #[test]
    fn a_drop_with_no_paths_is_nothing() {
        assert_eq!(dropped(Vec::new()), None);
    }

    #[test]
    fn a_drop_keeps_its_paths_in_order() {
        let paths = vec![
            std::path::PathBuf::from("/data/b.rl"),
            std::path::PathBuf::from("/data/a"),
            std::path::PathBuf::from("/data/photo.png"),
        ];
        assert_eq!(dropped(paths.clone()), Some(DroppedPaths(paths)));
    }

    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    #[test]
    fn native_hover_and_drop_only_hosts_translate_the_same_file_drag() {
        use wry::DragDropEvent::{Drop, Enter, Leave, Over};
        let paths = vec![PathBuf::from("/data/basic")];
        let position = (10, 20);
        for hover in [true, false] {
            let enter = Enter {
                position,
                paths: paths.clone(),
            };
            assert_eq!(
                file_drag(enter, hover),
                hover.then_some(FileDrag::Hover(true))
            );
            assert_eq!(file_drag(Over { position }, hover), None);
            assert_eq!(
                file_drag(Leave, hover),
                hover.then_some(FileDrag::Hover(false))
            );
            let text = Enter {
                position,
                paths: Vec::new(),
            };
            assert_eq!(
                file_drag(text, hover),
                hover.then_some(FileDrag::Hover(false))
            );
            for paths in [paths.clone(), Vec::new()] {
                let drop = Drop {
                    position,
                    paths: paths.clone(),
                };
                assert_eq!(file_drag(drop, hover), Some(FileDrag::Drop(paths)));
            }
        }
    }
}
