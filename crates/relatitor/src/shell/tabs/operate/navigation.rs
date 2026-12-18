//! Section jumps without replacing the forms in the scroll view (#720).
use std::{cell::Cell, rc::Rc};

use gpui::{
    Context, Div, Entity, FocusHandle, Focusable as _, Pixels, ScrollHandle, Stateful, Window,
    actions, div, prelude::*, px,
};
use relatitor_core::operate::navigation::Target;
use relatitor_core::shell::{DatabaseId, DatabaseTab, Mode, OpenState, Scope};

use super::{OperateTabs, Section};
use crate::{
    icons::Icon,
    shell::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError, Shell, keys},
    theme::ActiveTheme,
    typography::SMALL,
    ui::{
        button::Button,
        popover::{Popover, popover_panel},
        search_field::SearchField,
        tab_bar::{Tab, TabBar, TabBarKind},
        text_input::{InputEvent, TextInput},
    },
};

actions!(operate, [JumpToSection]);

const SHORTCUT: &str = keys("⇧⌘O", "Ctrl+Shift+O");

pub fn register_navigation(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    r.register(
        ActionEntry::new::<JumpToSection>(
            "operate.jump",
            "Jump to an Operate section…",
            ActionScope::Database,
            MapsTo::AppOnly,
        )
        .shortcut(keys("cmd-shift-o", "ctrl-shift-o"), None, SHORTCUT),
    )
}

pub(super) struct Picker {
    pub(super) id: DatabaseId,
    search: Entity<TextInput>,
    previous: Option<FocusHandle>,
}

pub(super) struct Navigation {
    pub(super) frames: Rc<Cell<u64>>,
    handle: ScrollHandle,
    last_offset: Rc<Cell<Pixels>>,
    anchor: Cell<Option<Target>>,
    pub(super) root: FocusHandle,
    trigger: FocusHandle,
}

impl OperateTabs {
    pub(super) fn navigation(
        &mut self,
        id: DatabaseId,
        cx: &mut Context<Shell>,
    ) -> &mut Navigation {
        self.navigation.entry(id).or_insert_with(|| Navigation {
            frames: Rc::default(),
            handle: ScrollHandle::new(),
            last_offset: Rc::default(),
            anchor: Cell::default(),
            root: cx.focus_handle(),
            trigger: cx.focus_handle().tab_stop(true),
        })
    }

    pub(super) fn jump(&mut self, id: DatabaseId, section: Section, cx: &mut Context<Shell>) {
        self.jump_to(id, Target::Heading(section), cx);
    }

    fn jump_to(&mut self, id: DatabaseId, target: Target, cx: &mut Context<Shell>) {
        let nav = self.navigation(id, cx);
        nav.anchor.set(Some(target));
        nav.last_offset.set(nav.handle.offset().y);
        cx.notify();
    }
}

impl Shell {
    pub(crate) fn pick_operate_section(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(db) = self.workspace().active().filter(|db| {
            self.route().scope() == Scope::Database
                && db.state() == &OpenState::Open
                && db.mode() != Mode::Remote
        }) else {
            return;
        };
        let id = db.id();
        if let Some(picker) = &self.operate.picker {
            window.focus(&picker.search.focus_handle(cx), cx);
            return;
        }
        self.select_tab(DatabaseTab::Operate, cx);
        let search = SearchField::build("Find an Operate section", None, cx);
        cx.subscribe_in(
            &search,
            window,
            move |shell, field, event: &InputEvent, window, cx| {
                if *event == InputEvent::Submitted
                    && let Some(target) = Target::matching(field.read(cx).text()).next()
                {
                    shell.choose_section(id, target, window, cx);
                }
                cx.notify();
            },
        )
        .detach();
        let previous = window.focused(cx);
        window.focus(&search.read(cx).focus_handle(cx), cx);
        self.operate.picker = Some(Picker {
            id,
            search,
            previous,
        });
        cx.notify();
    }

    fn choose_section(
        &mut self,
        id: DatabaseId,
        target: Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.operate.picker = None;
        self.operate.jump_to(id, target, cx);
        if target == Target::EngineSettings
            && let Some(settings) = self.operate.engine_settings.get(id)
        {
            window.focus(&settings.search.focus_handle(cx), cx);
        } else {
            window.focus(&self.operate.navigation[&id].trigger, cx);
        }
    }
}

fn status(shell: &Shell, id: DatabaseId, section: Section) -> Option<&'static str> {
    match section {
        Section::Serve => {
            let panel = shell.serve.get(id)?;
            if panel.confirming {
                Some("Review")
            } else {
                use super::serve::ServeStatus;
                match panel.status {
                    ServeStatus::Starting { .. } => Some("Starting"),
                    ServeStatus::Running { .. } => Some("Running"),
                    ServeStatus::Stopping => Some("Stopping"),
                    _ => None,
                }
            }
        }
        Section::BackUp => shell.operate.get(id)?.is_running().then_some("Running"),
        Section::Sync => shell.operate.sync.panels.get(&id)?.navigation_status(),
        Section::Import => shell.operate.imports.get(&id)?.navigation_status(),
        Section::Extensions => shell.operate.extensions.get(&id)?.navigation_status(),
        Section::Limits => shell.limits.applying(id).then_some("Running"),
    }
}

impl Navigation {
    /// Re-apply a jump using fresh layout until the user scrolls. A wheel
    /// movement changes the offset between frames, a reflow changes it
    /// during prepaint. Only the former releases the chosen section.
    fn selected(&self) -> usize {
        if self.handle.offset().y != self.last_offset.get() {
            self.anchor.set(None);
        }
        if let Some(target) = self.anchor.get() {
            match target {
                Target::Heading(section) => self.handle.scroll_to_top_of_item(section as usize),
                // The viewer is the last, height-limited part of Limits.
                Target::EngineSettings => self.handle.scroll_to_bottom(),
            }
            target.section() as usize
        } else {
            self.handle.top_item()
        }
    }

    pub(super) fn viewport(&self) -> Stateful<Div> {
        let frames = self.frames.clone();
        let offset = self.last_offset.clone();
        let handle = self.handle.clone();
        div()
            .on_children_prepainted(move |_, _, _| {
                offset.set(handle.offset().y);
                frames.set(frames.get().wrapping_add(1));
            })
            .id("operate")
            .debug_selector(|| "operate".into())
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(16.))
            .p(px(16.))
            .overflow_y_scroll()
            .track_scroll(&self.handle)
    }

    pub(super) fn bar(
        &self,
        shell: &Shell,
        id: DatabaseId,
        window: &Window,
        cx: &mut Context<Shell>,
    ) -> Div {
        let selected = self.selected();
        // Reserve room for all six short labels with their activity text.
        let compact = super::super::centre_width(shell, window) < 820.;
        let statuses = Section::ALL.map(|section| status(shell, id, section));
        let label = |section: Section, title: &str| match statuses[section as usize] {
            Some(state) => format!("{title} · {state}"),
            None => title.to_string(),
        };
        let current = Section::ALL[selected];
        let trigger = if compact {
            Button::new(
                "operate-jump",
                format!("{} ▾", label(current, current.label())),
            )
            .aria_label(format!(
                "Jump to an Operate section, current {}",
                label(current, current.label())
            ))
        } else {
            Button::icon_only(
                "operate-jump",
                Icon::Search,
                format!("Jump to section ({SHORTCUT})"),
            )
        }
        .track_focus(&self.trigger)
        .on_click(cx.listener(|shell, _, window, cx| {
            shell.pick_operate_section(window, cx);
        }));
        let weak = cx.weak_entity();
        let mut picker = Popover::new("operate-sections", shell.operate.picker.is_some())
            .trigger(
                div()
                    .debug_selector(|| "operate-jump".into())
                    .child(trigger),
            )
            .on_dismiss(move |window, cx| {
                weak.update(cx, |shell, cx| {
                    if let Some(previous) = shell
                        .operate
                        .picker
                        .take()
                        .and_then(|picker| picker.previous)
                    {
                        window.focus(&previous, cx);
                    }
                    cx.notify();
                })
                .ok();
            });
        if let Some(open) = &shell.operate.picker {
            let mut menu = popover_panel(cx.theme())
                .debug_selector(|| "operate-section-picker".into())
                .w(px(360.))
                .child(open.search.clone());
            let mut choices = Target::matching(open.search.read(cx).text()).peekable();
            if choices.peek().is_none() {
                menu = menu.child("No matching section");
            }
            for target in choices {
                let section = target.section();
                let title = match target {
                    Target::Heading(Section::Limits) => "Limits and durability · Engine settings",
                    Target::Heading(section) => section.title(),
                    Target::EngineSettings => "Engine settings",
                };
                menu = menu.child(
                    Button::new(("operate-choice", section as usize), label(section, title))
                        .on_click(cx.listener(move |shell, _, window, cx| {
                            shell.choose_section(id, target, window, cx);
                        })),
                );
            }
            picker = picker.content(menu);
        }
        let row = div()
            .debug_selector(|| "operate-navigation".into())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(40.))
            .px(px(16.))
            .border_b_1()
            .border_color(cx.theme().line)
            .bg(cx.theme().ground)
            .child(picker);
        if compact {
            let active = Section::ALL
                .into_iter()
                .filter(|s| *s != current && statuses[*s as usize].is_some())
                .map(|s| label(s, s.label()))
                .collect::<Vec<_>>()
                .join("   ");
            row.child(SMALL.apply(div()).min_w_0().truncate().child(active))
                .child(
                    SMALL
                        .apply(div())
                        .flex_none()
                        .text_color(cx.theme().muted)
                        .child(SHORTCUT),
                )
        } else {
            let tabs = Section::ALL.into_iter().fold(
                TabBar::new("operate-tabs", TabBarKind::Secondary),
                |tabs, section| {
                    tabs.tab(Tab::new(label(section, section.label())).tooltip(section.title()))
                },
            );
            row.child(
                tabs.selected(selected)
                    .on_select(cx.listener(move |shell, index, _, cx| {
                        shell.operate.jump(id, Section::ALL[*index], cx)
                    })),
            )
        }
    }
}
