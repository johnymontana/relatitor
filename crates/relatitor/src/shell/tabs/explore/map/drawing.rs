//! Build the map overlays and decide when their bounds should refit the camera.
use super::{MapLens, PLACES_LAYER, dot_slot, lines, matches, selected_node, state};
use crate::shell::Shell;
use crate::ui::map::basemap::Highlight;
use crate::ui::map::overlay::{Dot, OverlayColour, OverlayLayer, OverlayShape};
use gpui::Context;
use relatitor_core::basemap::projection::GeoBox;
use relatitor_core::explore::map::{Place, dot_radius, max_weight};
use relatitor_core::shell::DatabaseId;

/// The dots of `places`: sized by weight, faded outside the filter, the
/// selected node's with the selection ring.
pub fn dots(places: &[Place], selected: Option<&str>) -> Vec<Dot> {
    let max = max_weight(places);
    places
        .iter()
        .map(|place| Dot {
            at: place.at,
            area: false,
            radius: dot_radius(place.weight, max),
            faded: !place.in_filter,
            selected: selected == Some(place.id.as_str()),
        })
        .collect()
}

/// Builds the dots again when the load or the selection changed.
pub(super) fn draw(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let selected = selected_node(shell, id);
    let label = state::point_choice(shell, id).map(|(label, _)| label);
    let slot = label.as_deref().map_or(0, |l| dot_slot(shell, id, l));
    let Some(lens) = shell.explore.get_mut(id).map(|tab| &mut tab.map) else {
        return;
    };
    if let Some(db) = shell.route.workspace().get(id)
        && let relatitor_core::shell::PreferencesState::Loaded(prefs) = db.preferences()
        && lens.matches.off != prefs.place_dots
    {
        lens.matches.off.clone_from(&prefs.place_dots);
        lens.drawn = None;
        cx.notify();
    }
    let now = (lens.generation, selected.clone(), lens.lines.generation);
    if lens.drawn.as_ref() == Some(&now) {
        return;
    }
    lens.drawn = Some(now);
    let highlights = matches::update(lens, selected.as_deref(), slot);
    let (fit, camera) = fit_plan(lens, &highlights);
    let shading = lens.points().and_then(|p| p.shading.clone());
    let layers = if lens.places().is_empty() {
        Vec::new()
    } else {
        let (mut layers, over) = lines::layers(&lens.lines, &lens.matches);
        if lens.shade.is_none() {
            let mut markers = dots(lens.places(), selected.as_deref());
            for (place, dot) in lens.places().iter().zip(&mut markers) {
                if let Some(label) = lens.matches.label(&place.id) {
                    dot.area = true;
                    dot.at = label;
                    dot.radius = 9.;
                }
            }
            layers.push(OverlayLayer::new(
                PLACES_LAYER,
                OverlayShape::Dots(markers),
                OverlayColour::LabelSlot(slot),
            ));
            layers.extend(over);
        }
        layers
    };
    lens.view.update(cx, |map, cx| {
        map.set_fit_box(fit);
        if let Some(fit) = camera {
            map.fit(fit, cx);
        }
        map.set_layers(layers, shading, highlights, cx)
    });
}

/// Fit both stored points and visible outlines. A new places source or an
/// explicit preview refits the camera. Filtering updates only the fit target.
fn fit_plan(lens: &mut MapLens, highlights: &[Highlight]) -> (Option<GeoBox>, Option<GeoBox>) {
    let points = lens.places().iter().map(|place| place.at);
    let corners = highlights.iter().flat_map(|h| h.area.corners);
    let fit = GeoBox::around(points.chain(corners));
    let camera = match lens.load.ready() {
        Some(read) if lens.fitted.as_ref() != Some(&read.source) => {
            lens.fitted = Some(read.source.clone());
            fit
        }
        _ => None,
    };
    (fit, camera)
}
