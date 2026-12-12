//! The theme: role tokens in a dark and a light theme (ADR-0016).
//!
//! The current theme is a GPUI global, [`ThemeState`]. Components read it with
//! [`ActiveTheme::theme`] and use its role tokens; they never name a colour. This
//! module is the only place in the app crate that writes colour values, and
//! `tests/colour_literals.rs` fails the build if one appears anywhere else.
//!
//! The user's choice ([`ThemeChoice`]: Auto, Dark or Light) is kept in the app
//! settings. With Auto the theme follows the system appearance and changes live:
//! each window calls [`observe_system_appearance`] and holds the subscription.

mod tokens;

#[cfg(test)]
mod token_tests;

use gpui::{App, Global, Rgba, Subscription, Window, WindowAppearance};
use relatitor_core::settings::{SettingsStore, ThemeChoice};

pub use tokens::{LABEL_SLOTS, Theme, TokenGroup};

/// Dark or light: what a theme looks like, and what the system asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Appearance {
    Dark,
    Light,
}

impl From<WindowAppearance> for Appearance {
    fn from(appearance: WindowAppearance) -> Self {
        match appearance {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => Self::Dark,
            WindowAppearance::Light | WindowAppearance::VibrantLight => Self::Light,
        }
    }
}

impl From<Appearance> for WindowAppearance {
    fn from(appearance: Appearance) -> Self {
        match appearance {
            Appearance::Dark => Self::Dark,
            Appearance::Light => Self::Light,
        }
    }
}

/// The appearance a choice gives when the system asks for `system`.
pub fn resolve(choice: ThemeChoice, system: Appearance) -> Appearance {
    match choice {
        ThemeChoice::Auto => system,
        ThemeChoice::Dark => Appearance::Dark,
        ThemeChoice::Light => Appearance::Light,
    }
}

/// The user's choice, the system appearance last seen, and the theme they give.
#[derive(Debug, Clone)]
pub struct ThemeState {
    choice: ThemeChoice,
    system: Appearance,
    theme: Theme,
}

impl Global for ThemeState {}

impl ThemeState {
    pub fn new(choice: ThemeChoice, system: Appearance) -> Self {
        Self {
            choice,
            system,
            theme: Theme::for_appearance(resolve(choice, system)),
        }
    }

    /// The theme to draw with.
    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    /// Auto, Dark or Light.
    pub fn choice(&self) -> ThemeChoice {
        self.choice
    }

    /// Records the system appearance. Returns whether the theme changed, which it
    /// does only under Auto.
    pub fn set_system(&mut self, system: Appearance) -> bool {
        self.system = system;
        self.refresh()
    }

    /// Records the user's choice. Returns whether the theme changed.
    pub fn set_choice(&mut self, choice: ThemeChoice) -> bool {
        self.choice = choice;
        self.refresh()
    }

    fn refresh(&mut self) -> bool {
        let appearance = resolve(self.choice, self.system);
        if appearance == self.theme.appearance {
            return false;
        }
        self.theme = Theme::for_appearance(appearance);
        true
    }
}

/// `a` moved toward `b` by `amount` (0 is `a`, 1 is `b`), channel by channel, as CSS
/// `color-mix(in srgb, b amount, a)` does. Components derive their hover and
/// pressed shades from role tokens with this, so the shades follow the theme.
pub fn mix(a: Rgba, b: Rgba, amount: f32) -> Rgba {
    let t = amount.clamp(0., 1.);
    let lerp = |x: f32, y: f32| x + (y - x) * t;
    Rgba {
        r: lerp(a.r, b.r),
        g: lerp(a.g, b.g),
        b: lerp(a.b, b.b),
        a: lerp(a.a, b.a),
    }
}

/// `colour` with its alpha multiplied by `alpha`, as CSS
/// `color-mix(in srgb, colour alpha, transparent)` does. An alpha of 0 gives a
/// fully transparent colour.
pub fn with_alpha(colour: Rgba, alpha: f32) -> Rgba {
    Rgba {
        a: colour.a * alpha.clamp(0., 1.),
        ..colour
    }
}

/// Read access to the current theme from any GPUI context.
pub trait ActiveTheme {
    fn theme(&self) -> &Theme;
}

impl ActiveTheme for App {
    fn theme(&self) -> &Theme {
        self.global::<ThemeState>().theme()
    }
}

/// Where the theme choice is loaded from and saved to.
struct ThemeSettings(Option<SettingsStore>);

impl Global for ThemeSettings {}

/// Sets up the theme global. The choice comes from `session_choice` if given (it is
/// not saved), otherwise from the app settings in the folder chosen at start
/// ([`crate::settings_dir`]). This is the first read of the settings store, before
/// any window opens; a store that cannot be read gives Auto.
pub fn init(session_choice: Option<ThemeChoice>, cx: &mut App) {
    let store = crate::settings_dir::store(cx);
    if store.is_none() {
        log::warn!("theme: settings unavailable, the choice will not be saved");
    }
    let saved = store
        .as_ref()
        .map_or(ThemeChoice::Auto, |store| store.load_app().theme);
    let choice = session_choice.unwrap_or(saved);
    cx.set_global(ThemeSettings(store));
    cx.set_global(ThemeState::new(choice, cx.window_appearance().into()));
    pin_window_appearance(choice, cx);
}

/// Sets up the theme global for headless tests: `choice` is used as given and
/// nothing is read from or saved to disk.
#[cfg(test)]
pub fn init_for_tests(choice: ThemeChoice, cx: &mut App) {
    cx.set_global(ThemeSettings(None));
    cx.set_global(ThemeState::new(choice, cx.window_appearance().into()));
    pin_window_appearance(choice, cx);
}

/// Changes the theme choice, redraws every window and saves the choice.
pub fn set_choice(choice: ThemeChoice, cx: &mut App) {
    set_choice_unsaved(choice, cx);
    save_choice(choice, cx);
}

/// Changes the theme choice and redraws every window, for this run only, as
/// `--theme` does: nothing is saved. The debug start word `theme:` uses it.
pub fn set_choice_unsaved(choice: ThemeChoice, cx: &mut App) {
    pin_window_appearance(choice, cx);
    // Clearing a pinned appearance makes the windows follow the system again, so
    // read it afresh rather than trusting the last value seen.
    let system = cx.window_appearance().into();
    let state = cx.global_mut::<ThemeState>();
    let changed = state.set_system(system) | state.set_choice(choice);
    if changed {
        cx.refresh_windows();
    }
}

/// Keeps the theme in step with the system appearance as `window` sees it. Hold the
/// returned subscription for as long as the window lives.
pub fn observe_system_appearance(window: &Window) -> Subscription {
    window.observe_window_appearance(|window, cx| {
        let system = window.appearance().into();
        if cx.global_mut::<ThemeState>().set_system(system) {
            cx.refresh_windows();
        }
    })
}

/// Makes the native window chrome (title bar, borders) match a pinned theme, or
/// follow the system under Auto.
fn pin_window_appearance(choice: ThemeChoice, cx: &App) {
    let pinned = match choice {
        ThemeChoice::Auto => None,
        ThemeChoice::Dark => Some(Appearance::Dark.into()),
        ThemeChoice::Light => Some(Appearance::Light.into()),
    };
    cx.set_window_appearance(pinned);
}

/// Queues the choice for saving in the app settings, keeping every other setting.
/// The save runs on the settings store's own thread.
fn save_choice(choice: ThemeChoice, cx: &App) {
    let Some(store) = cx.global::<ThemeSettings>().0.as_ref() else {
        return;
    };
    store.update_app(|settings| settings.theme = choice);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_follows_the_system() {
        assert_eq!(
            resolve(ThemeChoice::Auto, Appearance::Dark),
            Appearance::Dark
        );
        assert_eq!(
            resolve(ThemeChoice::Auto, Appearance::Light),
            Appearance::Light
        );
    }

    #[test]
    fn dark_and_light_pin_the_theme() {
        for system in [Appearance::Dark, Appearance::Light] {
            assert_eq!(resolve(ThemeChoice::Dark, system), Appearance::Dark);
            assert_eq!(resolve(ThemeChoice::Light, system), Appearance::Light);
        }
    }

    #[test]
    fn a_system_change_under_auto_changes_the_theme() {
        let mut state = ThemeState::new(ThemeChoice::Auto, Appearance::Light);
        assert_eq!(state.theme(), &Theme::light());
        assert!(state.set_system(Appearance::Dark));
        assert_eq!(state.theme(), &Theme::dark());
        assert!(!state.set_system(Appearance::Dark));
        assert!(state.set_system(Appearance::Light));
        assert_eq!(state.theme(), &Theme::light());
    }

    #[test]
    fn a_system_change_under_a_pinned_choice_does_nothing() {
        let mut state = ThemeState::new(ThemeChoice::Dark, Appearance::Light);
        assert_eq!(state.theme(), &Theme::dark());
        assert!(!state.set_system(Appearance::Dark));
        assert!(!state.set_system(Appearance::Light));
        assert_eq!(state.theme(), &Theme::dark());
    }

    #[test]
    fn returning_to_auto_takes_the_system_appearance() {
        let mut state = ThemeState::new(ThemeChoice::Light, Appearance::Light);
        state.set_system(Appearance::Dark);
        assert_eq!(state.theme(), &Theme::light());
        assert!(state.set_choice(ThemeChoice::Auto));
        assert_eq!(state.theme(), &Theme::dark());
        assert_eq!(state.choice(), ThemeChoice::Auto);
    }

    #[test]
    fn mixing_goes_from_one_colour_to_the_other() {
        let close = |a: Rgba, b: Rgba| {
            [(a.r, b.r), (a.g, b.g), (a.b, b.b), (a.a, b.a)]
                .iter()
                .all(|(x, y)| (x - y).abs() < 1e-6)
        };
        let theme = Theme::dark();
        assert!(close(mix(theme.ground, theme.text, 0.), theme.ground));
        assert!(close(mix(theme.ground, theme.text, 1.), theme.text));
        assert!(close(mix(theme.ground, theme.text, 7.), theme.text));
        let half = mix(theme.ground, theme.text, 0.5);
        assert!((half.r - (theme.ground.r + theme.text.r) / 2.).abs() < 1e-6);
    }

    #[test]
    fn alpha_scales_only_the_alpha() {
        let theme = Theme::light();
        let faded = with_alpha(theme.accent, 0.45);
        assert_eq!(
            (faded.r, faded.g, faded.b),
            (theme.accent.r, theme.accent.g, theme.accent.b)
        );
        assert!((faded.a - 0.45).abs() < 1e-6);
        assert_eq!(with_alpha(theme.accent, 0.).a, 0.);
    }

    /// The start word `theme:` changes the theme for the run and saves
    /// nothing; `set_choice`, as Settings uses it, saves.
    #[gpui::test]
    fn an_unsaved_choice_changes_the_theme_and_not_the_store(cx: &mut gpui::TestAppContext) {
        let dir = std::env::temp_dir().join(format!(
            "relatitor-theme-unsaved-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let store = SettingsStore::at(&dir);
        cx.update(|cx| {
            cx.set_global(ThemeSettings(Some(store.clone())));
            cx.set_global(ThemeState::new(ThemeChoice::Dark, Appearance::Dark));
            set_choice_unsaved(ThemeChoice::Light, cx);
            assert_eq!(cx.theme().appearance, Appearance::Light);
        });
        store.flush().unwrap();
        assert_eq!(SettingsStore::at(&dir).load_app().theme, ThemeChoice::Auto);
        cx.update(|cx| set_choice(ThemeChoice::Light, cx));
        store.flush().unwrap();
        assert_eq!(SettingsStore::at(&dir).load_app().theme, ThemeChoice::Light);
        drop(store);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn window_appearances_map_to_dark_or_light() {
        assert_eq!(
            Appearance::from(WindowAppearance::VibrantDark),
            Appearance::Dark
        );
        assert_eq!(
            Appearance::from(WindowAppearance::VibrantLight),
            Appearance::Light
        );
        assert_eq!(
            Appearance::from(WindowAppearance::from(Appearance::Dark)),
            Appearance::Dark
        );
    }
}
