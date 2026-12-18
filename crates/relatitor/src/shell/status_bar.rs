//! The status bar: a thin row along the bottom of the main window (ADR-0049).
//!
//! ```text
//! │ message, such as a settings notice                [Relate v1.6.0] │
//! ```
//!
//! The left holds one message, in the muted colour, with an icon and a word when
//! it carries a status tone (ADR-0018). A notice from the settings store, such as
//! the store being held by another process, comes first: while there is one, it
//! is the message, with the warning icon and tone, ahead of any message set with
//! [`StatusBar::set_global_message`] or for one database (issue #164).
//! The shell reads the notice from its store when it starts, after each save
//! and after a flush fails
//! ([`Shell::refresh_settings_notice`]), never while drawing. The right holds items, each a pill: the
//! engine version first, then what other issues add through [`StatusBar::add_item`]
//! (the `relate` CLI items of issue #88). An item may run a registered action when
//! clicked; the action is looked up in the action registry by id, so every click
//! runs something listed in the palette and `docs/design/cli-map.md` (ADR-0007).
//!
//! The bar is drawn in every scope and is [`STATUS_BAR_HEIGHT`] tall, a fixed
//! height that is not saved with the layout.

// A few item and message helpers are reserved for issue #137.
#![cfg_attr(not(test), allow(dead_code))]

use std::fmt;

use gpui::{Context, ElementId, SharedString, div, prelude::*, px};
use relatitor_core::cli::CliStatus;
use relatitor_core::settings::{SettingsNotice, SettingsStore};
use relatitor_core::shell::{DatabaseId, NoticeId, Route, STATUS_BAR_HEIGHT, SessionNotices};

use crate::icons::{Icon, icon};
use crate::theme::ActiveTheme;
use crate::typography::SMALL;
use crate::ui::pill::{Pill, PillTone};
use crate::ui::tooltip::Tooltip;

use super::Shell;
use super::chrome::engine_label;
use super::registry::registry;

/// The id of the engine version item, which every status bar starts with.
pub const ENGINE_ITEM: &str = "engine-version";

/// One item on the right of the status bar.
#[derive(Debug, Clone, PartialEq)]
pub struct StatusItem {
    /// A stable id, unique on the bar. Its pill's debug selector is
    /// `status-item-<id>`.
    pub id: &'static str,
    /// The words on the pill.
    pub label: SharedString,
    /// An icon before the words.
    pub icon: Option<Icon>,
    /// The id of a registered action that a click runs. None makes the item a
    /// label that takes no input.
    pub action: Option<&'static str>,
    detail: Option<SharedString>,
}

impl StatusItem {
    /// An item with `label` and no icon or action.
    pub fn new(id: &'static str, label: impl Into<SharedString>) -> Self {
        Self {
            id,
            label: label.into(),
            icon: None,
            action: None,
            detail: None,
        }
    }

    fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Runs the registered action `id` when the item is clicked.
    pub fn action(mut self, id: &'static str) -> Self {
        self.action = Some(id);
        self
    }
}

/// Why an item could not be added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatusItemError {
    /// The bar already has an item with this id.
    DuplicateId(&'static str),
    /// The item's action is not in the action registry.
    UnknownAction(&'static str),
}

impl fmt::Display for StatusItemError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StatusItemError::DuplicateId(id) => {
                write!(f, "the status bar already has an item {id}")
            }
            StatusItemError::UnknownAction(id) => {
                write!(f, "the status item's action {id} is not registered")
            }
        }
    }
}

impl std::error::Error for StatusItemError {}

/// The message on the left of the status bar. A status colour always comes with
/// an icon and words (ADR-0018).
#[derive(Debug, Clone, PartialEq)]
pub struct StatusMessage {
    pub text: SharedString,
    pub icon: Icon,
    pub tone: PillTone,
}

/// What the status bar shows. See the module documentation.
#[derive(Debug, Clone, PartialEq)]
pub struct StatusBar {
    notices: SessionNotices<StatusMessage>,
    settings_notice: Option<SettingsNotice>,
    items: Vec<StatusItem>,
}

impl Default for StatusBar {
    fn default() -> Self {
        Self::new()
    }
}

impl StatusBar {
    /// Relate 1.6.0 offers machine output for --version only. Both tool
    /// checks print prose even with global --json. A successful skill check
    /// can mean no skill was installed. Do not infer either status (ADR-0046).
    pub(super) fn cli(&mut self, status: Option<&CliStatus>) {
        for id in ["cli-version", "upgrade", "skill"] {
            self.remove_item(id);
        }
        let Some(status) = status else {
            self.items
                .push(StatusItem::new("cli-version", "Checking CLI…"));
            return;
        };
        let label = match status {
            CliStatus::Ready { version, .. } => format!("CLI v{version}"),
            CliStatus::Mismatch { found, .. } => format!("CLI v{found} · mismatch"),
            CliStatus::Unreadable { .. } => "CLI unreadable".into(),
            CliStatus::Missing => "CLI missing".into(),
        };
        self.items
            .push(StatusItem::new("cli-version", label).detail(status.message()));
        for (id, label, command) in [
            (
                "upgrade",
                "Upgrade status unknown",
                "relate upgrade --check",
            ),
            ("skill", "Skill status unknown", "relate skill check"),
        ] {
            let reason = match status {
                CliStatus::Ready { .. } => {
                    format!("No machine-readable status. Check in a terminal with {command}.")
                }
                _ => format!("A matching relate CLI is needed for {command}."),
            };
            self.items.push(StatusItem::new(id, label).detail(reason));
        }
    }

    /// A bar with no message and the engine version item.
    pub fn new() -> Self {
        Self {
            notices: SessionNotices::default(),
            settings_notice: None,
            items: vec![StatusItem::new(ENGINE_ITEM, engine_label())],
        }
    }

    /// Adds `item` at the right end, after checking its id is new and its action
    /// is registered.
    pub fn add_item(&mut self, item: StatusItem) -> Result<(), StatusItemError> {
        if self.items.iter().any(|each| each.id == item.id) {
            return Err(StatusItemError::DuplicateId(item.id));
        }
        if let Some(action) = item.action
            && registry().get(action).is_none()
        {
            return Err(StatusItemError::UnknownAction(action));
        }
        self.items.push(item);
        Ok(())
    }

    /// Removes the item with this id. Returns whether there was one.
    pub fn remove_item(&mut self, id: &str) -> bool {
        let before = self.items.len();
        self.items.retain(|item| item.id != id);
        self.items.len() != before
    }

    /// The items, left to right.
    pub fn items(&self) -> &[StatusItem] {
        &self.items
    }

    /// The latest message applicable to this route, behind any settings notice.
    pub fn message(&self, route: &Route) -> Option<&StatusMessage> {
        self.notices.message(route)
    }

    /// An app-wide event, such as rejecting a dropped path before opening a store.
    pub fn set_global_message(&mut self, message: Option<StatusMessage>) {
        self.notices.set_global(message);
    }

    pub(super) fn drop_for(&mut self, id: DatabaseId) {
        self.notices.drop_for(id);
    }

    /// The settings store's notice the bar shows, if any.
    pub fn settings_notice(&self) -> Option<&SettingsNotice> {
        self.settings_notice.as_ref()
    }

    /// Shows the settings store's `notice` on the left, ahead of any message, or
    /// clears it.
    pub fn set_settings_notice(&mut self, notice: Option<SettingsNotice>) {
        self.settings_notice = notice;
    }

    /// Settings notices take precedence in every scope.
    pub fn shown_message(&self, route: &Route) -> Option<StatusMessage> {
        match &self.settings_notice {
            Some(notice) => Some(StatusMessage::warning(notice.message())),
            None => self.message(route).cloned(),
        }
    }

    /// The bar.
    pub fn render(&self, route: &Route, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let message = self.shown_message(route).map(|message| {
            let colour = match message.tone {
                PillTone::Neutral => theme.muted,
                PillTone::Confirmed => theme.ok,
                PillTone::Warning => theme.warn,
                PillTone::Danger => theme.danger,
                PillTone::Accent => theme.accent,
            };
            div()
                .debug_selector(|| "status-message".into())
                .flex()
                .min_w_0()
                .items_center()
                .gap(px(6.))
                .text_color(colour)
                .child(icon(message.icon).size(px(12.)))
                .child(div().min_w_0().truncate().child(message.text))
        });
        let items = self.items.iter().map(item_element);
        SMALL
            .apply(div())
            .id("status-bar")
            .debug_selector(|| "status-bar".into())
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .h(px(STATUS_BAR_HEIGHT))
            .px(px(10.))
            .bg(theme.chrome)
            .border_t_1()
            .border_color(theme.line)
            .text_color(theme.muted)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .children(message),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .children(items),
            )
    }
}

impl StatusMessage {
    pub(super) fn warning(text: impl Into<String>) -> Self {
        Self {
            text: text.into().into(),
            icon: Icon::Warning,
            tone: PillTone::Warning,
        }
    }
}

impl Shell {
    /// Capture the operation before dispatching work. A later operation in
    /// the same database supersedes this one even when replies arrive out of order.
    pub(super) fn begin_notice(
        &mut self,
        id: DatabaseId,
        cx: &mut Context<Self>,
    ) -> Option<NoticeId> {
        let op = self.status.notices.begin(id, self.route.workspace())?;
        cx.notify();
        Some(op)
    }

    pub(super) fn set_notice(
        &mut self,
        op: NoticeId,
        message: Option<StatusMessage>,
        cx: &mut Context<Self>,
    ) {
        self.status.notices.set(op, message);
        cx.notify();
    }

    /// An immediate result, with no asynchronous work.
    pub(super) fn session_message(
        &mut self,
        id: DatabaseId,
        message: StatusMessage,
        cx: &mut Context<Self>,
    ) {
        if let Some(op) = self.begin_notice(id, cx) {
            self.set_notice(op, Some(message), cx);
        }
    }

    /// Reads the settings store's notice and shows it on the status bar, or
    /// clears it, redrawing only when it changed. With no store there is no
    /// notice. Reading the notice may read the store the first time, so this is
    /// called at moments the shell chooses, not while drawing.
    pub(crate) fn refresh_settings_notice(&mut self, cx: &mut Context<Self>) {
        if self.read_settings_notice() {
            cx.notify();
        }
    }

    /// Waits, off the UI thread, for the saves queued so far, then refreshes the
    /// notice. The store's thread gives up on a save after a few tries when
    /// another process holds the store, and leaves a notice that says so.
    pub(crate) fn refresh_settings_notice_after_save(&mut self, cx: &mut Context<Self>) {
        let Some(store) = self.persist.store.clone() else {
            return;
        };
        let written = cx.background_spawn(async move { store.flush() });
        cx.spawn(async move |this, cx| {
            // A failed flush leaves the notice that says why.
            written.await.ok();
            this.update(cx, |this, cx| this.refresh_settings_notice(cx))
                .ok();
        })
        .detach();
    }

    /// Puts the store's notice on the bar. Returns whether it changed.
    pub(super) fn read_settings_notice(&mut self) -> bool {
        let notice = self.persist.store.as_ref().and_then(SettingsStore::notice);
        if self.status.settings_notice() == notice.as_ref() {
            return false;
        }
        self.status.set_settings_notice(notice);
        true
    }
}

/// One item's pill, in a wrapper tests find as `status-item-<id>`.
fn item_element(item: &StatusItem) -> impl IntoElement + use<> {
    let id = item.id;
    let mut pill = Pill::new(
        ElementId::Name(format!("status-{id}").into()),
        item.label.clone(),
    );
    if let Some(each) = item.icon {
        pill = pill.icon(each);
    }
    let entry = item.action.and_then(|action| registry().get(action));
    if let Some(entry) = entry {
        let action = entry.id;
        pill = pill.on_click(move |_, window, cx| {
            if let Some(entry) = registry().get(action) {
                window.dispatch_action(entry.action(), cx);
            }
        });
    }
    div()
        .id(ElementId::Name(format!("status-item-{id}").into()))
        .debug_selector(move || format!("status-item-{id}"))
        .flex_none()
        .when_some(item.detail.clone(), |this, text| {
            this.tooltip(Tooltip::text(text, None))
        })
        .when_some(entry, |this, entry| {
            this.tooltip(Tooltip::text(
                entry.title,
                entry.primary_shortcut().map(|shortcut| shortcut.label),
            ))
        })
        .child(pill)
}

#[cfg(test)]
mod tests;
