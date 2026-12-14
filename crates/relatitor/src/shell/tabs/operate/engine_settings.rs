//! The Limits and durability panel (issues #232, #391): opening options
//! and `SHOW SETTINGS`, read-only (`docs/design/screens.md`,
//! "H. Operate"; ADR-0040).
//!
//! First the current session's opening options, then the headline settings
//! ([`relatitor_core::query::show::HEADLINE_SETTINGS`]: how the store
//! checkpoints, and its format), then the preview features that are on, then
//! every setting in the viewer the namespace popover also draws
//! ([`settings_viewer`]), with its own search field and a taller list.
//!
//! The settings are read with [`show::load_settings`] on the session's
//! thread, as a background read: the default timeout (ADR-0048) and the
//! session's own safe mode, so the store is not opened again. The panel reads
//! them when it is first drawn, and again when the session's snapshot time
//! changes (a safe-mode reopen, or a switch between a snapshot and live), as
//! the Overview keys its load. The independent limit editor reopens the reader, leaving SHOW SETTINGS read-only.

use std::collections::HashMap;
use std::time::SystemTime;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, Subscription, Window, div, prelude::*, px,
};
use relatitor_core::query::show::{self, EngineSetting, ShowCommand};
use relatitor_core::session::{OpenLimit, RunOptions, Session, SessionError, SessionKind};
use relatitor_core::shell::{DatabaseId, Mode};

use super::super::query::namespace::settings_viewer::{self, SettingsViewer};
use crate::icons::{Icon, icon};
use crate::query_runner::{QueryRunner, RunEvent, RunState};
use crate::shell::Shell;
use crate::theme::{ActiveTheme, Theme};
use crate::typography::{MONO, SMALL};
use crate::ui::pill::{Pill, PillTone};
use crate::ui::progress::InlineProgress;
use crate::ui::section_caption::SectionCaption;
use crate::ui::text_input::TextInput;

/// How tall the full list may grow in the panel before it scrolls.
pub const LIST_HEIGHT: f32 = 360.;

/// The panel's caption, as the design brief names it.
pub const CAPTION: &str = "Limits and durability";

/// The Limits and durability panel of every open database, by id. A field of
/// `OperateTabs`, so it is dropped with the rest of the database's Operate
/// state.
#[derive(Default)]
pub struct EngineSettingsPanels {
    by_database: HashMap<DatabaseId, EngineSettingsPanel>,
}

impl EngineSettingsPanels {
    pub fn get(&self, id: DatabaseId) -> Option<&EngineSettingsPanel> {
        self.by_database.get(&id)
    }

    pub fn get_mut(&mut self, id: DatabaseId) -> Option<&mut EngineSettingsPanel> {
        self.by_database.get_mut(&id)
    }

    /// Forgets the panel of `id`. Dropping its runner cancels a read that is
    /// still running.
    pub fn drop_for(&mut self, id: DatabaseId) {
        self.by_database.remove(&id);
    }
}

/// One database's Limits and durability panel.
pub struct EngineSettingsPanel {
    /// Reads the settings through the session. A new read gets a new runner,
    /// whose drop cancels the old one's.
    runner: Entity<QueryRunner<Vec<EngineSetting>>>,
    /// The engine's settings, in its order. Empty until the first read ends.
    pub settings: Vec<EngineSetting>,
    /// Why the last read failed.
    pub error: Option<SessionError>,
    /// The full list's search field. It keeps its text across reads.
    pub search: Entity<TextInput>,
    /// The session's snapshot time when the read started.
    loaded_for: Option<SystemTime>,
    _search: Subscription,
    _load: Option<Subscription>,
}

impl EngineSettingsPanel {
    /// Whether a read is running.
    pub fn is_loading(&self, cx: &gpui::App) -> bool {
        self.runner.read(cx).is_busy()
    }

    /// The snapshot time of the session the settings were read from.
    #[cfg(test)]
    pub fn loaded_for(&self) -> Option<SystemTime> {
        self.loaded_for
    }

    /// What the full list draws.
    fn viewer<'a>(&'a self, cx: &'a gpui::App) -> SettingsViewer<'a> {
        SettingsViewer {
            settings: &self.settings,
            error: self.error.as_ref(),
            loading: self.is_loading(cx),
            search: &self.search,
            needle: self.search.read(cx).text(),
            max_height: LIST_HEIGHT,
        }
    }
}

/// Whether the panel of `id` is missing or was read from another session
/// than the one open now.
fn stale(shell: &Shell, id: DatabaseId) -> bool {
    let now = shell
        .route()
        .workspace()
        .get(id)
        .and_then(|db| db.session())
        .map(Session::snapshot_time);
    now.is_some()
        && shell
            .operate
            .engine_settings
            .get(id)
            .is_none_or(|panel| panel.loaded_for != now)
}

/// Makes the panel of `id` if it has none, and reads the settings if they
/// were not read from the session open now.
pub(super) fn ensure(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    if !stale(shell, id) {
        return;
    }
    let Some(session) = shell
        .route()
        .workspace()
        .get(id)
        .and_then(|db| db.session())
    else {
        return;
    };
    let loaded_for = Some(session.snapshot_time());
    let options = RunOptions::background();
    let runner = cx.new(|_| QueryRunner::<Vec<EngineSetting>>::new());
    let refused = runner.update(cx, |runner, cx| {
        runner.start(cx, || show::load_settings(session, options))
    });
    if refused.is_err() {
        log::warn!("engine settings: a new runner refused to start");
    }
    let started = runner.clone();
    let load = cx.subscribe(&runner, move |shell, runner, event: &RunEvent, cx| {
        if *event == RunEvent::Done && runner == started {
            loaded(shell, id, cx);
        }
    });
    if let Some(panel) = shell.operate.engine_settings.get_mut(id) {
        panel.runner = runner;
        panel.loaded_for = loaded_for;
        panel._load = Some(load);
        cx.notify();
        return;
    }
    let search = cx.new(|cx| {
        TextInput::new(cx)
            .placeholder("Search settings")
            .leading_icon(Icon::Search)
            .clearable(true)
    });
    // The list follows the search as it is typed.
    let search_sub = cx.observe(&search, |_, _, cx| cx.notify());
    shell.operate.engine_settings.by_database.insert(
        id,
        EngineSettingsPanel {
            runner,
            settings: Vec::new(),
            error: None,
            search,
            loaded_for,
            _search: search_sub,
            _load: Some(load),
        },
    );
    cx.notify();
}

/// What a read that ended leaves in the panel: the settings it read, or why
/// it failed. Returns false for a state that is not an end.
pub(super) fn take_outcome(
    panel: &mut EngineSettingsPanel,
    run: RunState,
    result: Option<Vec<EngineSetting>>,
) -> bool {
    match (run, result) {
        (RunState::Finished { .. }, Some(settings)) => {
            panel.settings = settings;
            panel.error = None;
        }
        (RunState::Failed(err), _) => panel.error = Some(err),
        (RunState::TimedOut { limit }, _) => panel.error = Some(SessionError::TimedOut { limit }),
        (RunState::Cancelled, _) => panel.error = Some(SessionError::Cancelled),
        _ => return false,
    }
    true
}

/// The read of `id` ended.
fn loaded(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(panel) = shell.operate.engine_settings.get_mut(id) else {
        return;
    };
    let (run, result) = panel.runner.update(cx, |runner, _| {
        (runner.state().clone(), runner.take_result())
    });
    if take_outcome(panel, run, result) {
        cx.notify();
    }
}

/// The words of the preview features that are on: their short names, or
/// "none".
pub fn preview_words(settings: &[EngineSetting]) -> String {
    let on = show::preview_features_on(settings);
    if on.is_empty() {
        "none".to_owned()
    } else {
        on.join(", ")
    }
}

/// A read-only value with its source or a differing default beside it.
fn value_line(
    selector: String,
    words: &'static str,
    value: String,
    note: Option<String>,
    theme: &Theme,
) -> AnyElement {
    div()
        .debug_selector(move || selector.clone())
        .flex()
        .items_center()
        .gap(px(8.))
        .py(px(2.))
        .child(div().flex_1().min_w_0().child(words))
        .when_some(note, |this, note| {
            this.child(SMALL.apply(div()).text_color(theme.muted).child(note))
        })
        .child(Pill::new(words, value))
        .into_any_element()
}

/// Keep the limit exact even when a byte count is not a whole MiB.
pub(super) fn byte_limit(bytes: u64) -> String {
    match bytes {
        0 => "none".into(),
        n if n.is_multiple_of(1 << 20) => format!("{} MiB", n >> 20),
        n => format!("{n} B"),
    }
}

/// Draw from the current handle even if SHOW SETTINGS has not returned.
fn opening_lines(session: &Session, theme: &Theme) -> Vec<AnyElement> {
    let line = |words, value: String, source: Option<(bool, bool)>| {
        let source = source.map(|(chosen, supplied)| {
            if chosen {
                "Session"
            } else if supplied {
                "Environment"
            } else {
                "Engine default"
            }
            .to_owned()
        });
        value_line(
            format!("opening-{words}-{value}"),
            words,
            value,
            source,
            theme,
        )
    };
    let mode = match session.kind() {
        SessionKind::Snapshot => Mode::ReadOnlySnapshot,
        SessionKind::Live => Mode::ReadOnlyLive,
        SessionKind::Writer => Mode::Editing,
        SessionKind::Remote => Mode::Remote,
    };
    let on_off = |on| if on { "on" } else { "off" }.to_owned();
    let mut lines = vec![
        line("Access", mode.label().into(), None),
        line("Safe mode", on_off(session.safe_mode()), None),
        line(
            "Ontology preview requested",
            on_off(session.ontology_preview()),
            None,
        ),
    ];
    if let Some(limits) = session.open_limits() {
        let bytes = |words, limit: OpenLimit<u64>, chosen: Option<u64>| {
            line(
                words,
                byte_limit(limit.value),
                Some((chosen.is_some(), limit.from_environment)),
            )
        };
        lines.extend([
            bytes(
                "Graph size limit",
                limits.graph_bytes,
                limits.choices.graph_bytes,
            ),
            line(
                "Max traversal depth",
                limits.traversal_depth.value.to_string(),
                Some((
                    limits.choices.traversal_depth.is_some(),
                    limits.traversal_depth.from_environment,
                )),
            ),
            bytes(
                "Memory per expression value",
                limits.expression_bytes,
                limits.choices.expression_bytes,
            ),
            bytes(
                "Concurrent workspace limit",
                limits.workspace_bytes,
                limits.choices.workspace_bytes,
            ),
        ]);
    } else {
        lines.push(line("Opening limits", "unavailable".into(), None));
    }
    lines.push(line(
        "Total process memory limit",
        "not reported".into(),
        None,
    ));
    lines
}

/// The panel of database `id`.
pub fn panel(
    shell: &Shell,
    id: DatabaseId,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    // The panel is made, or read again, outside the draw.
    if stale(shell, id) {
        let entity = cx.entity();
        window.defer(cx, move |_, cx| {
            entity.update(cx, |shell, cx| ensure(shell, id, cx));
        });
    }
    let theme = cx.theme().clone();
    let caption = SectionCaption::new(CAPTION).end(
        MONO.apply(div())
            .text_color(theme.muted)
            .child(ShowCommand::Settings.statement()),
    );
    let card = div()
        .debug_selector(|| "limits-panel".into())
        .flex()
        .flex_col()
        .gap(px(8.))
        .p(px(16.))
        .rounded(px(6.))
        .border_1()
        .border_color(theme.line)
        .bg(theme.raised)
        .child(caption);
    let Some(panel) = shell.operate.engine_settings.get(id) else {
        return card
            .child(InlineProgress::new(
                "limits-preparing",
                "Reading the settings…",
            ))
            .into_any_element();
    };
    let headline = show::headline_settings(&panel.settings);
    let lines = headline.into_iter().map(|(words, setting)| {
        let value = if setting.value.is_empty() {
            "(empty)".to_owned()
        } else {
            setting.value.clone()
        };
        value_line(
            format!("limits-{}", setting.name),
            words,
            value,
            setting
                .is_changed()
                .then(|| format!("default {}", setting.default_value)),
            &theme,
        )
    });
    let previews_on = !show::preview_features_on(&panel.settings).is_empty();
    let preview_pill = Pill::new("limits-preview", preview_words(&panel.settings));
    let preview_pill = if previews_on {
        preview_pill.tone(PillTone::Accent).icon(Icon::Sparkle)
    } else {
        preview_pill
    };
    let previews = div()
        .debug_selector(move || {
            if previews_on {
                "limits-preview-on".into()
            } else {
                "limits-preview-none".into()
            }
        })
        .flex()
        .items_center()
        .gap(px(8.))
        .py(px(2.))
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .text_color(theme.note)
                        .child(icon(Icon::Sparkle).size(px(14.))),
                )
                .child("Preview features"),
        )
        .child(preview_pill);
    let loaded = !panel.settings.is_empty();
    let session = shell
        .route()
        .workspace()
        .get(id)
        .and_then(|db| db.session());
    card.when_some(session, |card, session| {
        card.child(
            SMALL
                .apply(div())
                .text_color(theme.muted)
                .child("Opening options for this session"),
        )
        .children(opening_lines(session, &theme))
        .child(crate::shell::limits::session(shell, id, cx))
    })
    .child(
        SMALL
            .apply(div())
            .text_color(theme.muted)
            .child("Engine settings · read-only"),
    )
    .when(loaded, |this| this.children(lines).child(previews))
    .child(div().h(px(4.)))
    .child(settings_viewer::settings_section(panel.viewer(cx), &theme))
    .into_any_element()
}
