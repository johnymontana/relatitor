//! Relatitor: the GPUI desktop app.
//!
//! This crate draws the interface. Logic lives in `relatitor-core` (ADR-0004).

mod assets;
mod gallery;
mod graph;
mod icons;
mod theme;
mod typography;
mod window;

use gpui::{App, KeyBinding, Menu, MenuItem, actions};
use relatitor_core::settings::ThemeChoice;

actions!(relatitor, [Quit]);

const USAGE: &str = "usage: relatitor [--gallery] [--theme auto|dark|light] [--selftest ...]

  --gallery               open the theme gallery (a debug view) instead of the main window
  --theme auto|dark|light use this theme for this run only; the saved choice is unchanged";

/// What the command line asks for.
#[derive(Debug, Default, PartialEq, Eq)]
struct Args {
    /// Open the theme gallery instead of the main window.
    gallery: bool,
    /// A theme for this run only.
    theme: Option<ThemeChoice>,
    /// Run the graph surface self-test instead of opening the main window.
    selftest: Option<graph::SelfTestOptions>,
}

impl Args {
    fn parse(args: impl IntoIterator<Item = String>) -> Result<Self, String> {
        let mut parsed = Self::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--gallery" => parsed.gallery = true,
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
                "relatitor: {err}\n\n{USAGE}\n{}",
                graph::SelfTestOptions::USAGE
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
        cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.set_menus([Menu {
            name: relatitor_core::about::APP_NAME.into(),
            items: vec![MenuItem::action("Quit", Quit)],
            disabled: false,
        }]);

        if let Some(options) = args.selftest.clone() {
            graph::run_selftest(options, cx);
        } else if args.gallery {
            gallery::open_gallery_window(cx);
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
                theme: Some(ThemeChoice::Light),
                selftest: None,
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
    fn bad_arguments_are_refused() {
        assert!(parse(&["--theme"]).is_err());
        assert!(parse(&["--theme", "sepia"]).is_err());
        assert!(parse(&["--frobnicate"]).is_err());
    }
}
