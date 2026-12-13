//! Placing the basemap's labels without collisions
//! (`docs/design/basemap.md`, "Drawing").
//!
//! Labels are placed greedily, most important first: each is kept only if its
//! box, grown by a padding, overlaps no label already placed and none of the
//! occupied boxes (the data drawn on top, which a label must not hide).
//! Importance is a number where lower comes first: [`place_priority`] puts a
//! place with a lower `min_zoom` first, and among equals the longer name.
//! Country labels go at the [`label_point`] of their largest part.

/// A label that may be drawn: its box in pixels and how important it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LabelCandidate {
    /// The box's top-left corner, in pixels.
    pub anchor: [f64; 2],
    pub width: f64,
    pub height: f64,
    /// Lower is placed first. Ties keep the order given.
    pub priority: f64,
}

impl LabelCandidate {
    /// The box as `[left, top, right, bottom]`.
    pub fn rect(&self) -> [f64; 4] {
        [
            self.anchor[0],
            self.anchor[1],
            self.anchor[0] + self.width,
            self.anchor[1] + self.height,
        ]
    }
}

/// Whether two boxes `[left, top, right, bottom]` overlap once each is grown
/// by `padding / 2` (so their gap must be at least `padding`).
pub fn overlaps(a: [f64; 4], b: [f64; 4], padding: f64) -> bool {
    a[0] < b[2] + padding && b[0] < a[2] + padding && a[1] < b[3] + padding && b[1] < a[3] + padding
}

/// The candidates to draw, as indices into `candidates`, in the order they
/// were placed: most important first, each overlapping no label placed before
/// it and no box of `occupied`, with at least `padding` pixels between.
pub fn place_labels(
    candidates: &[LabelCandidate],
    occupied: &[[f64; 4]],
    padding: f64,
) -> Vec<usize> {
    let mut order: Vec<usize> = (0..candidates.len())
        .filter(|&i| {
            let c = &candidates[i];
            c.width.is_finite() && c.height.is_finite() && c.priority.is_finite()
        })
        .collect();
    order.sort_by(|&a, &b| candidates[a].priority.total_cmp(&candidates[b].priority));
    let mut placed: Vec<usize> = Vec::new();
    let mut boxes: Vec<[f64; 4]> = Vec::new();
    for i in order {
        let rect = candidates[i].rect();
        if occupied.iter().any(|o| overlaps(rect, *o, padding)) {
            continue;
        }
        if boxes.iter().any(|b| overlaps(rect, *b, padding)) {
            continue;
        }
        boxes.push(rect);
        placed.push(i);
    }
    placed
}

/// The priority of a populated place: a lower `min_zoom` first, then a longer
/// name. Lower is placed first.
pub fn place_priority(min_zoom: f32, name: &str) -> f64 {
    let length = name.chars().count().min(99) as f64;
    f64::from(min_zoom) * 100. - length
}

/// The signed area of a ring of `[x, y]` (the shoelace formula); positive
/// when the ring runs anticlockwise with y up.
pub fn ring_area(ring: &[[f64; 2]]) -> f64 {
    if ring.len() < 3 {
        return 0.;
    }
    let mut sum = 0.;
    for i in 0..ring.len() {
        let a = ring[i];
        let b = ring[(i + 1) % ring.len()];
        sum += a[0] * b[1] - b[0] * a[1];
    }
    sum / 2.
}

/// Whether `p` is inside `ring` (even-odd rule).
pub fn ring_contains(ring: &[[f64; 2]], p: [f64; 2]) -> bool {
    let mut inside = false;
    let n = ring.len();
    if n < 3 {
        return false;
    }
    let mut j = n - 1;
    for i in 0..n {
        let (a, b) = (ring[i], ring[j]);
        if (a[1] > p[1]) != (b[1] > p[1])
            && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Where a polygon's label goes: the area-weighted centroid of its largest
/// ring, or the centre of that ring's box when the centroid falls outside it
/// (a crescent, say). `parts` are the polygon's rings in degrees; `None` when
/// there is no ring with an area.
pub fn label_point(parts: &[Vec<[f64; 2]>]) -> Option<[f64; 2]> {
    let largest = parts
        .iter()
        .map(|ring| (ring_area(ring).abs(), ring))
        .filter(|(area, _)| *area > 0.)
        .max_by(|a, b| a.0.total_cmp(&b.0))?
        .1;
    let area = ring_area(largest);
    let (mut cx, mut cy) = (0., 0.);
    for i in 0..largest.len() {
        let a = largest[i];
        let b = largest[(i + 1) % largest.len()];
        let cross = a[0] * b[1] - b[0] * a[1];
        cx += (a[0] + b[0]) * cross;
        cy += (a[1] + b[1]) * cross;
    }
    let centroid = [cx / (6. * area), cy / (6. * area)];
    if centroid[0].is_finite() && centroid[1].is_finite() && ring_contains(largest, centroid) {
        return Some(centroid);
    }
    let bbox = super::model::bbox_of(std::slice::from_ref(largest));
    Some([(bbox[0] + bbox[2]) / 2., (bbox[1] + bbox[3]) / 2.])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(x: f64, y: f64, priority: f64) -> LabelCandidate {
        LabelCandidate {
            anchor: [x, y],
            width: 40.,
            height: 12.,
            priority,
        }
    }

    #[test]
    fn overlapping_labels_keep_the_more_important() {
        let candidates = [
            candidate(0., 0., 5.),
            candidate(10., 4., 1.),
            candidate(100., 0., 3.),
        ];
        assert_eq!(place_labels(&candidates, &[], 0.), vec![1, 2]);
    }

    #[test]
    fn placed_labels_never_overlap() {
        // A dense grid of candidates, half overlapping their neighbours.
        let mut candidates = Vec::new();
        for row in 0..20 {
            for col in 0..20 {
                candidates.push(candidate(
                    f64::from(col) * 20.,
                    f64::from(row) * 7.,
                    f64::from((row * 7 + col * 13) % 17),
                ));
            }
        }
        let placed = place_labels(&candidates, &[], 2.);
        assert!(!placed.is_empty());
        for (n, &a) in placed.iter().enumerate() {
            for &b in &placed[n + 1..] {
                assert!(
                    !overlaps(candidates[a].rect(), candidates[b].rect(), 2.),
                    "{a} and {b} overlap"
                );
            }
        }
    }

    #[test]
    fn labels_keep_off_the_occupied_boxes() {
        let candidates = [candidate(0., 0., 1.), candidate(100., 0., 2.)];
        let occupied = [[30., 5., 40., 15.]];
        assert_eq!(place_labels(&candidates, &occupied, 0.), vec![1]);
        // The padding keeps a gap too.
        let near = [[142., 0., 150., 10.]];
        assert_eq!(place_labels(&candidates, &near, 0.), vec![0, 1]);
        assert_eq!(place_labels(&candidates, &near, 3.), vec![0]);
    }

    #[test]
    fn a_lower_min_zoom_comes_first_then_a_longer_name() {
        assert!(place_priority(2., "Lisbon") < place_priority(3., "Madrid"));
        assert!(place_priority(3., "Barcelona") < place_priority(3., "Madrid"));
        let candidates = [
            candidate(0., 0., place_priority(4., "Porto")),
            candidate(5., 0., place_priority(2., "Lisbon")),
        ];
        assert_eq!(place_labels(&candidates, &[], 0.), vec![1]);
    }

    #[test]
    fn bad_candidates_are_left_out() {
        let mut bad = candidate(0., 0., 1.);
        bad.width = f64::NAN;
        assert!(place_labels(&[bad], &[], 0.).is_empty());
    }

    #[test]
    fn the_label_point_is_in_the_largest_part() {
        let small = vec![[20., 0.], [21., 0.], [21., 1.], [20., 1.], [20., 0.]];
        let large = vec![[0., 0.], [10., 0.], [10., 4.], [0., 4.], [0., 0.]];
        let p = label_point(&[small, large]).expect("a point");
        assert!(
            (p[0] - 5.).abs() < 1e-9 && (p[1] - 2.).abs() < 1e-9,
            "{p:?}"
        );
        assert_eq!(label_point(&[]), None);
        assert_eq!(label_point(&[vec![[0., 0.], [1., 1.]]]), None);
    }

    #[test]
    fn a_crescent_falls_back_to_its_box() {
        // A U shape whose centroid falls in the gap.
        let u = vec![
            [0., 0.],
            [10., 0.],
            [10., 10.],
            [8., 10.],
            [8., 2.],
            [2., 2.],
            [2., 10.],
            [0., 10.],
            [0., 0.],
        ];
        let p = label_point(std::slice::from_ref(&u)).expect("a point");
        // The centroid (5, about 4.1) is in the gap, outside the U; the
        // box's centre is used instead.
        assert_eq!(p, [5., 5.]);
        assert!(!ring_contains(&u, [5., 4.]));
        assert!(ring_contains(&u, [1., 5.]));
    }
}
