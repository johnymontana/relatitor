//! Simplifying lines and rings in screen space: a vertex nearer than a pixel
//! or so to the last one kept adds nothing a person can see, so it is left
//! out before the path is built.
//!
//! This is radial distance simplification, linear in the number of points.
//! The tiers are already simplified in degrees (ADR-0055); this pass only
//! drops what the current zoom draws on top of itself.

/// `points` (in pixels) without the vertices nearer than `min_px` to the last
/// one kept. The first and the last point are always kept, so a line still
/// starts and ends where it did; a line of two points or fewer comes back as
/// it is.
pub fn simplify_screen(points: &[[f64; 2]], min_px: f64) -> Vec<[f64; 2]> {
    if points.len() <= 2 {
        return points.to_vec();
    }
    let min_sq = min_px * min_px;
    let mut out = Vec::with_capacity(points.len().min(64));
    out.push(points[0]);
    let last = points.len() - 1;
    for &p in &points[1..last] {
        let kept = out[out.len() - 1];
        let (dx, dy) = (p[0] - kept[0], p[1] - kept[1]);
        if dx * dx + dy * dy >= min_sq {
            out.push(p);
        }
    }
    out.push(points[last]);
    out
}

/// A closed ring (first point equal to the last) simplified as
/// [`simplify_screen`] does, or `None` when fewer than four points are left:
/// the ring is then smaller than about a pixel and is not drawn.
pub fn simplify_ring(points: &[[f64; 2]], min_px: f64) -> Option<Vec<[f64; 2]>> {
    let out = simplify_screen(points, min_px);
    (out.len() >= 4).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_vertices_are_dropped_and_the_ends_kept() {
        let line = [
            [0., 0.],
            [0.2, 0.],
            [0.4, 0.1],
            [1.5, 0.],
            [1.6, 0.],
            [3., 0.],
        ];
        assert_eq!(
            simplify_screen(&line, 1.),
            vec![[0., 0.], [1.5, 0.], [3., 0.]]
        );
        // The last point stays even when it is close to the one before.
        let short = [[0., 0.], [5., 0.], [5.1, 0.]];
        assert_eq!(simplify_screen(&short, 1.), short.to_vec());
        assert_eq!(
            simplify_screen(&[[0., 0.], [0.1, 0.]], 1.),
            vec![[0., 0.], [0.1, 0.]]
        );
        assert!(simplify_screen(&[], 1.).is_empty());
    }

    #[test]
    fn a_zero_threshold_keeps_every_vertex() {
        let line = [[0., 0.], [0.2, 0.], [0.4, 0.1], [3., 0.]];
        assert_eq!(simplify_screen(&line, 0.), line.to_vec());
    }

    #[test]
    fn a_ring_smaller_than_a_pixel_is_dropped() {
        let tiny = [[0., 0.], [0.3, 0.], [0.3, 0.3], [0., 0.3], [0., 0.]];
        assert_eq!(simplify_ring(&tiny, 1.), None);
        let square = [[0., 0.], [10., 0.], [10., 10.], [0., 10.], [0., 0.]];
        assert_eq!(simplify_ring(&square, 1.), Some(square.to_vec()));
    }
}
