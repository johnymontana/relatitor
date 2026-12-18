//! Debug aid: the words of `RELATITOR_SHELL_START`, run in order (issues #17,
//! #39 and #244).
//!
//! The core reads the words ([`relatitor_core::shell::parse_start`]); this runs
//! them, one after another, each waiting for what it needs: `open:` waits for
//! the store to open, `run:` for the statement to end, `expand` for the
//! expansion. A step that waits longer than [`STEP_LIMIT`] is reported as timed
//! out and the next one runs. Each step prints one line to standard error:
//!
//! ```text
//! relatitor: start: 3/5 run:MATCH (n) RETURN n LIMIT 5;: done
//! relatitor: start: all done
//! ```
//!
//! A statement goes through the user's own path: it is loaded into the Query
//! editor and run with Run, Explain or Profile, so the guardrails, the
//! timeout and safe mode apply as they do for a person. The app adds nothing
//! to it. `theme:` changes the theme for this run only. `colour-by:` changes
//! the graph style as the style panel does, so it is saved in the settings
//! folder of the run: pass `--settings-dir` with a temporary folder.
//! `schema-profile:` shows the Schema tab, filters it to the label and
//! profiles the property as its Profile button does, then waits. `backup:`
//! shows the Operate tab and backs the database up to its path as the Back up
//! button does, then waits and prints what the copy found. `serve:` turns a
//! surface of the Serve panel on, `serve-start` starts serving (only with
//! secrets kept in memory) and waits until it answers, and `serve-stop` stops
//! it. `lens:`, `filter-label:`, `filter-text:` and `show-cypher` drive the
//! Explore tab's lens row and filter bar; `show-cypher` prints the statement's
//! first line and how many parameters it has (issue #42). `scroll:` scrolls
//! the tab showing until one of its panels is in view, once the panels have
//! their content, so a capture can see panels below the fold (issue #392).
//! `time-property:`, `time-year:`, `time-grain:` and `time-select:` drive the
//! Time lens (issue #43). On macOS
//! the window's number is printed first, for `screencapture -l`.

mod database;
mod explore;
mod graph;
mod operate;
mod query;
mod selection;

use std::time::Duration;

use gpui::{AsyncWindowContext, Context, WeakEntity, Window};
use relatitor_core::query::RunKind;
use relatitor_core::session::Params;
use relatitor_core::shell::{
    DatabaseId, DatabaseTab, OpenState, ResultSlot, Route, StartPopover, StartView, StartWord,
    parse_start,
};

use super::Shell;
use super::tabs::query::{ResultView, ToolbarPopover};

/// How long one step may wait for what it needs.
pub(crate) const STEP_LIMIT: Duration = Duration::from_secs(30);

/// How often a waiting step looks again.
pub(crate) const POLL: Duration = Duration::from_millis(50);

/// What came of one step.
enum Outcome {
    Done,
    TimedOut,
    Skipped(&'static str),
    /// Skipped, with a reason made for this step.
    SkippedBecause(String),
}

impl std::fmt::Display for Outcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Done => f.write_str("done"),
            Self::TimedOut => f.write_str("timed out"),
            Self::Skipped(why) => write!(f, "skipped, {why}"),
            Self::SkippedBecause(why) => write!(f, "skipped, {why}"),
        }
    }
}

impl From<bool> for Outcome {
    /// Whether a wait was met.
    fn from(met: bool) -> Self {
        if met { Self::Done } else { Self::TimedOut }
    }
}

impl Shell {
    /// Debug aid: moves the route as `start` says, applying only the words
    /// that move it: tab titles (any case), `fleet`, `settings` and
    /// `ask-panel`. Other words, and words that cannot be read, are ignored.
    /// Nothing is saved. The main window uses
    /// [`start_from`](Self::start_from), which runs every word.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn start_at(&mut self, start: &str) {
        for word in parse_start(start).0 {
            self.move_route(&word);
        }
    }

    /// Debug aid: runs the words of `start` in order, each after the last has
    /// finished (see the module documentation). Words that cannot be read are
    /// printed and skipped.
    #[cfg_attr(not(debug_assertions), allow(dead_code))]
    pub fn start_from(&mut self, start: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (words, errors) = parse_start(start);
        for error in &errors {
            eprintln!("relatitor: start: not run: {error}");
        }
        #[cfg(target_os = "macos")]
        if let Some(number) = crate::popup_probe::window_number_of(window) {
            eprintln!("relatitor: start: window number {number}");
        }
        let total = words.len();
        cx.spawn_in(window, async move |this, cx| {
            for (at, word) in words.iter().enumerate() {
                let outcome = run_word(&this, word, cx).await;
                eprintln!("relatitor: start: {}/{total} {word}: {outcome}", at + 1);
            }
            eprintln!("relatitor: start: all done");
        })
        .detach();
    }

    /// Applies `word` if it only moves the route. Returns whether it did.
    fn move_route(&mut self, word: &StartWord) -> bool {
        match word {
            StartWord::Fleet => self.route.show_fleet(),
            StartWord::Settings => self.route.show_settings(),
            StartWord::AskPanel => self.route.toggle_ask(),
            StartWord::Tab(tab) => self.route.select_tab(*tab),
            _ => return false,
        }
        true
    }

    /// The database showing, if it is open.
    fn open_showing(&self) -> Option<DatabaseId> {
        self.route
            .workspace()
            .active()
            .filter(|db| db.state() == &OpenState::Open)
            .map(|db| db.id())
    }
}

/// Looks at `check` now and then every [`POLL`], until it holds or
/// [`STEP_LIMIT`] has passed. Returns whether it held.
async fn until(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    mut check: impl FnMut(&mut Shell, &mut Window, &mut Context<Shell>) -> bool,
) -> bool {
    let tries = STEP_LIMIT.as_millis() / POLL.as_millis();
    for _ in 0..=tries {
        match this.update_in(cx, |shell, window, cx| check(shell, window, cx)) {
            Ok(true) => return true,
            Ok(false) => {}
            // The window or the shell is gone.
            Err(_) => return false,
        }
        cx.background_executor().timer(POLL).await;
    }
    false
}

/// Runs one word, waiting for what it needs.
async fn run_word(
    this: &WeakEntity<Shell>,
    word: &StartWord,
    cx: &mut AsyncWindowContext,
) -> Outcome {
    // Words that need the Query tab of the database showing wait for it: it is
    // made when the tab is first drawn.
    let needs_query_tab = matches!(
        word,
        StartWord::View(_)
            | StartWord::Select(_)
            | StartWord::Style
            | StartWord::ColourBy { .. }
            | StartWord::Expand
            | StartWord::Hide(_)
            | StartWord::Layout(_)
            | StartWord::Pin
            | StartWord::SaveQuery(_)
            | StartWord::SaveField
            | StartWord::LibraryCopy(_)
            | StartWord::LibraryRun(_)
            | StartWord::RowMenu { .. }
            | StartWord::Popover(_)
            | StartWord::SafeMode(_)
            | StartWord::Param { .. }
    );
    if needs_query_tab {
        let ready = until(this, cx, |shell, _, _| {
            // Nothing showing: stop waiting, the step says so below.
            shell.route.workspace().active().is_none()
                || shell
                    .open_showing()
                    .is_some_and(|id| shell.query.get(id).is_some())
        })
        .await;
        let has_tab = this
            .read_with(cx, |shell, _| {
                shell
                    .open_showing()
                    .is_some_and(|id| shell.query.get(id).is_some())
            })
            .unwrap_or(false);
        if !ready || !has_tab {
            return Outcome::Skipped("the database showing has no Query tab; show it first");
        }
    }
    match word {
        StartWord::Fleet | StartWord::Settings | StartWord::AskPanel | StartWord::Tab(_) => this
            .update(cx, |shell, cx| {
                shell.move_route(word);
                cx.notify();
            })
            .map_or(Outcome::Skipped("the window is gone"), |_| Outcome::Done),
        StartWord::Open(path) => database::open(this, cx, path).await,
        StartWord::Sample => update(this, cx, |shell, _, cx| {
            let id = shell.route.workspace().active_id().ok_or(NO_DATABASE)?;
            let sample = crate::graph::page::sample_graph();
            shell.set_graph(id, DatabaseTab::Query, sample, cx);
            Ok(())
        }),
        StartWord::Run { kind, statement } => run_statement(this, cx, *kind, statement).await,
        StartWord::View(view) => update(this, cx, |shell, _, cx| {
            let id = shell.open_showing().ok_or(NO_DATABASE)?;
            shell.show_result_view(id, result_view(*view), cx);
            Ok(())
        }),
        StartWord::Select(select) => graph::select(this, cx, select),
        StartWord::SelectMany(n) => graph::select_many(this, cx, *n).await,
        StartWord::Style => graph::style(this, cx),
        StartWord::ColourBy { label, property } => {
            graph::colour_by(this, cx, label, property).await
        }
        StartWord::SchemaProfile { label, property } => {
            query::schema_profile(this, cx, label, property).await
        }
        StartWord::Expand => graph::expand(this, cx).await,
        StartWord::Hide(label) => graph::hide(this, cx, label),
        StartWord::Layout(layout) => graph::layout(this, cx, layout),
        StartWord::Zoom(scale) => graph::zoom(this, cx, *scale).await,
        StartWord::Viewport => graph::viewport(this, cx),
        StartWord::Pin => update(this, cx, |shell, _, cx| {
            let id = shell.open_showing().ok_or(NO_DATABASE)?;
            shell.pin_result(id, cx);
            Ok(())
        }),
        StartWord::SaveQuery(name) => query::save_query(this, cx, name).await,
        StartWord::SaveField => query::save_field(this, cx).await,
        StartWord::LibraryCopy(name) => query::library_copy(this, cx, name).await,
        StartWord::LibraryRun(name) => query::library_run(this, cx, name).await,
        StartWord::RowMenu { library, index } => query::row_menu(this, cx, *library, *index).await,
        StartWord::Popover(which) => update(this, cx, |shell, _, cx| {
            let id = shell.open_showing().ok_or(NO_DATABASE)?;
            let which = toolbar_popover(*which);
            let open = shell
                .query
                .get(id)
                .is_some_and(|tab| tab.popover == Some(which));
            if !open {
                shell.toggle_query_popover(id, which, cx);
            }
            Ok(())
        }),
        StartWord::SafeMode(on) => query::safe_mode(this, cx, *on).await,
        StartWord::OpenPalette => update(this, cx, |shell, window, cx| {
            shell.open_palette(window, cx);
            Ok(())
        }),
        StartWord::Search(text) => selection::search(this, cx, text).await,
        StartWord::PaletteCheck => update(this, cx, |shell, window, cx| {
            check_palette(shell, window, cx);
            Ok(())
        }),
        StartWord::About => update(this, cx, |shell, _, cx| {
            // In pages::settings, About immediately precedes the keyboard shortcuts.
            shell.navigate(cx, Route::show_settings);
            shell
                .palette
                .settings_scroll()
                .scroll_to_top_of_item(super::pages::ABOUT_ITEM);
            Ok(())
        }),
        StartWord::Shortcuts => update(this, cx, |shell, _, cx| {
            shell.show_shortcuts(cx);
            Ok(())
        }),
        StartWord::Live => database::live(this, cx).await,
        StartWord::ComposeDemo => database::compose_demo(this, cx).await,
        StartWord::DatabaseMenu => update(this, cx, |shell, _, cx| {
            if shell.open_database_menu(cx) {
                Ok(())
            } else {
                Err("no database is open")
            }
        }),
        StartWord::Theme(choice) => update(this, cx, |_, _, cx| {
            crate::theme::set_choice_unsaved(*choice, cx);
            Ok(())
        }),
        StartWord::Wait(wait) => {
            cx.background_executor().timer(*wait).await;
            Outcome::Done
        }
        StartWord::Scroll(panel) => scroll_to(this, cx, panel).await,
        StartWord::Backup(target) => operate::backup(this, cx, target).await,
        StartWord::ServePort { surface, port } => update(this, cx, |shell, _, cx| {
            let id = shell.open_showing().ok_or(NO_DATABASE)?;
            shell.route.select_tab(DatabaseTab::Operate);
            shell.set_serve_port(id, *surface, *port, cx);
            Ok(())
        }),
        StartWord::ServeStart(mode) => operate::serve_start(this, cx, *mode).await,
        StartWord::ServeStop => operate::serve_stop(this, cx).await,
        StartWord::Similar => selection::similar(this, cx).await,
        StartWord::Lens(lens) => explore::lens(this, cx, *lens).await,
        StartWord::LensSelect(n) => explore::lens_select(this, cx, *n).await,
        StartWord::FilterLabel(label) => explore::filter_label(this, cx, label).await,
        StartWord::FilterText { property, text } => update(this, cx, |shell, _, cx| {
            let id = shell.open_showing().ok_or(NO_DATABASE)?;
            shell.set_explore_text(id, property, text, cx)
        }),
        StartWord::TimeProperty(name) => explore::time_property(this, cx, name).await,
        StartWord::TimeYear(year) => explore::time_year(this, cx, *year).await,
        StartWord::TimeGrain(grain) => update(this, cx, |shell, _, cx| {
            let id = shell.open_showing().ok_or(NO_DATABASE)?;
            shell.set_time_grain(id, *grain, cx);
            Ok(())
        }),
        StartWord::TimeSelect { from, to } => explore::time_select(this, cx, *from, *to).await,
        StartWord::ShowCypher => explore::show_cypher(this, cx).await,
        StartWord::MapProperty { label, property } => {
            explore::map_property(this, cx, label, property).await
        }
        StartWord::MapSelect(at) => explore::map_select(this, cx, *at).await,
        StartWord::InspectorOpenQuery => selection::inspector_open_query(this, cx),
        StartWord::SearchHit(n) => selection::search_hit(this, cx, *n).await,
        StartWord::TimeGap => explore::time_gap(this, cx).await,
        StartWord::DatePicker => explore::date_picker(this, cx).await,
        StartWord::DatePick { mode, from, to } => {
            explore::date_pick(this, cx, *mode, *from, *to).await
        }
        StartWord::MapTool(tool) => explore::map_tool(this, cx, *tool).await,
        StartWord::MapBox {
            west,
            south,
            east,
            north,
        } => explore::map_box(this, cx, *west, *south, *east, *north).await,
        StartWord::MapCircle {
            longitude,
            latitude,
            metres,
        } => explore::map_circle(this, cx, *longitude, *latitude, *metres).await,
        StartWord::MapClearArea => explore::map_area(this, cx, None).await,
        StartWord::MapLines(at) => explore::map_lines(this, cx, *at).await,
        StartWord::Param { name, kind, text } => query::param(this, cx, name, *kind, text),
        StartWord::ExploreAddMenu => explore::explore_add_menu(this, cx).await,
        StartWord::ExploreAdd {
            equals,
            property,
            value,
        } => explore::explore_add(this, cx, *equals, property, value).await,
    }
}

/// The word `scroll:`: once the panels of the tab showing have their
/// content and have been drawn with it, scrolls the tab so panel `name` is in
/// view, then waits for the frame that shows it (issue #392).
async fn scroll_to(this: &WeakEntity<Shell>, cx: &mut AsyncWindowContext, name: &str) -> Outcome {
    let shown = update(this, cx, |shell, _, _| {
        shell.open_showing().ok_or(NO_DATABASE).map(|_| ())
    });
    if !matches!(shown, Outcome::Done) {
        return shown;
    }
    let settled = until(this, cx, |shell, _, cx| {
        shell
            .open_showing()
            .is_none_or(|id| shell.panels_settled(id, cx))
    })
    .await;
    if !settled {
        return Outcome::TimedOut;
    }
    // A frame drawn after the panels settled, so their places are final.
    if !next_frame(this, cx).await {
        return Outcome::TimedOut;
    }
    match this.update(cx, |shell, cx| shell.scroll_to_panel(name, cx)) {
        Ok(Ok(())) => {}
        Ok(Err(why)) => return Outcome::SkippedBecause(why),
        Err(_) => return Outcome::Skipped("the window is gone"),
    }
    next_frame(this, cx).await.into()
}

/// Asks for a frame and waits until the panels of the tab showing have been
/// drawn on it. True at once on a tab that has no panels to scroll to.
async fn next_frame(this: &WeakEntity<Shell>, cx: &mut AsyncWindowContext) -> bool {
    let Ok(before) = this.update(cx, |shell, cx| {
        cx.notify();
        shell.panel_frames()
    }) else {
        return false;
    };
    until(this, cx, |shell, _, cx| {
        let drawn = shell.panel_frames().is_none_or(|n| Some(n) != before);
        if !drawn {
            cx.notify();
        }
        drawn
    })
    .await
}

impl Shell {
    /// Debug aid for the start word `scroll:` (issue #392): scrolls the tab
    /// showing so its panel `name` is in view on the next frame. The names are
    /// each tab's own; a tab with none, or a name the tab does not have, is an
    /// error in words. One arm per tab that has panels to scroll to.
    pub(crate) fn scroll_to_panel(
        &mut self,
        name: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        match self.route.tab() {
            DatabaseTab::Operate => self.scroll_operate_to(name, cx),
            tab => Err(format!(
                "the {} tab has no panel named {name}; it has none to scroll to",
                tab.title()
            )),
        }
    }

    /// Whether the panels of the tab showing for database `id` that could
    /// move the others have their content.
    fn panels_settled(&mut self, id: DatabaseId, cx: &mut Context<Self>) -> bool {
        match self.route.tab() {
            DatabaseTab::Operate => self.operate_panels_settled(id, cx),
            _ => true,
        }
    }

    /// How many frames have drawn the panels of the tab showing; `None` on a
    /// tab with no panels to scroll to.
    fn panel_frames(&self) -> Option<u64> {
        match self.route.tab() {
            DatabaseTab::Operate => Some(self.operate_frames()),
            _ => None,
        }
    }
}

/// Why a word that needs a database did nothing.
const NO_DATABASE: &str = "no database is open and showing";

/// Runs `step` on the shell now: done, or skipped with its reason.
fn update(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    step: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) -> Result<(), &'static str>,
) -> Outcome {
    match this.update_in(cx, step) {
        Ok(Ok(())) => Outcome::Done,
        Ok(Err(why)) => Outcome::Skipped(why),
        Err(_) => Outcome::Skipped("the window is gone"),
    }
}

/// Loads `statement` into the Query editor of the database showing and runs
/// it as Run, Explain or Profile does, then waits for it to end.
async fn run_statement(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    kind: RunKind,
    statement: &str,
) -> Outcome {
    let mut sent = None;
    let started = update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        // A statement already in the editor keeps the Params rows, so a
        // `param:` word between two runs of it is used (issue #351).
        let loaded = shell
            .query
            .get(id)
            .is_some_and(|tab| tab.editor.read(cx).text() == statement);
        if !loaded {
            shell.open_in_query(id, statement.to_owned(), Params::new(), cx);
        }
        shell.run_query(id, kind, cx);
        let busy = shell.query.get(id).is_some_and(|tab| tab.is_busy(cx));
        if !busy {
            return Err("the statement was not sent; the Query tab's notice says why");
        }
        sent = Some(id);
        Ok(())
    });
    let Some(id) = sent else {
        return started;
    };
    until(this, cx, |shell, _, cx| {
        let idle = shell.query.get(id).is_none_or(|tab| !tab.is_busy(cx));
        let has_result = shell.route.workspace().get(id).is_none_or(|db| {
            db.query_failure().is_some() || !matches!(db.result(), ResultSlot::Empty)
        });
        idle && has_result
    })
    .await
    .into()
}

fn result_view(view: StartView) -> ResultView {
    match view {
        StartView::Graph => ResultView::Graph,
        StartView::Table => ResultView::Table,
        StartView::Plan => ResultView::Plan,
        StartView::Raw => ResultView::Raw,
    }
}

fn toolbar_popover(which: StartPopover) -> ToolbarPopover {
    match which {
        StartPopover::Namespace => ToolbarPopover::Namespace,
        StartPopover::Timeout => ToolbarPopover::Timeout,
        StartPopover::SafeMode => ToolbarPopover::SafeMode,
        StartPopover::RowLimit => ToolbarPopover::RowLimit,
    }
}

/// The word `palette`: the delayed check that the palette's keys open it over
/// the graph page. Debug builds only, as the check is.
#[cfg(debug_assertions)]
fn check_palette(shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
    shell.check_palette_over_page(window, cx);
}

#[cfg(not(debug_assertions))]
fn check_palette(_: &mut Shell, _: &mut Window, _: &mut Context<Shell>) {}
