//! Opt-in images in table cells and inspector properties (#99).
//! Only visible values in the active database can enqueue work. GPUI gets
//! decoded pixels, never a URL, so it cannot issue requests of its own.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Context, ObjectFit, RenderImage, WeakEntity, Window, actions, div, img,
    prelude::*, px,
};
use relatitor_core::images::{ImageCache, Permission};
use relatitor_core::result::{LinkKind, Value, as_link};
use relatitor_core::settings::SettingsStore;
use relatitor_core::shell::{DatabaseId, DatabaseTab, OpenState, PreferencesState, Route, Scope};

use super::Shell;
use super::registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError};
use crate::theme::ActiveTheme;
use crate::typography::{HEADING, SMALL};
use crate::ui::button::Button;
use crate::ui::switch::Switch;

const IN_FLIGHT: usize = 3;
const MAX_THUMBNAILS: usize = 256;
type Picture = Arc<RenderImage>;

actions!(app, [ShowImageSettings, ClearImageCache]);

pub fn register_actions(registry: &mut ActionRegistry) -> Result<(), RegistryError> {
    registry.register(ActionEntry::new::<ShowImageSettings>(
        "app.image_settings",
        "Review remote image permission",
        ActionScope::Always,
        MapsTo::AppOnly,
    ))?;
    registry.register(ActionEntry::new::<ClearImageCache>(
        "app.clear_image_cache",
        "Clear cached images for all databases",
        ActionScope::Always,
        MapsTo::AppOnly,
    ))
}

pub(super) struct Images {
    cache: Option<ImageCache>,
    access: Option<(DatabaseId, Permission)>,
    running: HashSet<String>,
    // Record failures too, so scrolling does not repeat a bad request.
    loaded: HashMap<String, (Instant, Option<Picture>)>,
    preview: Option<(DatabaseTab, String, Picture)>,
    deferred: Option<Instant>,
    clearing: bool,
    status: &'static str,
}

impl Images {
    pub(super) fn new(store: Option<&SettingsStore>) -> Self {
        Self {
            cache: store.map(|s| ImageCache::new(s.root())),
            access: None,
            running: HashSet::new(),
            loaded: HashMap::new(),
            preview: None,
            deferred: None,
            clearing: false,
            status: "",
        }
    }

    fn reset(&mut self, cx: &mut App) {
        if let Some(cache) = &self.cache {
            cache.revoke();
        }
        self.access = None;
        self.deferred = None;
        self.running.clear();
        for (_, (_, image)) in self.loaded.drain() {
            if let Some(image) = image {
                cx.drop_image(image, None);
            }
        }
        self.close(cx);
    }

    fn close(&mut self, cx: &mut App) {
        if let Some((_, _, image)) = self.preview.take() {
            cx.drop_image(image, None);
        }
    }
}

impl Drop for Images {
    fn drop(&mut self) {
        if let Some(cache) = &self.cache {
            cache.revoke();
        }
    }
}

impl Shell {
    pub(super) fn show_image_settings(&mut self, cx: &mut Context<Self>) {
        self.navigate(cx, Route::show_settings);
        self.palette
            .settings_scroll()
            .scroll_to_top_of_item(super::pages::IMAGES_ITEM);
    }

    /// Called before building cells. The first frame after switching, closing,
    /// leaving the database or revoking drops the old preview and permission.
    pub(super) fn prepare_images(&mut self, cx: &mut Context<Self>) {
        if self
            .images
            .preview
            .as_ref()
            .is_some_and(|(tab, _, _)| *tab != self.route.tab())
        {
            self.images.close(cx);
        }
        let active = self.route.workspace().active().filter(|db| {
            self.route.scope() == Scope::Database
                && !self.images.clearing
                && db.state() == &OpenState::Open
                && matches!(db.preferences(),PreferencesState::Loaded(prefs) if prefs.remote_images)
        });
        if active.map(|db| db.id()) == self.images.access.as_ref().map(|(id, _)| *id) {
            return;
        }
        self.images.reset(cx);
        if let (Some(cache), Some(db)) = (&self.images.cache, active)
            && let Some(access) = cache.permission(&super::preferences::identity(db), true)
        {
            self.images.access = Some((db.id(), access));
        }
    }

    pub(super) fn clear_image_cache(&mut self, cx: &mut Context<Self>) {
        self.show_image_settings(cx);
        if self.images.clearing {
            return;
        }
        let Some(cache) = self.images.cache.clone() else {
            return;
        };
        self.images.reset(cx);
        self.images.clearing = true;
        self.images.status = "Clearing…";
        let operation = cx.background_spawn(async move { cache.clear() });
        cx.spawn(async move |this, cx| {
            let ok = operation.await.is_ok();
            this.update(cx, |s, cx| {
                s.images.clearing = false;
                s.images.status = if ok {
                    "Image cache cleared."
                } else {
                    "Could not clear every cached image."
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn thumbnail(&mut self, id: DatabaseId, url: &str, cx: &mut Context<Self>) -> Option<Picture> {
        let (_, access) = self
            .images
            .access
            .as_ref()
            .filter(|(db, access)| *db == id && access.current())?;
        if let Some((at, loaded)) = self.images.loaded.get_mut(url) {
            *at = Instant::now();
            return loaded.clone();
        }
        if self.images.running.len() >= IN_FLIGHT || self.images.running.contains(url) {
            return None;
        }
        if self.images.loaded.len() >= MAX_THUMBNAILS {
            let (key, _) = self.images.loaded.iter().min_by_key(|(_, (at, _))| *at)?;
            let recent = Duration::from_millis(100);
            if self.images.loaded[key].0.elapsed() < recent {
                // Give a just-scrolled table one chance to evict rows now
                // off-screen. A view larger than the cache must not spin.
                if self
                    .images
                    .deferred
                    .is_none_or(|last| last.elapsed() > recent * 2)
                {
                    self.images.deferred = Some(Instant::now());
                    let access = access.clone();
                    cx.spawn(async move |_, cx| {
                        cx.background_executor().timer(recent).await;
                        if access.current() {
                            cx.update(|cx| cx.refresh_windows());
                        }
                    })
                    .detach();
                }
                return None;
            }
            if let Some((_, Some(image))) = self.images.loaded.remove(&key.clone()) {
                cx.drop_image(image, None);
            }
        }
        let access = access.clone();
        self.images.running.insert(url.to_owned());
        let task = load(access.clone(), url.to_owned(), false, cx);
        let url = url.to_owned();
        cx.spawn(async move |this, cx| {
            let image = task.await;
            this.update(cx, |s, cx| {
                if !access.current() {
                    return;
                }
                s.images.running.remove(&url);
                s.images.loaded.insert(url, (Instant::now(), image));
                cx.refresh_windows();
            })
            .ok();
        })
        .detach();
        None
    }

    fn enlarge(&mut self, id: DatabaseId, url: &str, cx: &mut Context<Self>) {
        let Some((_, access)) = self
            .images
            .access
            .as_ref()
            .filter(|(db, access)| *db == id && access.current())
        else {
            return;
        };
        let Some((_, Some(small))) = self.images.loaded.get(url) else {
            return;
        };
        let access = access.clone();
        let url = url.to_owned();
        self.images.preview = Some((self.route.tab(), url.clone(), small.clone()));
        let task = load(access.clone(), url.clone(), true, cx);
        cx.spawn(async move |this, cx| {
            let Some(image) = task.await else {
                return;
            };
            this.update(cx, |s, cx| {
                if access.current()
                    && let Some((_, current, picture)) = &mut s.images.preview
                    && current == &url
                {
                    *picture = image;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

fn load(
    access: Permission,
    url: String,
    large: bool,
    cx: &mut Context<Shell>,
) -> gpui::Task<Option<Picture>> {
    cx.background_spawn(async move {
        let mut pixels = access.load(&url, large)?;
        // RenderImage expects BGRA.
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        Some(Arc::new(RenderImage::new([image::Frame::new(pixels)])))
    })
}

/// The original typed link remains in place for every unsupported, pending
/// or failed load. RenderOnce runs after the parent shell has been rendered.
#[derive(IntoElement)]
struct Thumbnail {
    element: gpui::ElementId,
    owner: WeakEntity<Shell>,
    database: DatabaseId,
    url: String,
    expanded: bool,
    fallback: AnyElement,
}

pub(super) fn for_value(
    element: gpui::ElementId,
    owner: &WeakEntity<Shell>,
    database: DatabaseId,
    value: &Value,
    expanded: bool,
    fallback: AnyElement,
) -> AnyElement {
    if let Value::String(text) = value
        && as_link(text).is_some_and(|l| l.kind == LinkKind::Image)
    {
        Thumbnail {
            element,
            owner: owner.clone(),
            database,
            url: text.clone(),
            expanded,
            fallback,
        }
        .into_any_element()
    } else {
        fallback
    }
}

impl RenderOnce for Thumbnail {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.database;
        let url = self.url;
        let Some(image) = self
            .owner
            .update(cx, |s, cx| s.thumbnail(id, &url, cx))
            .ok()
            .flatten()
        else {
            return self.fallback;
        };
        let side = if self.expanded { 72. } else { 22. };
        let owner = self.owner;
        div()
            .id(self.element)
            .debug_selector(|| "remote-thumbnail".into())
            .cursor_pointer()
            .size(px(side))
            .flex_none()
            .rounded(px(3.))
            .overflow_hidden()
            .child(img(image).size_full().object_fit(ObjectFit::Contain))
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                owner.update(cx, |s, cx| s.enlarge(id, &url, cx)).ok();
            })
            .into_any_element()
    }
}

pub(super) fn preview(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let (_, _, image) = shell.images.preview.as_ref()?;
    Some(
        div()
            .debug_selector(|| "remote-preview".into())
            .size_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(16.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(HEADING.text("Image preview"))
                    .child(div().debug_selector(|| "image-preview-close".into()).child(
                        Button::new("close-image", "Close").on_click(cx.listener(|s, _, _, cx| {
                            s.images.close(cx);
                            cx.notify();
                        })),
                    )),
            )
            .child(
                img(image.clone())
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .object_fit(ObjectFit::Contain),
            )
            .into_any_element(),
    )
}

pub(super) fn settings(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let mut area = div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .pt(px(16.))
        .child(HEADING.text("Remote images"));
    if let Some(db) = shell
        .route
        .workspace()
        .active()
        .filter(|db| db.state() == &OpenState::Open)
        && let PreferencesState::Loaded(prefs) = db.preferences()
    {
        let id = db.id();
        area = area.child(
            div()
                .debug_selector(|| "image-switch".into())
                .self_start()
                .child(
                    Switch::new("load-images", prefs.remote_images)
                        .label(format!("Load images for {}", db.database().name))
                        .disabled(shell.images.cache.is_none())
                        .on_change(cx.listener(move |shell, on: &bool, _, cx| {
                            shell.change_preferences(id, |prefs| prefs.remote_images = *on, cx);
                        })),
                ),
        );
    } else {
        area = area.child("Open a database to allow remote images.");
    }
    area.child(SMALL.apply(div()).text_color(cx.theme().muted)
        .child("Image hosts see your IP address and the image path, which can reveal which records you view. Only public HTTPS images up to 4 MiB load."))
        .child(div().flex().flex_wrap().gap(px(8.)).items_center()
            .child(div().debug_selector(||"image-clear".into()).child(Button::new("clear-image-cache","Clear image cache")
                .disabled(shell.images.clearing||shell.images.cache.is_none())
                .on_click(cx.listener(|shell,_,_,cx|shell.clear_image_cache(cx)))))
            .child(SMALL.apply(div()).text_color(cx.theme().muted)
                .child("Up to 64 MiB across all databases."))
            .child(shell.images.status))
}

#[cfg(test)]
mod tests;
