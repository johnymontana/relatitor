//! Relatitor: the GPUI desktop app.
//!
//! This crate draws the interface. Logic lives in `relatitor-core` (ADR-0004).

mod assets;
mod build_info;
mod device_zone;
#[cfg(target_os = "macos")]
mod finder;
mod gallery;
mod graph;
mod icons;
mod log_file;
mod open_requests;
mod popup_probe;
mod query_runner;
mod services;
mod settings_dir;
mod shell;
mod theme;
mod typography;
mod ui;
mod window;

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Instant;

use gpui::{App, Application, Menu, MenuItem, actions};
use relatitor_core::settings::ThemeChoice;

use open_requests::OpenRequests;

actions!(relatitor, [Quit]);

const USAGE: &str = "usage: relatitor [options] [PATH ...]
       options: [--gallery [section]] [--theme auto|dark|light] [--settings-dir DIR] [--selftest ...]

  PATH                    open this store read-only in the main window: a folder or a .rl file

  --gallery [section]     open the theme gallery (a debug view) instead of the main window,
                          showing one section if named (see the gallery's switcher)
  --theme auto|dark|light use this theme for this run only; the saved choice is unchanged
  --settings-dir DIR      keep settings in DIR for this run (created if missing);
                          RELATITOR_SETTINGS_DIR does the same, the flag wins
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
    /// The settings folder for this run (`--settings-dir`), see [`settings_dir`].
    settings_dir: Option<PathBuf>,
    /// Run the graph surface self-test instead of opening the main window.
    selftest: Option<graph::SelfTestOptions>,
    /// Open the keyboard probe (ADR-0010) instead of the main window.
    key_probe: bool,
    /// Run the popup probe (issue #15) instead of opening the main window.
    popup_probe: Option<popup_probe::ProbeOptions>,
    /// Stores to open in the main window, made absolute.
    open: Vec<PathBuf>,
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
                "--settings-dir" => {
                    let value = args
                        .next()
                        .filter(|value| !value.is_empty())
                        .ok_or("--settings-dir needs a folder")?;
                    parsed.settings_dir = Some(PathBuf::from(value));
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
                path if !path.starts_with('-') => parsed
                    .open
                    .push(relatitor_core::shell::absolute(Path::new(path))),
                other => return Err(format!("unknown argument {other:?}")),
            }
        }
        if !matches!(parsed.launch(), Launch::Main(_)) && !parsed.open.is_empty() {
            return Err("a path opens only in the main window".into());
        }
        Ok(parsed)
    }

    /// The one window this run opens. When several modes are asked for, the
    /// first of this order wins.
    fn launch(&self) -> Launch {
        if let Some(options) = &self.popup_probe {
            Launch::PopupProbe(options.clone())
        } else if let Some(options) = &self.selftest {
            Launch::SelfTest(options.clone())
        } else if self.key_probe {
            Launch::KeyProbe
        } else if self.gallery {
            Launch::Gallery(self.gallery_section)
        } else {
            Launch::Main(self.open.clone())
        }
    }
}

/// The window a run opens, decided once from [`Args`].
#[derive(Debug)]
enum Launch {
    PopupProbe(popup_probe::ProbeOptions),
    SelfTest(graph::SelfTestOptions),
    KeyProbe,
    Gallery(Option<usize>),
    /// The main window, opening these stores.
    Main(Vec<PathBuf>),
}

impl Launch {
    /// The stores the system will ask this run's window to open. Only the main
    /// window takes them; every mode is named, so a new one has to choose.
    fn open_requests(&self, app: &Application) -> OpenRequests {
        match self {
            Launch::Main(_) => OpenRequests::from_system(app),
            Launch::PopupProbe(_) | Launch::SelfTest(_) | Launch::KeyProbe | Launch::Gallery(_) => {
                OpenRequests::none()
            }
        }
    }
}

/// When the process started, for the start-up timing line (issue #137).
static STARTED: OnceLock<Instant> = OnceLock::new();

/// When the process started; in tests, when this was first asked.
pub(crate) fn started() -> Instant {
    *STARTED.get_or_init(Instant::now)
}

fn main() {
    let started = Instant::now();
    let _ = STARTED.set(started);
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
    #[cfg(target_os = "linux")]
    let app = graph::linux::application();
    #[cfg(not(target_os = "linux"))]
    let app = gpui_platform::application();
    let launch = args.launch();
    // The system can ask for documents before the launch closure runs.
    let requests = launch.open_requests(&app);
    app.with_assets(assets::Assets).run(move |cx: &mut App| {
        #[cfg(target_os = "linux")]
        graph::linux::dispatch_gtk(cx);
        typography::register_fonts(cx);
        settings_dir::init(args.settings_dir.clone(), cx);
        theme::init(args.theme, cx);
        ui::init(cx);
        #[cfg(target_os = "macos")]
        cx.bind_keys(ui::text_input::editing_keys(graph::keys::PAGE_CONTEXT));
        // The gallery keeps showing values as stored, the same on every machine.
        if !args.gallery {
            device_zone::init(cx);
        }
        // Quit's keys come from the action registry (`app.quit`), for every mode.
        cx.bind_keys(shell::registry().bindings_for("app.quit"));
        cx.on_action(window::quit);
        cx.set_menus([Menu {
            name: relatitor_core::about::APP_NAME.into(),
            items: vec![
                MenuItem::action("About Relatitor", shell::ShowAbout),
                MenuItem::separator(),
                MenuItem::action("Quit", Quit),
            ],
            disabled: false,
        }]);

        match launch {
            Launch::PopupProbe(options) => popup_probe::run(options, cx),
            Launch::SelfTest(options) => graph::run_selftest(options, cx),
            Launch::KeyProbe => graph::probe::open_window(cx),
            Launch::Gallery(section) => gallery::open_gallery_window(section, cx),
            Launch::Main(paths) => {
                // The keychain and the relate CLI, for the Serve panel (issue #332).
                // Only the main window has them; nothing is touched until it is used.
                services::init(cx);
                window::open_main_window(paths, requests, cx);
            }
        }
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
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
                settings_dir: None,
                selftest: None,
                key_probe: false,
                popup_probe: None,
                open: Vec::new(),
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
    fn settings_dir_flag() {
        let args = parse(&["--settings-dir", "rel/settings"]).unwrap();
        assert_eq!(args.settings_dir, Some(PathBuf::from("rel/settings")));
        assert_eq!(
            parse(&["--settings-dir"]),
            Err("--settings-dir needs a folder".to_string())
        );
        assert!(parse(&["--settings-dir", ""]).is_err());
    }

    #[test]
    fn settings_dir_goes_with_every_mode() {
        let dir = Some(PathBuf::from("s"));
        let args = parse(&["--selftest", "--settings-dir", "s"]).unwrap();
        assert!(args.selftest.is_some());
        assert_eq!(args.settings_dir, dir);
        let args = parse(&["--settings-dir", "s", "--key-probe"]).unwrap();
        assert!(args.key_probe);
        assert_eq!(args.settings_dir, dir);
        let args = parse(&["--popup-probe", "--settings-dir", "s"]).unwrap();
        assert!(args.popup_probe.is_some());
        assert_eq!(args.settings_dir, dir);
        let args = parse(&["--gallery", "--settings-dir", "s"]).unwrap();
        assert!(args.gallery);
        assert_eq!(args.gallery_section, None, "the folder is not a section");
        assert_eq!(args.settings_dir, dir);
        let args = parse(&["--gallery", "buttons", "--settings-dir", "s"]).unwrap();
        assert!(args.gallery_section.is_some());
        assert_eq!(args.settings_dir, dir);
    }

    #[test]
    fn the_usage_names_the_flag_and_the_variable() {
        assert!(USAGE.contains("--settings-dir DIR"));
        assert!(USAGE.contains(relatitor_core::settings::SETTINGS_DIR_ENV));
    }

    #[test]
    fn a_path_opens_a_store_in_the_main_window() {
        let args = parse(&["--settings-dir", "s", "fixtures/out/basic", "a.rl"]).unwrap();
        assert_eq!(args.settings_dir, Some(PathBuf::from("s")));
        assert_eq!(args.open.len(), 2);
        assert!(args.open.iter().all(|path| path.is_absolute()));
        assert!(args.open[0].ends_with(Path::new("fixtures").join("out").join("basic")));
        assert!(args.open[1].ends_with("a.rl"));
        let absolute = std::env::temp_dir().join("store.rl");
        let args = parse(&[absolute.to_str().unwrap()]).unwrap();
        assert_eq!(args.open, [absolute]);
        assert!(USAGE.contains("[PATH ...]"));
    }

    #[test]
    fn a_path_is_refused_outside_the_main_window() {
        let refused = Err("a path opens only in the main window".to_string());
        assert_eq!(parse(&["--key-probe", "a.rl"]), refused);
        assert_eq!(parse(&["--selftest", "a.rl"]), refused);
        assert_eq!(parse(&["--popup-probe", "a.rl"]), refused);
        // After --gallery, a word is a section name, not a path.
        assert!(parse(&["--gallery", "a.rl"]).is_err());
        assert_eq!(parse(&["--gallery", "buttons", "a.rl"]), refused);
    }

    #[test]
    fn bad_arguments_are_refused() {
        assert!(parse(&["--theme"]).is_err());
        assert!(parse(&["--theme", "sepia"]).is_err());
        assert!(parse(&["--frobnicate"]).is_err());
    }
}
