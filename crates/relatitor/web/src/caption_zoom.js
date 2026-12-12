// The caption floor: the lowest zoom at which NVL draws node captions (issue #215).
//
// NVL 2.1.2 (node_modules/@neo4j-nvl/base/dist/base.mjs) draws a node's caption with
// opacity `nodeInfoLevel < 2 ? 0 : 1` in its canvas `drawNode`. The level comes from
// `zs(radius, zoom)`, with radius = size * devicePixelRatio:
//
//   i = pi * radius^2 * zoom^2 / (1600 * dpr * 1200 * dpr / 100)
//   nodeInfoLevel = i < 0.04 ? 1 : 2          (thresholds `Ps = [[.04, 1], [100, 2]]`)
//
// The device pixel ratio cancels, so a caption shows only when
// size * zoom >= sqrt(0.04 * 19200 / pi), about 15.64 screen pixels of radius. With the
// default node size of 25 that is a zoom of about 0.63, and a fitted force layout of
// twenty nodes lands below it, so the fitted view showed no captions at all.
//
// After a fit the page asks NVL not to zoom out below this floor (`fit`'s `minZoom`),
// for graphs small enough that the floor still shows most of them. Pure functions, so
// `npm test` checks them without a browser.

/** The node radius times zoom, in CSS pixels, at which NVL starts drawing captions. Just
 *  above the exact 15.64 so rounding never leaves the fitted view one step short. */
export const NVL_CAPTION_SCREEN_RADIUS = 15.7

/** Above this many fitted nodes the fit is left alone: the whole graph in view matters
 *  more than captions, which would be too many to read anyway. Provisional (issue #215). */
export const CAPTION_FLOOR_MAX_NODES = 100

/** NVL's size for a node whose size is missing, not a number or negative. */
const NVL_DEFAULT_NODE_SIZE = 25

/** The middle value of a non-empty list of numbers. */
export function median(values) {
  const sorted = [...values].sort((a, b) => a - b)
  const mid = Math.floor(sorted.length / 2)
  return sorted.length % 2 === 1 ? sorted[mid] : (sorted[mid - 1] + sorted[mid]) / 2
}

/**
 * The zoom a fit of these nodes should not go below, so that their captions are drawn,
 * or null when no floor applies: no nodes, more than CAPTION_FLOOR_MAX_NODES, or no node
 * NVL would ever caption (size 0).
 *
 * The median size decides, so one very large or very small node does not. The floor is
 * clamped to `maxZoom` when one is given (NVL's own limit).
 *
 * @param {Array<number | null | undefined>} sizes - the fitted nodes' sizes, one per node
 * @param {{ maxZoom?: number }} [options]
 * @returns {number | null}
 */
export function captionZoomFloor(sizes, { maxZoom } = {}) {
  if (sizes.length === 0 || sizes.length > CAPTION_FLOOR_MAX_NODES) return null
  // As NVL reads a size: anything that is not a number of 0 or more becomes 25; a size
  // of 0 is a node NVL never captions, so it does not count.
  const usable = sizes
    .map((s) => (Number.isFinite(s) && s >= 0 ? s : NVL_DEFAULT_NODE_SIZE))
    .filter((s) => s > 0)
  if (usable.length === 0) return null
  const floor = NVL_CAPTION_SCREEN_RADIUS / median(usable)
  return Number.isFinite(maxZoom) ? Math.min(floor, maxZoom) : floor
}
