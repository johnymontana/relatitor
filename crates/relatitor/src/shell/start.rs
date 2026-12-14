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

use std::time::Duration;

use gpui::{AsyncWindowContext, Context, WeakEntity, Window};
use relatitor_core::catalog::CatalogState;
use relatitor_core::explore::frame::{Availability, availability_in, filter_error_words};
use relatitor_core::graph::Selection;
use relatitor_core::graph::bridge::Layout;
use relatitor_core::query::RunKind;
use relatitor_core::session::Params;
use relatitor_core::shell::{
    DatabaseId, DatabaseTab, Mode, OpenState, PreferencesState, ResultSlot, Route, Scope, Selected,
    StartLayout, StartPopover, StartSelect, StartView, StartWord, Viewport, parse_start,
};

use super::Shell;
use super::tabs::query::sidebar::row_menu::RowMenu;
use super::tabs::query::{ResultView, ToolbarPopover, views::graph::show_selection};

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

/// Waits until the library has been read and the saved statements of the
/// database showing too, so that a library word can copy or run.
async fn library_ready(this: &WeakEntity<Shell>, cx: &mut AsyncWindowContext) -> bool {
    until(this, cx, |shell, _, _| {
        let Some(id) = shell.open_showing() else {
            return true;
        };
        let prefs = shell
            .route
            .workspace()
            .get(id)
            .is_some_and(|db| matches!(db.preferences(), PreferencesState::Loaded(_)));
        shell.library().loaded && prefs
    })
    .await
}

/// Opens the Save name field of the database showing, once its saved
/// statements have been read. False if it did not open in time.
async fn open_save_field(this: &WeakEntity<Shell>, cx: &mut AsyncWindowContext) -> bool {
    until(this, cx, |shell, window, cx| {
        let Some(id) = shell.open_showing() else {
            return false;
        };
        shell.start_saving(id, window, cx);
        shell
            .query
            .get(id)
            .is_some_and(|tab| tab.sidebar.editing.is_some())
    })
    .await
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
        StartWord::Open(path) => {
            let opened = this.update(cx, |shell, cx| {
                shell.open_database(relatitor_core::shell::DatabaseRef::from_path(path), cx)
            });
            let Ok(id) = opened else {
                return Outcome::Skipped("the window is gone");
            };
            until(this, cx, |shell, _, _| {
                shell
                    .route
                    .workspace()
                    .get(id)
                    .is_none_or(|db| db.state() != &OpenState::Opening)
            })
            .await
            .into()
        }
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
        StartWord::Select(select) => update(this, cx, |shell, _, cx| {
            let id = shell.open_showing().ok_or(NO_DATABASE)?;
            let selected = resolve(shell, id, select)?;
            show_selection(shell, id, Some(selected), cx);
            Ok(())
        }),
        StartWord::SelectMany(n) => select_many(this, cx, *n).await,
        StartWord::Style => update(this, cx, |shell, _, cx| {
            let id = shell.open_showing().ok_or(NO_DATABASE)?;
            let open = shell
                .query
                .get(id)
                .is_some_and(|tab| tab.views.graph.style_open());
            if !open {
                shell.toggle_style_panel(id, cx);
            }
            Ok(())
        }),
        StartWord::ColourBy { label, property } => {
            // The style changes only once the preferences are read.
            let loaded =
                until(this, cx, |shell, _, _| {
                    shell.open_showing().is_none_or(|id| {
                        shell.route.workspace().get(id).is_none_or(|db| {
                            matches!(db.preferences(), PreferencesState::Loaded(_))
                        })
                    })
                })
                .await;
            if !loaded {
                return Outcome::TimedOut;
            }
            update(this, cx, |shell, _, cx| {
                let id = shell.open_showing().ok_or(NO_DATABASE)?;
                let (label, property) = (label.clone(), property.clone());
                shell.change_preferences(
                    id,
                    move |p| p.graph_style.set_colour_by(&label, Some(property)),
                    cx,
                );
                Ok(())
            })
        }
        StartWord::SchemaProfile { label, property } => {
            let shown = update(this, cx, |shell, _, cx| {
                shell.open_showing().ok_or(NO_DATABASE)?;
                shell.route.select_tab(DatabaseTab::Schema);
                cx.notify();
                Ok(())
            });
            if !matches!(shown, Outcome::Done) {
                return shown;
            }
            // The rows are listed once the catalog has loaded.
            let listed = until(this, cx, |shell, _, _| {
                shell
                    .open_showing()
                    .is_none_or(|id| shell.schema_rows_listed(id))
            })
            .await;
            if !listed {
                return Outcome::TimedOut;
            }
            let mut started = None;
            let outcome = update(this, cx, |shell, _, cx| {
                let id = shell.open_showing().ok_or(NO_DATABASE)?;
                let at = shell.start_schema_profile(id, label, property, cx)?;
                started = Some((id, at));
                Ok(())
            });
            let Some((id, at)) = started else {
                return outcome;
            };
            let ended = until(this, cx, |shell, _, _| shell.schema_profile_ended(id)).await;
            // The row's words can be wider than the window: print them too.
            if let Ok(Some(words)) =
                this.read_with(cx, |shell, cx| shell.schema_found_words(id, at, cx))
            {
                eprintln!("relatitor: start: schema profile found: {words}");
            }
            ended.into()
        }
        StartWord::Expand => {
            let started = update(this, cx, |shell, _, cx| {
                let id = shell.open_showing().ok_or(NO_DATABASE)?;
                shell
                    .selected_node(id)
                    .ok_or("no single node is selected on the Query graph")?;
                shell.expand_selected(id, cx);
                Ok(())
            });
            if !matches!(started, Outcome::Done) {
                return started;
            }
            until(this, cx, |shell, _, cx| {
                shell.open_showing().is_none_or(|id| {
                    shell
                        .query
                        .get(id)
                        .is_none_or(|tab| tab.views.graph.expansion_ended(cx))
                })
            })
            .await
            .into()
        }
        StartWord::Hide(label) => update(this, cx, |shell, _, cx| {
            let id = shell.open_showing().ok_or(NO_DATABASE)?;
            shell.toggle_label_hidden(id, label, cx);
            Ok(())
        }),
        StartWord::Layout(layout) => update(this, cx, |shell, _, cx| {
            let id = shell.open_showing().ok_or(NO_DATABASE)?;
            match layout {
                StartLayout::Force => shell.set_graph_layout(id, Layout::ForceDirected, cx),
                StartLayout::Hierarchy => shell.set_graph_layout(id, Layout::Hierarchical, cx),
                StartLayout::Rerun => shell.relayout_graph(id, cx),
            }
            Ok(())
        }),
        StartWord::Zoom(scale) => zoom_graph(this, cx, *scale).await,
        StartWord::Viewport => match this.read_with(cx, |shell, _| {
            let id = shell.open_showing().ok_or(NO_DATABASE)?;
            let tab = shell.surfaces.tab_of(id).ok_or(NO_SURFACE)?;
            eprintln!(
                "relatitor: start: viewport: {}",
                viewport_words(tab, shell.surfaces.viewport(id, tab))
            );
            Ok(())
        }) {
            Ok(Ok(())) => Outcome::Done,
            Ok(Err(why)) => Outcome::Skipped(why),
            Err(_) => Outcome::Skipped("the window is gone"),
        },
        StartWord::Pin => update(this, cx, |shell, _, cx| {
            let id = shell.open_showing().ok_or(NO_DATABASE)?;
            shell.pin_result(id, cx);
            Ok(())
        }),
        StartWord::SaveQuery(name) => {
            if !open_save_field(this, cx).await {
                return Outcome::TimedOut;
            }
            update(this, cx, |shell, _, cx| {
                let id = shell.open_showing().ok_or(NO_DATABASE)?;
                let input = shell
                    .query
                    .get(id)
                    .map(|tab| tab.sidebar.name_input.clone())
                    .ok_or(NO_DATABASE)?;
                input.update(cx, |input, cx| input.set_text(name, cx));
                shell.submit_saved_name(id, cx);
                Ok(())
            })
        }
        StartWord::SaveField => {
            if open_save_field(this, cx).await {
                Outcome::Done
            } else {
                Outcome::TimedOut
            }
        }
        StartWord::LibraryCopy(name) => {
            if !library_ready(this, cx).await {
                return Outcome::TimedOut;
            }
            let before = this
                .read_with(cx, |shell, _| shell.library().queries.len())
                .unwrap_or(0);
            let outcome = update(this, cx, |shell, _, cx| {
                let id = shell.open_showing().ok_or(NO_DATABASE)?;
                shell.copy_saved_to_library(id, name, false, cx);
                Ok(())
            });
            let copied = this
                .read_with(cx, |shell, _| shell.library().queries.len() > before)
                .unwrap_or(false);
            match outcome {
                Outcome::Done if !copied => {
                    Outcome::Skipped("not copied; the Library section's notice says why")
                }
                other => other,
            }
        }
        StartWord::LibraryRun(name) => {
            if !library_ready(this, cx).await {
                return Outcome::TimedOut;
            }
            let mut sent = None;
            let outcome = update(this, cx, |shell, _, cx| {
                let id = shell.open_showing().ok_or(NO_DATABASE)?;
                shell.run_library_query(id, name, cx);
                if shell.library().check.is_none() {
                    return Err("nothing was checked; the Query tab's notice says why");
                }
                sent = Some(id);
                Ok(())
            });
            let Some(id) = sent else {
                return outcome;
            };
            // The check ends; a clean one goes on to run.
            let ended = until(this, cx, |shell, _, cx| {
                let checking = shell.library().is_checking();
                let idle = shell.query.get(id).is_none_or(|tab| !tab.is_busy(cx));
                !checking && idle
            })
            .await;
            if let Ok(Some(words)) = this.read_with(cx, |shell, _| {
                shell
                    .library()
                    .last_check
                    .as_ref()
                    .map(|outcome| outcome.words())
            }) {
                eprintln!("relatitor: start: library check: {words}");
            }
            ended.into()
        }
        StartWord::RowMenu { library, index } => {
            if !library_ready(this, cx).await {
                return Outcome::TimedOut;
            }
            let row = if *library {
                RowMenu::Library(*index)
            } else {
                RowMenu::Saved(*index)
            };
            update(this, cx, |shell, window, cx| {
                let id = shell.open_showing().ok_or(NO_DATABASE)?;
                shell.open_row_menu(id, row, window, cx);
                if shell.open_row_menu_of(id) == Some(row) {
                    Ok(())
                } else {
                    Err("there is no such row")
                }
            })
        }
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
        StartWord::SafeMode(on) => {
            let on = *on;
            let started = update(this, cx, |shell, _, cx| {
                let id = shell.open_showing().ok_or(NO_DATABASE)?;
                shell.set_query_safe_mode(id, on, cx);
                Ok(())
            });
            if !matches!(started, Outcome::Done) {
                return started;
            }
            // The store opens again with the new setting, off the UI thread.
            until(this, cx, |shell, _, cx| {
                shell.open_showing().is_none_or(|id| {
                    let idle = shell.query.get(id).is_none_or(|tab| !tab.is_busy(cx));
                    let set = shell
                        .route
                        .workspace()
                        .get(id)
                        .and_then(|db| db.session())
                        .is_none_or(|session| session.safe_mode() == on);
                    idle && set
                })
            })
            .await
            .into()
        }
        StartWord::OpenPalette => update(this, cx, |shell, window, cx| {
            shell.open_palette(window, cx);
            Ok(())
        }),
        StartWord::Search(text) => {
            let opened = update(this, cx, |shell, window, cx| {
                shell.open_palette(window, cx);
                shell
                    .search
                    .update(cx, |search, cx| search.set_text(text, cx));
                shell.palette_query_changed(cx);
                Ok(())
            });
            if !matches!(opened, Outcome::Done) {
                return opened;
            }
            let ended = until(this, cx, |shell, _, cx| {
                let nodes = shell.palette().node_search();
                nodes.is_settled(cx) && nodes.shown_for().is_some()
            })
            .await;
            if let Ok(Some(words)) = this.read_with(cx, |shell, _| {
                shell.palette().node_search().outcome().map(|outcome| {
                    if outcome.fallback {
                        format!("fallback, {} hits", outcome.hits.len())
                    } else {
                        format!(
                            "{} hits in {} labels",
                            outcome.hits.len(),
                            outcome.label_count()
                        )
                    }
                })
            }) {
                eprintln!("relatitor: start: search: {words}");
            }
            ended.into()
        }
        StartWord::PaletteCheck => update(this, cx, |shell, window, cx| {
            check_palette(shell, window, cx);
            Ok(())
        }),
        StartWord::About => update(this, cx, |shell, _, cx| {
            // In pages::settings, About immediately precedes the keyboard shortcuts.
            const ABOUT_ITEM: usize = 4;
            shell.navigate(cx, Route::show_settings);
            shell
                .palette
                .settings_scroll()
                .scroll_to_top_of_item(ABOUT_ITEM);
            Ok(())
        }),
        StartWord::Shortcuts => update(this, cx, |shell, _, cx| {
            shell.show_shortcuts(cx);
            Ok(())
        }),
        StartWord::Live => {
            let started = update(this, cx, |shell, _, cx| {
                let db = shell.route.workspace().active().ok_or(NO_DATABASE)?;
                if db.mode() == Mode::ReadOnlyLive {
                    return Ok(());
                }
                if !super::open::can_follow_live(&shell.route) {
                    return Err("the store showing is not an open directory store");
                }
                shell.toggle_live(cx);
                Ok(())
            });
            if !matches!(started, Outcome::Done) {
                return started;
            }
            until(this, cx, |shell, _, _| {
                shell
                    .route
                    .workspace()
                    .active()
                    .is_none_or(|db| db.mode() == Mode::ReadOnlyLive)
            })
            .await
            .into()
        }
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
        StartWord::Backup(target) => {
            let mut started = None;
            let outcome = update(this, cx, |shell, _, cx| {
                let id = shell.open_showing().ok_or(NO_DATABASE)?;
                shell.route.select_tab(DatabaseTab::Operate);
                cx.notify();
                if !shell.start_backup(id, target, cx) {
                    return Err("the copy did not start; the panel's notice says why");
                }
                started = Some(id);
                Ok(())
            });
            let Some(id) = started else {
                return outcome;
            };
            let ended = until(this, cx, |shell, _, _| shell.backup_ended(id)).await;
            if let Ok(Some(words)) = this.read_with(cx, |shell, _| shell.backup_outcome_words(id)) {
                eprintln!("relatitor: start: backup: {words}");
            }
            ended.into()
        }
        StartWord::ServePort { surface, port } => update(this, cx, |shell, _, cx| {
            let id = shell.open_showing().ok_or(NO_DATABASE)?;
            shell.route.select_tab(DatabaseTab::Operate);
            shell.set_serve_port(id, *surface, *port, cx);
            Ok(())
        }),
        StartWord::ServeStart(mode) => serve_start(this, cx, *mode).await,
        StartWord::ServeStop => {
            let mut stopping = None;
            let outcome = update(this, cx, |shell, _, cx| {
                let id = shell.open_showing().ok_or(NO_DATABASE)?;
                if !shell.stop_serving(id, cx) {
                    return Err("nothing is being served");
                }
                stopping = Some(id);
                Ok(())
            });
            let Some(id) = stopping else {
                return outcome;
            };
            let ended = until(this, cx, |shell, _, _| shell.serve_settled(id)).await;
            if let Ok(Some(words)) = this.read_with(cx, |shell, _| shell.serve_status_words(id)) {
                eprintln!("relatitor: start: serve: {words}");
            }
            ended.into()
        }
        StartWord::Similar => {
            // The button is on once the catalog has its indexes.
            let mut sent = None;
            let ready = until(this, cx, |shell, _, cx| {
                let Some(id) = shell.open_showing() else {
                    return true;
                };
                shell.find_similar_selected(cx);
                let started = shell.similar.get(id).is_some();
                if started {
                    sent = Some(id);
                }
                started
            })
            .await;
            let Some(id) = sent else {
                return if ready {
                    Outcome::Skipped(NO_DATABASE)
                } else {
                    Outcome::Skipped("no node with a vector index is selected")
                };
            };
            until(this, cx, |shell, _, cx| {
                shell.similar.get(id).is_none_or(|state| !state.is_busy(cx))
            })
            .await
            .into()
        }
        StartWord::Lens(lens) => {
            let lens = *lens;
            let shown = show_explore(this, cx).await;
            if !matches!(shown, Outcome::Done) {
                return shown;
            }
            // A lens is offered or not once the data is checked.
            let checked = until(this, cx, |shell, _, _| {
                shell.open_showing().is_none_or(|id| {
                    availability_in(&shell.explore_lenses(id), lens) != Availability::Checking
                })
            })
            .await;
            if !checked {
                return Outcome::TimedOut;
            }
            update(this, cx, |shell, _, cx| {
                let id = shell.open_showing().ok_or(NO_DATABASE)?;
                if shell.select_lens(id, lens, cx) {
                    Ok(())
                } else {
                    Err("the data does not support that lens")
                }
            })
        }
        StartWord::LensSelect(n) => {
            let n = *n;
            // The lens showing reads first.
            let read = until(this, cx, |shell, _, cx| {
                shell
                    .open_showing()
                    .is_none_or(|id| shell.explore_lens_settled(id, cx))
            })
            .await;
            if !read {
                return Outcome::TimedOut;
            }
            update(this, cx, |shell, _, cx| {
                let id = shell.open_showing().ok_or(NO_DATABASE)?;
                shell.select_lens_node(id, n, cx)
            })
        }
        StartWord::FilterLabel(label) => {
            let shown = show_explore(this, cx).await;
            if !matches!(shown, Outcome::Done) {
                return shown;
            }
            // The label is checked against the catalog.
            let loaded = until(this, cx, |shell, _, _| {
                shell.open_showing().is_none_or(|id| {
                    shell.route.workspace().get(id).is_none_or(|db| {
                        matches!(
                            db.catalog(),
                            CatalogState::Loaded(_) | CatalogState::Failed { .. }
                        )
                    })
                })
            })
            .await;
            if !loaded {
                return Outcome::TimedOut;
            }
            update(this, cx, |shell, _, cx| {
                let id = shell.open_showing().ok_or(NO_DATABASE)?;
                let known = shell.route.workspace().get(id).is_some_and(|db| {
                    matches!(db.catalog(), CatalogState::Loaded(c) if c.label(label).is_some())
                });
                if !known {
                    return Err("the database has no such label");
                }
                shell.set_explore_label(id, label, cx);
                Ok(())
            })
        }
        StartWord::FilterText { property, text } => update(this, cx, |shell, _, cx| {
            let id = shell.open_showing().ok_or(NO_DATABASE)?;
            shell.set_explore_text(id, property, text, cx)
        }),
        StartWord::TimeProperty(name) => {
            let shown = show_explore(this, cx).await;
            if !matches!(shown, Outcome::Done) {
                return shown;
            }
            let checked = until(this, cx, |shell, _, _| {
                shell
                    .open_showing()
                    .is_none_or(|id| shell.explore_profile_settled(id))
            })
            .await;
            if !checked {
                return Outcome::TimedOut;
            }
            update(this, cx, |shell, _, cx| {
                let id = shell.open_showing().ok_or(NO_DATABASE)?;
                shell.set_time_property_named(id, name, cx)
            })
        }
        StartWord::TimeYear(year) => {
            let outcome = update(this, cx, |shell, _, cx| {
                let id = shell.open_showing().ok_or(NO_DATABASE)?;
                shell.set_time_year(id, *year, cx);
                Ok(())
            });
            if matches!(outcome, Outcome::Done) {
                print_time(this, cx).await
            } else {
                outcome
            }
        }
        StartWord::TimeGrain(grain) => update(this, cx, |shell, _, cx| {
            let id = shell.open_showing().ok_or(NO_DATABASE)?;
            shell.set_time_grain(id, *grain, cx);
            Ok(())
        }),
        StartWord::TimeSelect { from, to } => {
            // The lens settles its property once it has drawn.
            let ready = until(this, cx, |shell, _, _| {
                shell.open_showing().is_none_or(|id| {
                    shell
                        .time_lens(id)
                        .is_some_and(|lens| lens.state.property.is_some())
                })
            })
            .await;
            if !ready {
                return Outcome::Skipped("the Time lens shows no date property");
            }
            let outcome = update(this, cx, |shell, _, cx| {
                let id = shell.open_showing().ok_or(NO_DATABASE)?;
                shell.time_select_days(id, *from, *to, cx)
            });
            if matches!(outcome, Outcome::Done) {
                print_time(this, cx).await
            } else {
                outcome
            }
        }
        StartWord::ShowCypher => {
            let shown = show_explore(this, cx).await;
            if !matches!(shown, Outcome::Done) {
                return shown;
            }
            let mut words = None;
            let outcome = update(this, cx, |shell, _, cx| {
                let id = shell.open_showing().ok_or(NO_DATABASE)?;
                words = Some(match shell.open_show_cypher(id, cx) {
                    None => "no label is chosen".to_owned(),
                    Some(Ok(compiled)) => format!(
                        "{} ({} parameters)",
                        compiled.statement.lines().next().unwrap_or_default(),
                        compiled.params.len()
                    ),
                    Some(Err(err)) => filter_error_words(&err),
                });
                Ok(())
            });
            if let Some(words) = words {
                eprintln!("relatitor: start: show cypher: {words}");
            }
            outcome
        }
        StartWord::MapProperty { label, property } => {
            let shown = show_explore(this, cx).await;
            if !matches!(shown, Outcome::Done) {
                return shown;
            }
            let checked = until(this, cx, |shell, _, _| {
                shell
                    .open_showing()
                    .is_none_or(|id| shell.explore_profile_settled(id))
            })
            .await;
            if !checked {
                return Outcome::TimedOut;
            }
            let chosen = update(this, cx, |shell, _, cx| {
                let id = shell.open_showing().ok_or(NO_DATABASE)?;
                if !shell.select_lens(id, relatitor_core::settings::Lens::Map, cx) {
                    return Err("the data does not support the Map lens");
                }
                shell.set_map_property(id, label, property, cx)
            });
            if !matches!(chosen, Outcome::Done) {
                return chosen;
            }
            map_settled(this, cx).await
        }
        StartWord::MapSelect(at) => {
            let at = *at;
            let settled = map_settled(this, cx).await;
            if !matches!(settled, Outcome::Done) {
                return settled;
            }
            let mut words = None;
            let outcome = update(this, cx, |shell, _, cx| {
                let id = shell.open_showing().ok_or(NO_DATABASE)?;
                shell
                    .select_map_place(id, at, cx)
                    .ok_or("the Map lens has fewer places")?;
                words = shell.map_places(id).get(at).map(|p| p.caption.clone());
                Ok(())
            });
            if let Some(words) = words {
                eprintln!("relatitor: start: map: selected {words}");
            }
            outcome
        }
        StartWord::InspectorOpenQuery => {
            let mut words = None;
            let outcome = update(this, cx, |shell, _, cx| {
                let id = shell.open_showing().ok_or(NO_DATABASE)?;
                shell.inspector_open_in_query(cx);
                let tab = shell
                    .query
                    .get(id)
                    .ok_or("the inspector shows no node or relationship")?;
                let params: Vec<String> = tab
                    .params
                    .to_rows(cx)
                    .into_iter()
                    .map(|row| format!("${} = {}", row.name, row.text))
                    .collect();
                words = Some(format!(
                    "{} ({})",
                    tab.editor.read(cx).text(),
                    params.join(", ")
                ));
                Ok(())
            });
            if let Some(words) = words {
                eprintln!("relatitor: start: open in query: {words}");
            }
            outcome
        }
        StartWord::SearchHit(n) => search_hit(this, cx, *n).await,
        StartWord::TimeGap => {
            // The months come after the years and the days of the year shown.
            let read = until(this, cx, |shell, _, _| {
                shell.open_showing().is_none_or(|id| {
                    shell.time_gaps(id).is_some()
                        || shell
                            .time_lens(id)
                            .is_none_or(|lens| lens.state.failure().is_some())
                })
            })
            .await;
            if !read {
                return Outcome::TimedOut;
            }
            let mut words = None;
            let outcome = update(this, cx, |shell, _, cx| {
                let id = shell.open_showing().ok_or(NO_DATABASE)?;
                if shell.time_gaps(id).is_none() {
                    return Err("the Time lens has not read its months");
                }
                words = Some(
                    shell
                        .time_show_gap(id, cx)
                        .map_or_else(|| "no gap".to_owned(), |w| format!("gap: {w}")),
                );
                Ok(())
            });
            if let Some(words) = words {
                eprintln!("relatitor: start: time: {words}");
            }
            outcome
        }
        StartWord::DatePicker => {
            let shown = show_explore(this, cx).await;
            if !matches!(shown, Outcome::Done) {
                return shown;
            }
            let checked = until(this, cx, |shell, _, _| {
                shell
                    .open_showing()
                    .is_none_or(|id| shell.explore_profile_settled(id))
            })
            .await;
            if !checked {
                return Outcome::TimedOut;
            }
            let mut why = None;
            let outcome = update(this, cx, |shell, _, cx| {
                let id = shell.open_showing().ok_or(NO_DATABASE)?;
                if let Err(reason) = shell.open_explore_dates(id, cx) {
                    why = Some(reason);
                }
                Ok(())
            });
            match why {
                Some(why) => {
                    eprintln!("relatitor: start: dates: the date control is disabled: {why}");
                    Outcome::Skipped("the date control is disabled")
                }
                None => outcome,
            }
        }
        StartWord::DatePick { mode, from, to } => {
            let (mode, from, to) = (*mode, *from, *to);
            let shown = show_explore(this, cx).await;
            if !matches!(shown, Outcome::Done) {
                return shown;
            }
            let checked = until(this, cx, |shell, _, _| {
                shell
                    .open_showing()
                    .is_none_or(|id| shell.explore_profile_settled(id))
            })
            .await;
            if !checked {
                return Outcome::TimedOut;
            }
            let mut why = None;
            let outcome = update(this, cx, |shell, _, cx| {
                let id = shell.open_showing().ok_or(NO_DATABASE)?;
                if let Err(reason) = shell.date_pick(id, mode, from, to, cx) {
                    why = Some(reason);
                }
                Ok(())
            });
            if let Some(why) = why {
                eprintln!("relatitor: start: dates: nothing was chosen: {why}");
                return Outcome::Skipped("the date picker could not choose");
            }
            if !matches!(outcome, Outcome::Done) {
                return outcome;
            }
            if let Ok(words) = this.read_with(cx, |shell, _| {
                shell
                    .open_showing()
                    .and_then(|id| shell.explore_dates_words(id))
            }) {
                eprintln!(
                    "relatitor: start: dates: {}",
                    words.unwrap_or_else(|| "no range is set".to_owned())
                );
            }
            Outcome::Done
        }
        StartWord::MapTool(tool) => {
            let tool = match tool {
                relatitor_core::shell::StartMapTool::Select => crate::ui::map::MapTool::Select,
                relatitor_core::shell::StartMapTool::Box => crate::ui::map::MapTool::Box,
                relatitor_core::shell::StartMapTool::Circle => crate::ui::map::MapTool::Circle,
            };
            let settled = map_settled(this, cx).await;
            if !matches!(settled, Outcome::Done) {
                return settled;
            }
            update(this, cx, |shell, _, cx| {
                let id = shell.open_showing().ok_or(NO_DATABASE)?;
                shell.set_map_tool(id, tool, cx);
                Ok(())
            })
        }
        StartWord::MapBox {
            west,
            south,
            east,
            north,
        } => {
            let shape = relatitor_core::explore::area::Shape::Box(
                relatitor_core::basemap::projection::GeoBox::new(*west, *south, *east, *north),
            );
            map_area(this, cx, Some(shape)).await
        }
        StartWord::MapCircle {
            longitude,
            latitude,
            metres,
        } => {
            let shape = relatitor_core::explore::area::Shape::Circle {
                centre: relatitor_core::basemap::projection::LonLat::new(*longitude, *latitude),
                metres: *metres,
            };
            map_area(this, cx, Some(shape)).await
        }
        StartWord::MapClearArea => map_area(this, cx, None).await,
        StartWord::MapLines(at) => {
            let at = *at;
            let settled = map_settled(this, cx).await;
            if !matches!(settled, Outcome::Done) {
                return settled;
            }
            let read = until(this, cx, |shell, _, _| {
                shell
                    .open_showing()
                    .is_none_or(|id| shell.map_line_paths_read(id))
            })
            .await;
            if !read {
                return Outcome::TimedOut;
            }
            let chosen = update(this, cx, |shell, _, cx| {
                let id = shell.open_showing().ok_or(NO_DATABASE)?;
                shell.choose_map_lines(id, at, cx).map(|_| ())
            });
            if !matches!(chosen, Outcome::Done) {
                return chosen;
            }
            let drawn = until(this, cx, |shell, _, cx| {
                shell
                    .open_showing()
                    .is_none_or(|id| shell.map_lines_settled(id, cx))
            })
            .await;
            if !drawn {
                return Outcome::TimedOut;
            }
            if let Ok(Some(words)) = this.read_with(cx, |shell, _| {
                shell
                    .open_showing()
                    .and_then(|id| shell.map_lines_summary(id))
            }) {
                eprintln!("relatitor: start: map: lines: {words}");
            }
            Outcome::Done
        }
        StartWord::Param { name, kind, text } => update(this, cx, |shell, _, cx| {
            let id = shell.open_showing().ok_or(NO_DATABASE)?;
            let tab = shell
                .query
                .get_mut(id)
                .ok_or("the Query tab is not ready")?;
            let row = relatitor_core::query::ParamRow {
                name: name.clone(),
                kind: *kind,
                text: text.clone(),
            };
            let mut rows = tab.params.to_rows(cx);
            rows.retain(|old| old.clean_name() != row.clean_name());
            rows.push(row);
            tab.params.set_rows(&rows, cx);
            tab.params.set_open(true);
            cx.notify();
            eprintln!(
                "relatitor: start: param: ${} = {text} ({})",
                name.trim().trim_start_matches('$'),
                kind.title()
            );
            Ok(())
        }),
        StartWord::ExploreAddMenu => {
            let checked = explore_checked(this, cx).await;
            if !matches!(checked, Outcome::Done) {
                return checked;
            }
            update(this, cx, |shell, _, cx| {
                let id = shell.open_showing().ok_or(NO_DATABASE)?;
                shell.open_add_condition(id, cx)
            })
        }
        StartWord::ExploreAdd {
            equals,
            property,
            value,
        } => {
            let checked = explore_checked(this, cx).await;
            if !matches!(checked, Outcome::Done) {
                return checked;
            }
            update(this, cx, |shell, _, cx| {
                let id = shell.open_showing().ok_or(NO_DATABASE)?;
                let added = if *equals {
                    shell.add_explore_equals(id, property, value, cx)
                } else {
                    shell.add_explore_text(id, property, value, cx)
                };
                added.map_err(|why| {
                    eprintln!("relatitor: start: explore-add: not added: {why}");
                    "the condition was not added"
                })
            })
        }
    }
}

/// Shows the Explore tab and waits until its type profile has been read.
async fn explore_checked(this: &WeakEntity<Shell>, cx: &mut AsyncWindowContext) -> Outcome {
    let shown = show_explore(this, cx).await;
    if !matches!(shown, Outcome::Done) {
        return shown;
    }
    let checked = until(this, cx, |shell, _, _| {
        shell
            .open_showing()
            .is_none_or(|id| shell.explore_profile_settled(id))
    })
    .await;
    if checked {
        Outcome::Done
    } else {
        Outcome::TimedOut
    }
}

/// The word `search-hit:<n>`: chooses the n-th node hit, in the order the
/// palette lists them, of the last `search:`, as Enter does, then waits
/// until the Explore tab's Graph lens has read for it and prints where the
/// node is.
async fn search_hit(this: &WeakEntity<Shell>, cx: &mut AsyncWindowContext, n: usize) -> Outcome {
    let mut chosen = None;
    let outcome = update(this, cx, |shell, window, cx| {
        let nodes = shell.palette().node_search();
        let db = nodes
            .shown_db()
            .ok_or("no search has ended: use search: first")?;
        let hit = nodes
            .rows()
            .iter()
            .filter_map(|row| match row {
                super::palette::NodeRow::Hit { hit } => nodes.hit(*hit),
                _ => None,
            })
            .nth(n)
            .ok_or("the search has fewer hits")?;
        let (node, label, caption) = (hit.element_id(), hit.label.clone(), hit.caption.clone());
        shell.close_palette(window, cx);
        shell.open_search_hit(db, &node, &label, cx);
        chosen = Some((db, node, label, caption));
        Ok(())
    });
    let Some((db, node, label, caption)) = chosen else {
        return outcome;
    };
    let shown = until(this, cx, |shell, _, cx| {
        shell.explore_lens_settled(db, cx)
            && shell
                .route
                .workspace()
                .get(db)
                .and_then(|d| d.graph(DatabaseTab::Explore))
                .is_some_and(|m| m.nodes().iter().any(|n| n.id == node))
    })
    .await;
    if !shown {
        return Outcome::TimedOut;
    }
    if let Ok((added, focused)) = this.read_with(cx, |shell, _| {
        (
            shell.explore_graph_added(db),
            shell.explore_graph_focus_requested(db) == Some(node.as_str()),
        )
    }) {
        let place = if added { "added" } else { "in sample" };
        // The lens asked the surface to bring the node into view (issue #436).
        let focused = if focused { ", focused" } else { "" };
        eprintln!(
            "relatitor: start: search hit: {label} {caption} on the Graph lens ({place}{focused})"
        );
    }
    Outcome::Done
}

/// The words `map-box`, `map-circle` and `map-clear-area`: once the Map lens
/// has read its places, sets the area as a finished drag does (or clears it,
/// as Clear area does), waits for the places of the new filter and prints
/// `relatitor: start: map: area: <n> places, <ms> ms`.
async fn map_area(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    shape: Option<relatitor_core::explore::area::Shape>,
) -> Outcome {
    let settled = map_settled(this, cx).await;
    if !matches!(settled, Outcome::Done) {
        return settled;
    }
    let set = update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        match shape {
            Some(shape) => shell.map_area_changed(id, shape, cx),
            None => {
                shell.clear_map_area(id, cx);
                Ok(())
            }
        }
    });
    if !matches!(set, Outcome::Done) {
        return set;
    }
    let read = until(this, cx, |shell, _, cx| {
        shell
            .open_showing()
            .is_none_or(|id| shell.map_area_settled(id, cx))
    })
    .await;
    if !read {
        return Outcome::TimedOut;
    }
    if let Ok(Some(words)) = this.read_with(cx, |shell, _| {
        shell
            .open_showing()
            .and_then(|id| shell.map_area_summary(id))
    }) {
        eprintln!("relatitor: start: map: area: {words}");
    }
    Outcome::Done
}

/// Waits until the Map lens of the database showing has read its places,
/// then prints what its bar says.
async fn map_settled(this: &WeakEntity<Shell>, cx: &mut AsyncWindowContext) -> Outcome {
    let showing = update(this, cx, |shell, _, _| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        match shell.explore_frame(id).map(|f| f.lens) {
            Some(relatitor_core::settings::Lens::Map) => Ok(()),
            _ => Err("the Map lens is not showing"),
        }
    });
    if !matches!(showing, Outcome::Done) {
        return showing;
    }
    let settled = until(this, cx, |shell, _, cx| {
        shell
            .open_showing()
            .is_none_or(|id| shell.map_settled(id, cx))
    })
    .await;
    if !settled {
        return Outcome::TimedOut;
    }
    if let Ok(Some(words)) = this.read_with(cx, |shell, _| {
        shell.open_showing().and_then(|id| shell.map_summary(id))
    }) {
        eprintln!("relatitor: start: map: {words}");
    }
    Outcome::Done
}

/// The word `serve-start`: starts serving the database showing, then waits
/// until it answers or fails and prints which. It runs only when secrets are
/// kept in memory (`RELATITOR_SECRETS=memory`), so a start word never touches
/// the keychain. The credential is never printed.
async fn serve_start(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    mode: relatitor_core::serve::ServeMode,
) -> Outcome {
    let mut showing = None;
    let outcome = update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        let memory = cx
            .try_global::<crate::services::AppSecrets>()
            .is_some_and(|secrets| secrets.memory);
        if !memory {
            return Err("secrets are not kept in memory: run with RELATITOR_SECRETS=memory");
        }
        shell.route.select_tab(DatabaseTab::Operate);
        showing = Some(id);
        Ok(())
    });
    let Some(id) = showing else {
        return outcome;
    };
    if !until(this, cx, |shell, _, cx| shell.serve_cli_settled(id, cx)).await {
        return Outcome::TimedOut;
    }
    let started = this.update(cx, |shell, cx| shell.start_serving(id, mode, cx));
    match started {
        Ok(Ok(())) => {}
        Ok(Err(why)) => {
            eprintln!("relatitor: start: serve: not started: {why}");
            return Outcome::Skipped("serving did not start; the panel's notice says why");
        }
        Err(_) => return Outcome::Skipped("the window is gone"),
    }
    let settled = until(this, cx, |shell, _, _| shell.serve_settled(id)).await;
    let words = this
        .read_with(cx, |shell, _| {
            shell
                .serve_running_ports(id)
                .map(|ports| format!("running on 127.0.0.1:{ports}"))
                .or_else(|| shell.serve_status_words(id))
        })
        .ok()
        .flatten();
    if let Some(words) = words {
        eprintln!("relatitor: start: serve: {words}");
    }
    settled.into()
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

/// Shows the Explore tab of the database showing, and waits until it has
/// drawn once, so its state is there.
async fn show_explore(this: &WeakEntity<Shell>, cx: &mut AsyncWindowContext) -> Outcome {
    let shown = update(this, cx, |shell, _, cx| {
        shell.open_showing().ok_or(NO_DATABASE)?;
        shell.route.select_tab(DatabaseTab::Explore);
        cx.notify();
        Ok(())
    });
    if !matches!(shown, Outcome::Done) {
        return shown;
    }
    until(this, cx, |shell, _, _| {
        shell
            .open_showing()
            .is_none_or(|id| shell.explore.get(id).is_some())
    })
    .await
    .into()
}

/// Why a word that needs a database did nothing.
const NO_DATABASE: &str = "no database is open and showing";

/// Waits for the Time lens's counts and prints what it shows.
async fn print_time(this: &WeakEntity<Shell>, cx: &mut AsyncWindowContext) -> Outcome {
    let mut words = None;
    let read = until(this, cx, |shell, _, _| {
        let Some(id) = shell.open_showing() else {
            return true;
        };
        words = shell.time_status_words(id);
        words.is_some()
    })
    .await;
    if let Some(words) = words {
        eprintln!("relatitor: start: time: {words}");
    }
    read.into()
}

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

/// Why a graph word did nothing: the database showing has no graph surface.
const NO_SURFACE: &str = "the database showing has no graph surface; show a graph first";

/// Zooms the graph surface of the database showing to `scale`, waits until the
/// page reports its viewport for the tab whose graph it holds, and prints it
/// (issue #165).
async fn zoom_graph(this: &WeakEntity<Shell>, cx: &mut AsyncWindowContext, scale: f64) -> Outcome {
    let sent = this.update(cx, |shell, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        let tab = shell.surfaces.tab_of(id).ok_or(NO_SURFACE)?;
        let before = shell.surfaces.viewport(id, tab);
        let surface = shell.surfaces.get(id).ok_or(NO_SURFACE)?.clone();
        surface.update(cx, |surface, _| surface.zoom(scale));
        Ok((id, tab, before))
    });
    let (id, tab, before) = match sent {
        Ok(Ok(sent)) => sent,
        Ok(Err(why)) => return Outcome::Skipped(why),
        Err(_) => return Outcome::Skipped("the window is gone"),
    };
    // The page reports once the zoom has rested; NVL may hold the zoom to its
    // limits, so any new report ends the wait.
    let reported = until(this, cx, |shell, _, _| {
        let now = shell.surfaces.viewport(id, tab);
        now.is_some_and(|v| (v.zoom - scale).abs() < 1e-9) || (now.is_some() && now != before)
    })
    .await;
    if !reported {
        return Outcome::TimedOut;
    }
    let now = this
        .read_with(cx, |shell, _| shell.surfaces.viewport(id, tab))
        .ok()
        .flatten();
    eprintln!("relatitor: start: viewport: {}", viewport_words(tab, now));
    Outcome::Done
}

/// A tab's viewport as the start words print it.
fn viewport_words(tab: DatabaseTab, viewport: Option<Viewport>) -> String {
    let tab = tab.title();
    match viewport {
        Some(v) => format!("{tab} zoom={:.3} pan={:.1},{:.1}", v.zoom, v.pan_x, v.pan_y),
        None => format!("{tab} none reported"),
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
        let has_result = shell
            .route
            .workspace()
            .get(id)
            .is_none_or(|db| !matches!(db.result(), ResultSlot::Empty));
        idle && has_result
    })
    .await
    .into()
}

/// A box selection of the first `n` nodes of the graph showing (issue #434).
async fn select_many(this: &WeakEntity<Shell>, cx: &mut AsyncWindowContext, n: usize) -> Outcome {
    let ready = until(this, cx, |shell, _, cx| {
        shell
            .open_showing()
            .is_none_or(|id| match shell.route.tab() {
                DatabaseTab::Explore => shell.explore_lens_settled(id, cx),
                DatabaseTab::Overview => shell.overview.get(id).is_some_and(|tab| !tab.is_busy(cx)),
                _ => true,
            })
    })
    .await;
    if !ready {
        return Outcome::TimedOut;
    }
    update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        let tab = shell.route.tab();
        let graph = shell
            .route
            .workspace()
            .get(id)
            .filter(|db| shell.route.scope() == Scope::Database && db.draws_graph())
            .and_then(|db| db.graph(tab))
            .ok_or("the tab showing has no graph")?;
        let nodes = graph.nodes().get(..n).ok_or("the graph has fewer nodes")?;
        let selection = Selection::of_nodes(nodes.iter().map(|node| node.id.clone()));
        // A real box has already drawn its selection before reporting it.
        if shell.surfaces.tab_of(id) == Some(tab)
            && let Some(surface) = shell.surfaces.get(id)
        {
            surface.update(cx, |surface, _| surface.select(selection.clone()));
        }
        shell.record_page_selection(id, tab, selection, cx);
        Ok(())
    })
}

/// The element a `select:` word names, from database `id`'s Query graph.
fn resolve(shell: &Shell, id: DatabaseId, select: &StartSelect) -> Result<Selected, &'static str> {
    let graph = || {
        shell
            .route
            .workspace()
            .get(id)
            .and_then(|db| db.graph(DatabaseTab::Query))
            .ok_or("the Query tab has no graph")
    };
    Ok(match select {
        StartSelect::Node(at) => Selected::Node(
            graph()?
                .nodes()
                .get(*at)
                .ok_or("the Query graph has fewer nodes")?
                .id
                .clone(),
        ),
        StartSelect::Relationship(at) => Selected::Relationship(
            graph()?
                .relationships()
                .get(*at)
                .ok_or("the Query graph has fewer relationships")?
                .id
                .clone(),
        ),
        StartSelect::Label(label) => Selected::Label(label.clone()),
        StartSelect::Type(rel_type) => Selected::RelationshipType(rel_type.clone()),
    })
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
