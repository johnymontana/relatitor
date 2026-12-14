// When the page fits a new graph into view (issue #266).
//
// A new graph (`setGraph` with nodes) is fitted whole once its first layout settles,
// without the person pressing Fit. A fit always shows every node (the owner's decision
// of 2026-12-12, issue #156): NVL draws captions only past about 15.6 px of node radius,
// so a fitted graph of many nodes shows none until the person zooms in.
//
// The page keeps one flag, `pending`, set by `setGraph` when the graph has nodes, and
// asks this module what to do at each moment that may fit:
//
// - `layoutDone`: NVL's first layout of the graph has settled. Fit, and the fit is done.
// - `timer`: the 3 s render check ran before the layout settled. Fit now so the person
//   is not left waiting, but stay pending so the real `layoutDone` fits again; if the
//   layout is no longer moving, it has settled, and the fit is done.
// - `resize`: the container changed size. Fits only while a fit is pending, so an
//   ordinary resize keeps the person's viewport. The fit is done once the layout has
//   settled; before that, `layoutDone` still fits again.
//
// A container of zero size (the graph view not showing yet) never fits: NVL cannot fit
// into nothing. The fit stays pending, and the first nonzero `resize` makes it.
//
// A layout switch (`setLayout`, Force or Hierarchy) and Re-run layout (`relayout`) fit
// again once that layout settles, exactly as a new graph does (issue #314): each arms
// the fit with `armFit`, and the same moments decide it. The fit is armed always; the
// page does not track whether the person panned or zoomed since the layout started.
// Nothing else arms it: an update or upsert, a restyle, a selection, a zoom, a Fit and
// an ordinary resize keep the person's viewport.
//
// With settled positions (issue #408), setGraph already holds the full layout.
// It skips the fit and shows the following setViewport immediately.
//
// A viewport in the fit's place (issue #165). When the person comes back to a graph tab,
// Rust sends that tab's graph and then `setViewport` with the zoom and pan the tab was
// left with. The page keeps it as the pending viewport, and at every moment the plan
// says to fit, it shows that viewport instead of fitting (`fitOrRestore`); once the fit
// is done, the pending viewport is spent. When no fit is waiting, `setViewport` shows
// the viewport at once (`viewportOnArrival`). The next `setGraph` drops a pending
// viewport that was never shown: a new graph is fitted as before.
//
// How far a fit zooms (issue #315). NVL's own fit pads the graph by four times the
// largest node radius plus that again times the pixel ratio, in layout units, which
// leaves a small graph smaller than the view allows. The page asks `fitZoom` for the
// largest zoom at which every node it fits, radius included, still lies inside the view
// less FIT_MARGIN on each side, capped at FIT_MAX_ZOOM, and gives it to NVL's fit as the
// fit's lowest zoom. NVL then zooms to the larger of its own fit and that, so a fit never
// zooms out of what NVL would do, and the whole graph stays in view (the owner's
// decision, issue #156). A viewport Rust sends for the tab still takes the fit's place
// (`fitOrRestore`), and is never zoomed in.
//
// A node in the fit's place (issue #436). When a search hit opens on the Explore Graph
// lens, Rust sends the hit's new sample and then `focus` with the node's id. The page
// keeps it as the pending focus, and at every moment the plan says to fit, it centres
// that node at FIT_MAX_ZOOM (NVL's natural size, where captions show) instead of fitting
// or showing a pending viewport (`fitOrRestore` with `focus`, `focusView`); the node
// moves while the layout runs, so the timer's early step centres it and `layoutDone`
// centres it again, as the fit does. A pending viewport remains a fallback until the focus resolves. When no fit
// is waiting, the page centres the node at once. The next `setGraph` drops a pending
// focus, and a node the page does not hold (no position) is not focused: the page does
// what it would have done without the focus.
//
// NVL 2.1.2's screen model, read from its source and checked against its own fit:
// `getPan()` is the layout point at the centre of the container, `setZoomAndPan(zoom,
// x, y)` takes the same point, and a node at layout (x, y) is drawn at
// `((x, y) - pan) * zoom / devicePixelRatio + containerSize / 2` CSS pixels, with a
// radius of `size * zoom` CSS pixels (not divided by the pixel ratio).
//
// Pure, so `npm test` checks it without a browser.

/** The fit never zooms in past this: NVL's natural size, where a node is drawn at its
 * own radius, so a node of the default size (25) shows its caption (past about 15.6 px).
 * Provisional (issue #315). */
export const FIT_MAX_ZOOM = 1

/** The room a fit keeps between the graph and each edge of the view, in CSS pixels. */
export const FIT_MARGIN = 24

/**
 * The bounds of the nodes' centres, in layout units; positions that are not numbers yet
 * are left out.
 *
 * @param {{ x: number, y: number }[]} positions
 * @returns {{ minX: number, minY: number, maxX: number, maxY: number } | null} null when
 *   no position is known
 */
export function fitBounds(positions) {
  let b = null
  for (const p of positions ?? []) {
    if (!Number.isFinite(p?.x) || !Number.isFinite(p?.y)) continue
    if (!b) b = { minX: p.x, minY: p.y, maxX: p.x, maxY: p.y }
    else {
      b.minX = Math.min(b.minX, p.x)
      b.minY = Math.min(b.minY, p.y)
      b.maxX = Math.max(b.maxX, p.x)
      b.maxY = Math.max(b.maxY, p.y)
    }
  }
  return b
}

/**
 * The viewport of a fit that zooms in as far as the whole graph still fits.
 *
 * @param {object} view
 * @param {{ minX: number, minY: number, maxX: number, maxY: number } | null} view.bounds -
 *   the nodes' centres, in layout units (`fitBounds`)
 * @param {number} [view.radius] - the largest node radius (NVL's `size`)
 * @param {number} view.width - the container's width in CSS pixels
 * @param {number} view.height - the container's height in CSS pixels
 * @param {number} [view.margin] - CSS pixels kept free on each side
 * @param {number} [view.pixelRatio] - the device pixel ratio
 * @param {number} [view.current] - the zoom NVL's own fit gives; never gone below
 * @param {number} [view.maxZoom] - the cap
 * @returns {{ zoom: number, panX: number, panY: number } | null} the zoom, and the pan
 *   in NVL's convention (the layout point at the centre); null with no nodes, or a view
 *   with no room inside the margin
 */
export function fitZoom({ bounds, radius = 0, width, height, margin = FIT_MARGIN, pixelRatio = 1, current = 0, maxZoom = FIT_MAX_ZOOM }) {
  if (!bounds) return null
  if (![width, height].every((n) => Number.isFinite(n) && n > 0)) return null
  const roomX = width - 2 * margin
  const roomY = height - 2 * margin
  if (roomX <= 0 || roomY <= 0) return null
  const ratio = Number.isFinite(pixelRatio) && pixelRatio > 0 ? pixelRatio : 1
  const r = Number.isFinite(radius) && radius > 0 ? radius : 0
  // On screen the graph takes span * zoom / ratio + 2 * radius * zoom CSS pixels.
  const across = (span, room) => {
    const per = span / ratio + 2 * r
    return per > 0 ? room / per : Infinity
  }
  const fits = Math.min(across(bounds.maxX - bounds.minX, roomX), across(bounds.maxY - bounds.minY, roomY))
  const zoom = Math.max(Math.min(fits, maxZoom), Number.isFinite(current) ? current : 0)
  return { zoom, panX: (bounds.minX + bounds.maxX) / 2, panY: (bounds.minY + bounds.maxY) / 2 }
}

// A quarter turn swaps the spans, so swapping the view's dimensions gives
// exactly the zoom after the turn. Only turn when the zoom improves (#435).
export function fitLayout({ positions, layout, fresh, pinned, captions = true, ...frame }) {
  const bounds = fitBounds(positions)
  const view = fitZoom({ ...frame, bounds })
  const fit = { zoom: view?.zoom, positions: null }
  if (!fresh || layout !== 'forceDirected' || pinned || !view || view.zoom >= FIT_MAX_ZOOM ||
      positions.some(({ x, y }) => !Number.isFinite(x) || !Number.isFinite(y))) return fit

  const turned = fitZoom({ ...frame, bounds, width: frame.height, height: frame.width })
  if (turned.zoom > view.zoom) {
    fit.zoom = turned.zoom
    fit.positions = positions.map(({ id, x, y }) => ({ id, x: -y, y: x }))
  }

  // A nearly square layout can still leave every caption hidden. Try the
  // first whole pixel above NVL's caption threshold, keeping the whole graph.
  const target = 16 / frame.radius
  if (captions && fit.zoom < target && target <= FIT_MAX_ZOOM) {
    const spaced = captionSpacing(fit.positions ?? positions, frame, target)
    if (spaced) return { zoom: target, positions: spaced }
  }
  return fit
}

// Shrink only the spans that run out of room at the target zoom. Invert
// fitZoom's screen-size formula and reserve the largest radius for every node.
function captionSpacing(positions, { width, height, radius, pixelRatio = 1, margin = FIT_MARGIN }, zoom) {
  const diameter = 2 * radius * pixelRatio
  const roomX = (width - 2 * margin) * pixelRatio / zoom
  const roomY = (height - 2 * margin) * pixelRatio / zoom
  // Skip the pair checks when the discs alone would fill the view.
  if (Math.min(roomX, roomY) <= diameter || positions.length * Math.PI * (diameter / 2) ** 2 > roomX * roomY) return null
  const bounds = fitBounds(positions)
  const sx = Math.min(1, (roomX - diameter) / (bounds.maxX - bounds.minX))
  const sy = Math.min(1, (roomY - diameter) / (bounds.maxY - bounds.minY))
  const spaced = []
  for (const p of positions) {
    const x = p.x * sx, y = p.y * sy
    if (spaced.some((other) => Math.hypot(x - other.x, y - other.y) <= diameter)) return null
    spaced.push({ id: p.id, x, y })
  }
  return spaced
}

/** The moments at which the page may fit. */
export const FIT_MOMENTS = Object.freeze(['layoutDone', 'timer', 'resize'])

/** The commands after which the page fits again once the layout settles. */
export const FIT_ARMING_COMMANDS = Object.freeze(['setGraph', 'setLayout', 'relayout'])

/**
 * Whether a command arms the fit.
 *
 * @param {string} command - the bridge command's `cmd`
 * @returns {boolean}
 */
export function armsFit(command) {
  return FIT_ARMING_COMMANDS.includes(command)
}

/**
 * The fit state right after a command that arms it: a fit is pending when there is
 * something to fit and the graph has no settled positions to restore.
 *
 * @param {object} graph
 * @param {number} graph.nodes - how many nodes the graph has
 * @param {boolean} [graph.restored] - the tab already has a settled layout
 * @returns {{ pending: object | null, settled: boolean }}
 */
export function armFit({ nodes, restored = false }, previous = null) {
  const pending = nodes > 0 && !restored ? previous ?? { viewport: null, focus: null } : null
  return { pending, settled: restored }
}

// Layout, timer and size events share one transition. The targets travel
// with the pending fit through provisional fits and disappear together.
export function advanceFit(state, { why, width, height, moving = true }, focusViewport) {
  const settled = state.settled || why === 'layoutDone' || (why === 'timer' && !moving)
  const plan = fitPlan({ pending: !!state.pending, width, height, why, settled })
  const focus = plan.fit && state.pending.focus != null ? focusViewport(state.pending.focus) : null
  const step = fitOrRestore({ plan, viewport: state.pending?.viewport, focus })
  return {
    state: { settled, pending: plan.pending ? state.pending : null },
    report: why === 'layoutDone' || (settled && !state.settled) || step.fresh,
    ...step,
  }
}

/**
 * What the page does at one moment.
 *
 * @param {object} state
 * @param {boolean} state.pending - a new graph waits for its fit
 * @param {number} state.width - the container's width in CSS pixels
 * @param {number} state.height - the container's height in CSS pixels
 * @param {'layoutDone' | 'timer' | 'resize'} state.why - the moment
 * @param {boolean} [state.settled] - the graph's first layout has settled (for `timer`,
 *   whether NVL's layout has stopped moving; for `resize`, whether `layoutDone` came)
 * @returns {{ fit: boolean, pending: boolean }} whether to fit now, and whether a fit is
 *   still pending afterwards
 */
export function fitPlan({ pending, width, height, why, settled = false }) {
  if (!FIT_MOMENTS.includes(why)) throw new Error(`unknown fit moment ${why}`)
  if (!pending) return { fit: false, pending: false }
  const sized = Number.isFinite(width) && Number.isFinite(height) && width > 0 && height > 0
  if (!sized) return { fit: false, pending: true }
  const done = why === 'layoutDone' || settled
  return { fit: true, pending: !done }
}

/**
 * What the page does with a viewport Rust sends (`setViewport`): keep it for the fit
 * that is waiting, or show it now when none is.
 *
 * @param {object} state
 * @param {boolean} state.pending - a fit is waiting
 * @param {{ zoom: number, panX: number, panY: number }} state.viewport - what Rust sent
 * @returns {{ show: boolean, viewport: object | null }} whether to show it now, and the
 *   pending viewport afterwards
 */
export function viewportOnArrival({ pending, viewport }) {
  return pending ? { show: false, viewport } : { show: true, viewport: null }
}

/**
 * The viewport that centres one node at NVL's natural size (issue #436).
 *
 * @param {object} node
 * @param {{ x: number, y: number } | null | undefined} node.position - the node's
 *   position in layout units, as `getNodePositions` gives it
 * @param {number} [node.zoom] - the zoom to show it at
 * @returns {{ zoom: number, panX: number, panY: number } | null} the zoom, and the pan in
 *   NVL's convention (the layout point at the centre); null when the position is not
 *   known
 */
export function focusView({ position, zoom = FIT_MAX_ZOOM }) {
  if (!Number.isFinite(position?.x) || !Number.isFinite(position?.y)) return null
  return { zoom, panX: position.x, panY: position.y }
}

/**
 * What the page does at a moment the plan has decided: fit, show the pending viewport
 * in the fit's place, centre the pending focus in the fit's place, or nothing.
 *
 * @param {object} state
 * @param {{ fit: boolean, pending: boolean }} state.plan - what `fitPlan` said
 * @param {object | null} state.viewport - the pending viewport, if Rust sent one
 * @param {object | null} [state.focus] - the viewport of the node at its current position
 * @returns {{ action: 'fit' | 'show' | 'none', view: object | null,
 *   fresh: boolean }} Only a final whole-graph fit can change settled positions.
 */
export function fitOrRestore({ plan, viewport, focus }) {
  if (!plan.fit) return { action: 'none', view: null, fresh: false }
  const view = focus ?? viewport
  if (view) return { action: 'show', view, fresh: false }
  return { action: 'fit', view: null, fresh: !plan.pending }
}
