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

use gpui::{App, Global, Subscription, Window, WindowAppearance};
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
/// not saved), otherwise from the app settings.
pub fn init(session_choice: Option<ThemeChoice>, cx: &mut App) {
    let store = match SettingsStore::open_default() {
        Ok(store) => Some(store),
        Err(err) => {
            log::warn!("theme: settings unavailable, the choice will not be saved: {err}");
            None
        }
    };
    let saved = store
        .as_ref()
        .map_or(ThemeChoice::Auto, |store| match store.load_app() {
            Ok(loaded) => loaded.value.theme,
            Err(err) => {
                log::warn!("theme: could not read settings, using Auto: {err}");
                ThemeChoice::Auto
            }
        });
    let choice = session_choice.unwrap_or(saved);
    cx.set_global(ThemeSettings(store));
    cx.set_global(ThemeState::new(choice, cx.window_appearance().into()));
    pin_window_appearance(choice, cx);
}

/// Changes the theme choice, redraws every window and saves the choice.
pub fn set_choice(choice: ThemeChoice, cx: &mut App) {
    pin_window_appearance(choice, cx);
    // Clearing a pinned appearance makes the windows follow the system again, so
    // read it afresh rather than trusting the last value seen.
    let system = cx.window_appearance().into();
    let state = cx.global_mut::<ThemeState>();
    let changed = state.set_system(system) | state.set_choice(choice);
    if changed {
        cx.refresh_windows();
    }
    save_choice(choice, cx);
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

/// Writes the choice into the app settings, keeping every other setting as it is
/// on disk.
fn save_choice(choice: ThemeChoice, cx: &App) {
    let Some(store) = cx.global::<ThemeSettings>().0.as_ref() else {
        return;
    };
    let result = store.load_app().and_then(|loaded| {
        let mut settings = loaded.value;
        if settings.theme == choice {
            return Ok(());
        }
        settings.theme = choice;
        store.save_app(&settings)
    });
    if let Err(err) = result {
        log::warn!("theme: could not save the theme choice: {err}");
    }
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
