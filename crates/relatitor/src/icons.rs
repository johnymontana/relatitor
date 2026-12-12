//! The icon set: simple stroke drawings on a 24 pixel grid, embedded in the binary.
//!
//! Each icon is one file in `assets/icons/`, named after its [`Icon`] in kebab case.
//! The drawings use `currentColor` only. GPUI draws an SVG as a mask, so an icon
//! takes whatever colour it is given; [`icon`] gives it the text colour of the
//! element it sits in, so an icon beside a word always matches the word.
//!
//! To add an icon, draw it on the same grid (24 by 24, stroke 1.75, round caps and
//! joins, no fill except small dots in `currentColor`), save it as
//! `assets/icons/<name>.svg` and add a line to the list below. The tests fail if a
//! file and the list disagree.

use gpui::{App, IntoElement, Pixels, RenderOnce, SharedString, Styled as _, Window, px, svg};

/// Declares [`Icon`] and the embedded file of each variant from one list.
macro_rules! icons {
    ($($(#[doc = $doc:literal])* $variant:ident => $name:literal,)*) => {
        /// One icon of the set.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Icon {
            $($(#[doc = $doc])* $variant,)*
        }

        impl Icon {
            /// Every icon, in the order of the list.
            pub const ALL: &[Icon] = &[$(Icon::$variant,)*];

            /// The file name without its extension, such as `zoom-in`.
            pub const fn name(self) -> &'static str {
                match self {
                    $(Icon::$variant => $name,)*
                }
            }

            /// The SVG source, embedded at build time.
            pub const fn svg(self) -> &'static [u8] {
                match self {
                    $(Icon::$variant => include_bytes!(
                        concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/icons/", $name, ".svg")
                    ),)*
                }
            }
        }
    };
}

icons! {
    // The rail.
    /// Fleet home.
    Home => "home",
    /// The current database.
    Database => "database",
    /// Ask, the global panel.
    Ask => "ask",
    /// Settings, at the bottom of the rail.
    Settings => "settings",

    // Running and modes.
    /// Run a statement.
    Play => "play",
    /// Stop a running statement.
    Stop => "stop",
    /// Read-only, or a store held by another writer.
    Lock => "lock",
    /// Read-only, live.
    Eye => "eye",
    /// Edit mode and in-place edits.
    Edit => "edit",

    // Graph, map and vector tools.
    Search => "search",
    ZoomIn => "zoom-in",
    ZoomOut => "zoom-out",
    /// Fit everything into view.
    Fit => "fit",
    /// The select tool.
    Select => "select",
    Lasso => "lasso",
    /// Draw a box on the map.
    BoxSelect => "box-select",
    /// Draw a circle (radius) on the map.
    CircleSelect => "circle-select",
    /// Draw a polygon on the map.
    Polygon => "polygon",
    /// Expand neighbours.
    Expand => "expand",
    Filter => "filter",
    /// Shade regions by count.
    Layers => "layers",
    /// Lines between places.
    Route => "route",

    // Lenses and result views.
    Graph => "graph",
    Table => "table",
    Map => "map",
    /// The Time lens and date pickers.
    Calendar => "calendar",
    /// The Vectors lens.
    Vectors => "vectors",
    /// The Source reader lens.
    Reader => "reader",
    /// The query plan.
    Plan => "plan",
    /// Raw results and Cypher.
    Code => "code",
    /// Compare, a column per database.
    Columns => "columns",
    /// A web link in a value, opened in the system browser.
    Link => "link",
    /// An image link in a value. Remote images are not loaded (ADR-0029).
    Image => "image",

    // Status. Confirmed, note, warning and danger always carry an icon (ADR-0018).
    Check => "check",
    Info => "info",
    Warning => "warning",
    Error => "error",
    /// Safe mode.
    Shield => "shield",
    /// Statement timeout.
    Clock => "clock",
    /// Query history and earlier ontology versions.
    History => "history",

    // Everyday actions.
    Close => "close",
    Plus => "plus",
    Trash => "trash",
    Copy => "copy",
    Save => "save",
    /// Pin a result into its own tab.
    Pin => "pin",
    Tag => "tag",
    /// Send a question.
    Send => "send",
    /// Search by meaning and other model-backed actions.
    Sparkle => "sparkle",
    More => "more",
    ChevronLeft => "chevron-left",
    ChevronRight => "chevron-right",
    ChevronDown => "chevron-down",

    // Fleet and Operate.
    Folder => "folder",
    /// Add a folder to watch.
    FolderPlus => "folder-plus",
    /// Serve over Bolt, HTTP or MCP.
    Server => "server",
    /// Back up, export, pull.
    Download => "download",
    /// Import, push.
    Upload => "upload",
    /// Sync with Neo4j.
    Sync => "sync",
    /// Extensions.
    Package => "package",
    /// Limits.
    Gauge => "gauge",
}

impl Icon {
    /// The path the app's asset source serves this icon at.
    pub fn path(self) -> SharedString {
        format!("{}{}.svg", ICON_DIR, self.name()).into()
    }

    /// The icon whose asset path is `path`, if any.
    pub fn from_path(path: &str) -> Option<Self> {
        let name = path.strip_prefix(ICON_DIR)?.strip_suffix(".svg")?;
        Self::ALL.iter().copied().find(|icon| icon.name() == name)
    }
}

/// Where icons live in the asset source.
pub const ICON_DIR: &str = "icons/";

/// The size icons are drawn at unless a caller says otherwise, in logical pixels.
pub const DEFAULT_SIZE: f32 = 16.;

/// An icon drawn in the text colour of the element around it.
#[derive(IntoElement)]
pub struct IconElement {
    icon: Icon,
    size: Pixels,
}

/// An icon at the default size, in the current text colour.
pub fn icon(icon: Icon) -> IconElement {
    IconElement {
        icon,
        size: px(DEFAULT_SIZE),
    }
}

impl IconElement {
    /// Draws the icon at `size` logical pixels square.
    pub fn size(mut self, size: impl Into<Pixels>) -> Self {
        self.size = size.into();
        self
    }
}

impl RenderOnce for IconElement {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        svg()
            .path(self.icon.path())
            .size(self.size)
            .flex_none()
            .text_color(window.text_style().color)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::path::PathBuf;
    use std::sync::Arc;

    use super::*;

    fn icon_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/icons")
    }

    fn source(icon: Icon) -> String {
        String::from_utf8(icon.svg().to_vec())
            .unwrap_or_else(|_| panic!("{} is not UTF-8", icon.name()))
            .replace("\r\n", "\n")
    }

    #[test]
    fn every_file_is_listed_and_every_listed_icon_has_a_file() {
        let listed: HashSet<String> = Icon::ALL.iter().map(|i| i.name().to_owned()).collect();
        assert_eq!(listed.len(), Icon::ALL.len(), "two icons share a name");
        let mut on_disk = HashSet::new();
        for entry in std::fs::read_dir(icon_dir()).expect("assets/icons is readable") {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let stem = name
                .strip_suffix(".svg")
                .unwrap_or_else(|| panic!("assets/icons/{name} is not an SVG"));
            on_disk.insert(stem.to_owned());
        }
        let unlisted: Vec<_> = on_disk.difference(&listed).collect();
        let missing: Vec<_> = listed.difference(&on_disk).collect();
        assert!(
            unlisted.is_empty(),
            "files not in the Icon list: {unlisted:?}"
        );
        assert!(missing.is_empty(), "icons without a file: {missing:?}");
    }

    #[test]
    fn names_are_kebab_case() {
        for icon in Icon::ALL {
            let name = icon.name();
            assert!(
                !name.is_empty()
                    && name
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
                    && !name.starts_with('-')
                    && !name.ends_with('-'),
                "{name}"
            );
        }
    }

    #[test]
    fn the_icons_the_issue_names_are_in_the_set() {
        let names: HashSet<&str> = Icon::ALL.iter().map(|i| i.name()).collect();
        for name in [
            // The rail.
            "home", "database", "ask", "settings", //
            // Named in issue #9.
            "play", "lock", "search", "zoom-in", "zoom-out", "fit", "select", "lasso", "map",
            "calendar", "table", "graph", "vectors", "warning", "check", "close", "edit",
        ] {
            assert!(names.contains(name), "{name} is missing");
        }
    }

    #[test]
    fn every_icon_is_a_stroke_drawing_on_the_24_pixel_grid_in_current_colour() {
        for icon in Icon::ALL {
            let svg = source(*icon);
            let name = icon.name();
            assert!(svg.starts_with("<svg "), "{name}: no <svg> root");
            assert!(
                svg.contains(r#"viewBox="0 0 24 24""#),
                "{name}: not on the grid"
            );
            assert!(
                svg.contains(r#"stroke="currentColor""#),
                "{name}: no stroke"
            );
            assert!(svg.contains(r#"fill="none""#), "{name}: filled");
            // Colours come from the element, never from the file.
            assert!(!svg.contains('#'), "{name}: has a colour value");
            for attribute in ["fill=", "stroke="] {
                for value in svg.split(attribute).skip(1) {
                    let value = value.split('"').nth(1).unwrap_or_default();
                    assert!(
                        matches!(value, "none" | "currentColor"),
                        "{name}: {attribute}\"{value}\""
                    );
                }
            }
            assert!(!svg.contains("<text"), "{name}: has text");
            assert!(!svg.contains("<image"), "{name}: has an image");
        }
    }

    #[test]
    fn every_icon_renders_to_a_mask_with_ink() {
        let renderer = gpui::SvgRenderer::new(Arc::new(crate::assets::Assets));
        for icon in Icon::ALL {
            let image = renderer
                .render_single_frame(icon.svg(), 1.0)
                .unwrap_or_else(|err| panic!("{}: {err}", icon.name()));
            let bytes = image.as_bytes(0).expect("one frame");
            // BGRA: count pixels with some coverage.
            let (pixels, _) = bytes.as_chunks::<4>();
            let inked = pixels.iter().filter(|px| px[3] > 0).count();
            let total = pixels.len();
            assert!(inked > 0, "{} draws nothing", icon.name());
            assert!(inked < total, "{} fills its whole square", icon.name());
        }
    }

    #[test]
    fn paths_round_trip() {
        for icon in Icon::ALL {
            assert_eq!(Icon::from_path(&icon.path()), Some(*icon));
        }
        assert_eq!(Icon::from_path("icons/no-such-icon.svg"), None);
        assert_eq!(Icon::from_path("fonts/play.svg"), None);
        assert_eq!(Icon::Play.path().as_ref(), "icons/play.svg");
    }
}
