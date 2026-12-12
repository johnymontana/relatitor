//! Relatitor: the GPUI desktop app.
//!
//! This crate draws the interface. Logic lives in `relatitor-core` (ADR-0004).

mod assets;
mod gallery;
mod graph;
mod icons;
mod popup_probe;
mod shell;
mod theme;
mod typography;
mod ui;
mod window;

use gpui::{App, KeyBinding, Menu, MenuItem, actions};
use relatitor_core::settings::ThemeChoice;

actions!(relatitor, [Quit]);

const USAGE: &str =
    "usage: relatitor [--gallery [section]] [--theme auto|dark|light] [--selftest ...]

  --gallery [section]     open the theme gallery (a debug view) instead of the main window,
                          showing one section if named (see the gallery's switcher)
  --theme auto|dark|light use this theme for this run only; the saved choice is unchanged
  --key-probe             open the keyboard probe: what GPUI and the graph page each receive";

/// What the command line asks for.
#[derive(Debug, Default, PartialEq, Eq)]
struct Args {
    /// Open the theme gallery instead of the main window.
    gallery: bool,
    /// The one gallery section to show, by index into `gallery::SECTIONS`.
    gallery_section: Option<usize>,
    /// A theme for this run only.
    theme: Option<ThemeChoice>,
    /// Run the graph surface self-test instead of opening the main window.
    selftest: Option<graph::SelfTestOptions>,
    /// Open the keyboard probe (ADR-0010) instead of the main window.
    key_probe: bool,
    /// Run the popup probe (issue #15) instead of opening the main window.
    popup_probe: Option<popup_probe::ProbeOptions>,
}

impl Args {
    fn parse(args: impl IntoIterator<Item = String>) -> Result<Self, String> {
        let mut parsed = Self::default();
        let mut args = args.into_iter().peekable();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--gallery" => {
                    parsed.gallery = true;
                    if let Some(slug) = args.next_if(|next| !next.starts_with('-')) {
                        let index = gallery::section_index(&slug).ok_or_else(|| {
                            format!(
                                "unknown gallery section {slug:?}; one of {}",
                                gallery::section_slugs().join(", ")
                            )
                        })?;
                        parsed.gallery_section = Some(index);
                    }
                }
                "--theme" => {
                    let value = args.next().ok_or("--theme needs a value")?;
                    parsed.theme = Some(match value.as_str() {
                        "auto" => ThemeChoice::Auto,
                        "dark" => ThemeChoice::Dark,
                        "light" => ThemeChoice::Light,
                        other => return Err(format!("unknown theme {other:?}")),
                    });
                }
                flag if flag.starts_with("--selftest") => parsed
                    .selftest
                    .get_or_insert_default()
                    .parse_flag(flag, &mut args)?,
                "--key-probe" => parsed.key_probe = true,
                flag if flag.starts_with("--popup-probe") => parsed
                    .popup_probe
                    .get_or_insert_default()
                    .parse_flag(flag, &mut args)?,
                // Older macOS passes a process serial number to apps opened from Finder.
                other if other.starts_with("-psn_") => {}
                other => return Err(format!("unknown argument {other:?}")),
            }
        }
        Ok(parsed)
    }
}

fn main() {
    let args = match Args::parse(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(err) => {
            eprintln!(
                "relatitor: {err}\n\n{USAGE}\n{}\n{}",
                graph::SelfTestOptions::USAGE,
                popup_probe::ProbeOptions::USAGE
            );
            std::process::exit(2);
        }
    };

    // Fonts and icons ship inside the binary; the fonts are registered before any
    // window opens.
    let app = gpui_platform::application().with_assets(assets::Assets);
    app.run(move |cx: &mut App| {
        typography::register_fonts(cx);
        theme::init(args.theme, cx);
        ui::init(cx);
        cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.set_menus([Menu {
            name: relatitor_core::about::APP_NAME.into(),
            items: vec![MenuItem::action("Quit", Quit)],
            disabled: false,
        }]);

        if let Some(options) = args.popup_probe.clone() {
            popup_probe::run(options, cx);
        } else if let Some(options) = args.selftest.clone() {
            graph::run_selftest(options, cx);
        } else if args.key_probe {
            graph::probe::open_window(cx);
        } else if args.gallery {
            gallery::open_gallery_window(args.gallery_section, cx);
        } else {
            window::open_main_window(cx);
        }
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        cx.activate(true);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Args, String> {
        Args::parse(args.iter().map(|a| a.to_string()))
    }

    #[test]
    fn no_arguments_open_the_main_window() {
        assert_eq!(parse(&[]), Ok(Args::default()));
    }

    #[test]
    fn gallery_and_theme_flags() {
        assert_eq!(
            parse(&["--gallery", "--theme", "light"]),
            Ok(Args {
                gallery: true,
                gallery_section: None,
                theme: Some(ThemeChoice::Light),
                selftest: None,
                key_probe: false,
                popup_probe: None,
            })
        );
        assert_eq!(
            parse(&["--theme", "dark"]).unwrap().theme,
            Some(ThemeChoice::Dark)
        );
        assert_eq!(
            parse(&["--theme", "auto"]).unwrap().theme,
            Some(ThemeChoice::Auto)
        );
    }

    #[test]
    fn the_gallery_can_open_on_one_section() {
        let args = parse(&["--gallery", "buttons", "--theme", "dark"]).unwrap();
        assert!(args.gallery);
        assert_eq!(args.gallery_section, gallery::section_index("buttons"));
        assert!(args.gallery_section.is_some());
        assert_eq!(args.theme, Some(ThemeChoice::Dark));
        assert!(parse(&["--gallery", "nonsense"]).is_err());
    }

    #[test]
    fn selftest_flags() {
        assert_eq!(
            parse(&["--selftest"]).unwrap().selftest,
            Some(graph::SelfTestOptions::default())
        );
        let args = parse(&["--selftest", "--selftest-timeout", "8"]).unwrap();
        assert_eq!(
            args.selftest.unwrap().timeout,
            std::time::Duration::from_secs(8)
        );
        assert!(parse(&["--selftest-timeout"]).is_err());
    }

    #[test]
    fn popup_probe_flags() {
        let args = parse(&["--popup-probe", "--popup-probe-manual"]).unwrap();
        assert!(args.popup_probe.unwrap().manual);
        assert!(parse(&["--popup-probe-shots"]).is_err());
    }

    #[test]
    fn bad_arguments_are_refused() {
        assert!(parse(&["--theme"]).is_err());
        assert!(parse(&["--theme", "sepia"]).is_err());
        assert!(parse(&["--frobnicate"]).is_err());
    }
}
