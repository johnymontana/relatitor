// Checks when the page fits a new graph (src/fit_plan.js, issue #266): once its first
// layout settles, again if the timer fitted before that, on the first nonzero size if
// it was hidden, and never on an ordinary resize. A layout switch and Re-run layout fit
// again in the same way (issue #314). A viewport Rust sends takes the fit's place
// (issue #165). A fit zooms in on a small graph as far as it still fits whole, up to
// NVL's natural size (issue #315).
//
//   npm test
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  FIT_MARGIN, FIT_MAX_ZOOM, armFit, armsFit, fitBounds, fitLayout, fitOrRestore, fitPlan, fitZoom, focusView, viewportOnArrival,
} from '../src/fit_plan.js'

const SIZE = { width: 800, height: 600 }

// Plays a run of moments through the plan, as the page does, and lists those that fit.
// A step `{ cmd, nodes }` is a bridge command: one that arms the fit starts it again
// with `armFit`, as the page does; any other leaves the fit as it was.
function play(steps, { pending = true } = {}) {
  let p = pending
  let settled = false
  const fitted = []
  for (const s of steps) {
    if (s.cmd !== undefined) {
      if (armsFit(s.cmd)) ({ pending: p, settled } = armFit({ nodes: s.nodes ?? 10, restored: s.restored }))
      continue
    }
    if (s.why === 'layoutDone') settled = true
    const plan = fitPlan({ pending: p, why: s.why, width: s.width ?? SIZE.width, height: s.height ?? SIZE.height, settled: s.settled ?? settled })
    if (plan.fit) fitted.push(s.why)
    p = plan.pending
  }
  return { fitted, pending: p }
}

test('the first layoutDone fits, and later ones do not', () => {
  const run = play([{ why: 'layoutDone' }, { why: 'layoutDone' }])
  assert.deepEqual(run.fitted, ['layoutDone'])
  assert.equal(run.pending, false)
})

test('nothing pending never fits', () => {
  for (const why of ['layoutDone', 'timer', 'resize']) {
    assert.deepEqual(fitPlan({ pending: false, why, ...SIZE }), { fit: false, pending: false }, why)
  }
})

test('a timer fit before the layout settles leaves the fit pending for layoutDone', () => {
  assert.deepEqual(fitPlan({ pending: true, why: 'timer', ...SIZE, settled: false }), { fit: true, pending: true })
  const run = play([{ why: 'timer', settled: false }, { why: 'layoutDone' }])
  assert.deepEqual(run.fitted, ['timer', 'layoutDone'])
  assert.equal(run.pending, false)
})

test('a timer fit after the layout stopped moving is the last', () => {
  assert.deepEqual(fitPlan({ pending: true, why: 'timer', ...SIZE, settled: true }), { fit: true, pending: false })
})

test('a zero-sized container never fits and keeps the fit pending', () => {
  for (const why of ['layoutDone', 'timer', 'resize']) {
    for (const [width, height] of [[0, 0], [0, 600], [800, 0], [Number.NaN, 600]]) {
      assert.deepEqual(fitPlan({ pending: true, why, width, height }), { fit: false, pending: true }, `${why} ${width}x${height}`)
    }
  }
})

test('a graph laid out while hidden fits on the first nonzero size', () => {
  const run = play([
    { why: 'layoutDone', width: 0, height: 0 },
    { why: 'resize', width: 0, height: 0 },
    { why: 'resize' },
    { why: 'resize', width: 900, height: 700 },
  ])
  assert.deepEqual(run.fitted, ['resize'])
  assert.equal(run.pending, false)
})

test('a resize before the layout settles fits, and layoutDone fits again', () => {
  const run = play([{ why: 'resize' }, { why: 'layoutDone' }, { why: 'resize' }])
  assert.deepEqual(run.fitted, ['resize', 'layoutDone'])
  assert.equal(run.pending, false)
})

test('an ordinary resize after the fit keeps the viewport', () => {
  const run = play([{ why: 'layoutDone' }, { why: 'resize', width: 400, height: 300 }, { why: 'resize' }])
  assert.deepEqual(run.fitted, ['layoutDone'])
})

test('an unknown moment is an error', () => {
  assert.throws(() => fitPlan({ pending: true, why: 'scroll', ...SIZE }), /unknown fit moment/)
})

test('a new graph, a layout switch and Re-run layout arm the fit, and nothing else does', () => {
  for (const cmd of ['setGraph', 'setLayout', 'relayout']) assert.equal(armsFit(cmd), true, cmd)
  for (const cmd of ['add', 'update', 'remove', 'setStyle', 'setTheme', 'setSelection', 'fit', 'zoom', 'zoomBy', 'setMode', 'resize']) {
    assert.equal(armsFit(cmd), false, cmd)
  }
})

test('arming waits for the new layout, and only when there is a node', () => {
  assert.deepEqual(armFit({ nodes: 12 }), { pending: true, settled: false })
  assert.deepEqual(armFit({ nodes: 0 }), { pending: false, settled: false })
})

test('a fitted graph fits again once the layout chosen settles', () => {
  const run = play([
    { why: 'layoutDone' },
    { cmd: 'setLayout' },
    { why: 'layoutDone' },
  ])
  assert.deepEqual(run.fitted, ['layoutDone', 'layoutDone'])
  assert.equal(run.pending, false)
})

test('a later layoutDone of the same layout does not fit again', () => {
  const run = play([{ why: 'layoutDone' }, { cmd: 'setLayout' }, { why: 'layoutDone' }, { why: 'layoutDone' }])
  assert.deepEqual(run.fitted, ['layoutDone', 'layoutDone'])
})

test('Re-run layout fits at the timer and again when the layout settles', () => {
  const run = play([
    { why: 'layoutDone' },
    { cmd: 'relayout' },
    { why: 'timer', settled: false },
    { why: 'layoutDone' },
  ], { pending: false })
  // The graph was already fitted before this run started (pending false), so the first
  // layoutDone does not fit; Re-run layout fits at the timer and at layoutDone.
  assert.deepEqual(run.fitted, ['timer', 'layoutDone'])
  assert.equal(run.pending, false)
})

test('a layout that never reports done is fitted once by the timer', () => {
  const run = play([{ why: 'layoutDone' }, { cmd: 'setLayout' }, { why: 'timer', settled: true }, { why: 'resize', width: 500, height: 400 }])
  assert.deepEqual(run.fitted, ['layoutDone', 'timer'])
  assert.equal(run.pending, false)
})

test('a layout switch on an empty graph never fits', () => {
  const run = play([{ cmd: 'setLayout', nodes: 0 }, { why: 'layoutDone' }, { why: 'timer' }, { why: 'resize' }], { pending: false })
  assert.deepEqual(run.fitted, [])
  assert.equal(run.pending, false)
})

test('an ordinary resize after the layout fit keeps the viewport', () => {
  const run = play([
    { why: 'layoutDone' },
    { cmd: 'setLayout' },
    { why: 'layoutDone' },
    { why: 'resize', width: 400, height: 300 },
    { why: 'resize' },
  ])
  assert.deepEqual(run.fitted, ['layoutDone', 'layoutDone'])
})

test('commands that do not arm the fit leave the viewport alone', () => {
  const run = play([
    { why: 'layoutDone' },
    { cmd: 'update' },
    { cmd: 'setStyle' },
    { cmd: 'setSelection' },
    { cmd: 'zoom' },
    { cmd: 'fit' },
    { why: 'layoutDone' },
    { why: 'resize', width: 400, height: 300 },
  ])
  assert.deepEqual(run.fitted, ['layoutDone'])
})

test('a layout switch while hidden fits on the first nonzero size', () => {
  const run = play([
    { why: 'layoutDone' },
    { cmd: 'setLayout' },
    { why: 'layoutDone', width: 0, height: 0 },
    { why: 'resize', width: 0, height: 0 },
    { why: 'resize' },
    { why: 'resize', width: 900, height: 700 },
  ])
  assert.deepEqual(run.fitted, ['layoutDone', 'resize'])
  assert.equal(run.pending, false)
})

// Plays moments as `play` does, with a pending viewport: a step `{ cmd: 'setViewport' }`
// sends one and `{ cmd: 'setGraph' }` drops it, as the page does. Lists what each moment
// that acted did, and what `setViewport` showed at once.
function playViewport(steps, { pending = true } = {}) {
  let p = pending
  let settled = false
  let viewport = null
  const did = []
  for (const s of steps) {
    if (s.cmd === 'setViewport') {
      const arrival = viewportOnArrival({ pending: p, viewport: VIEW })
      viewport = arrival.viewport
      if (arrival.show) did.push('shown')
      continue
    }
    if (s.cmd !== undefined) {
      if (s.cmd === 'setGraph') viewport = null
      if (armsFit(s.cmd)) ({ pending: p, settled } = armFit({ nodes: s.nodes ?? 10, restored: s.restored }))
      continue
    }
    if (s.why === 'layoutDone') settled = true
    const plan = fitPlan({ pending: p, why: s.why, width: s.width ?? SIZE.width, height: s.height ?? SIZE.height, settled: s.settled ?? settled })
    const step = fitOrRestore({ plan, viewport })
    if (step.action !== 'none') did.push(`${step.action}@${s.why}`)
    if (!plan.pending) viewport = null
    p = plan.pending
  }
  return { did, pending: p, viewport }
}

const VIEW = { zoom: 2.5, panX: -40, panY: 12 }

test('a settled tab shows its viewport immediately and the next result fits afresh', () => {
  const run = playViewport([
    { cmd: 'setGraph', restored: true }, { cmd: 'setViewport' },
    { why: 'resize' }, { why: 'timer' }, { why: 'layoutDone' },
    { cmd: 'setGraph' }, { why: 'layoutDone' },
  ])
  assert.deepEqual(run.did, ['shown', 'fit@layoutDone'])
})

test('a pending viewport replaces the fit of the graph it came with', () => {
  const run = playViewport([{ cmd: 'setGraph' }, { cmd: 'setViewport' }, { why: 'layoutDone' }, { why: 'resize', width: 500, height: 400 }])
  assert.deepEqual(run.did, ['restore@layoutDone'])
  assert.equal(run.viewport, null)
  assert.equal(run.pending, false)
})

test('a pending viewport is shown at the timer and again when the layout settles', () => {
  const run = playViewport([{ cmd: 'setGraph' }, { cmd: 'setViewport' }, { why: 'timer', settled: false }, { why: 'layoutDone' }])
  assert.deepEqual(run.did, ['restore@timer', 'restore@layoutDone'])
  assert.equal(run.viewport, null)
})

test('a pending viewport survives the layout reset that comes with a tab switch', () => {
  const run = playViewport([{ cmd: 'setGraph' }, { cmd: 'setLayout' }, { cmd: 'setViewport' }, { why: 'layoutDone' }])
  assert.deepEqual(run.did, ['restore@layoutDone'])
})

test('a pending viewport waits while the graph view has no size', () => {
  const run = playViewport([
    { cmd: 'setGraph' },
    { cmd: 'setViewport' },
    { why: 'layoutDone', width: 0, height: 0 },
    { why: 'resize' },
  ])
  assert.deepEqual(run.did, ['restore@resize'])
  assert.equal(run.viewport, null)
})

test('a viewport with no fit waiting is shown at once', () => {
  assert.deepEqual(viewportOnArrival({ pending: false, viewport: VIEW }), { show: true, viewport: null })
  assert.deepEqual(viewportOnArrival({ pending: true, viewport: VIEW }), { show: false, viewport: VIEW })
  const run = playViewport([{ cmd: 'setGraph', nodes: 0 }, { cmd: 'setViewport' }, { why: 'layoutDone' }])
  assert.deepEqual(run.did, ['shown'])
})

test('a new graph drops a viewport that was never shown, and is fitted', () => {
  const run = playViewport([{ cmd: 'setGraph' }, { cmd: 'setViewport' }, { cmd: 'setGraph' }, { why: 'layoutDone' }])
  assert.deepEqual(run.did, ['fit@layoutDone'])
  assert.equal(run.viewport, null)
})

test('a new graph with no viewport is fitted exactly as before', () => {
  const run = playViewport([{ cmd: 'setGraph' }, { why: 'timer', settled: false }, { why: 'layoutDone' }, { why: 'resize' }])
  assert.deepEqual(run.did, ['fit@timer', 'fit@layoutDone'])
})

test('a layout switch after the viewport was shown fits again', () => {
  const run = playViewport([{ cmd: 'setGraph' }, { cmd: 'setViewport' }, { why: 'layoutDone' }, { cmd: 'setLayout' }, { why: 'layoutDone' }])
  assert.deepEqual(run.did, ['restore@layoutDone', 'fit@layoutDone'])
})

test('a moment that does nothing keeps the viewport only while a fit is pending', () => {
  assert.deepEqual(fitOrRestore({ plan: { fit: false, pending: true }, viewport: VIEW }), { action: 'none', view: null, fresh: false })
  assert.deepEqual(fitOrRestore({ plan: { fit: false, pending: false }, viewport: VIEW }), { action: 'none', view: null, fresh: false })
  assert.deepEqual(fitOrRestore({ plan: { fit: true, pending: false }, viewport: null }), { action: 'fit', view: null, fresh: true })
})

// ---- how far a fit zooms (issue #315) ------------------------------------------------

// Where NVL draws the bounds, radius included, in CSS pixels from the container's
// top left: centre ((x - pan) * zoom / ratio + size / 2), radius size * zoom.
function onScreen({ bounds, radius, width, height, pixelRatio = 1 }, view) {
  const x = (v) => (v - view.panX) * view.zoom / pixelRatio + width / 2
  const y = (v) => (v - view.panY) * view.zoom / pixelRatio + height / 2
  const r = radius * view.zoom
  return { left: x(bounds.minX) - r, right: x(bounds.maxX) + r, top: y(bounds.minY) - r, bottom: y(bounds.maxY) + r }
}

test('a small graph in a large view zooms in to the cap', () => {
  const view = fitZoom({ bounds: { minX: -100, minY: -80, maxX: 100, maxY: 80 }, radius: 25, width: 1200, height: 800, pixelRatio: 2, current: 0.4 })
  assert.equal(view.zoom, FIT_MAX_ZOOM)
  assert.deepEqual([view.panX, view.panY], [0, 0])
})

test('the zoom-in shows captions where NVL needs 15.6 px of radius', () => {
  // NVL draws a caption once size * zoom is at least about 15.6.
  const view = fitZoom({ bounds: { minX: 0, minY: 0, maxX: 300, maxY: 200 }, radius: 25, width: 1000, height: 700, pixelRatio: 2, current: 0.45 })
  assert.ok(25 * view.zoom >= 15.6, `zoom ${view.zoom}`)
})

test('a graph that only just fits keeps NVL\'s zoom: the fit never zooms out', () => {
  // The 13-node result of the hand check: NVL fitted it at 0.434 in a 369 px tall view.
  const bounds = { minX: -700, minY: -700, maxX: 700, maxY: 700 }
  const view = fitZoom({ bounds, radius: 25, width: 700, height: 369, pixelRatio: 2, current: 0.434 })
  assert.equal(view.zoom, 0.434)
  const free = fitZoom({ bounds, radius: 25, width: 700, height: 369, pixelRatio: 2 })
  assert.ok(free.zoom < 0.434, 'this graph has no room to zoom in')
})

test('every node, radius included, stays inside the margin', () => {
  // A seeded generator, so a failure repeats.
  let seed = 315
  const rand = () => (seed = (seed * 16807) % 2147483647) / 2147483647
  for (let i = 0; i < 2000; i++) {
    const cx = (rand() - 0.5) * 5000, cy = (rand() - 0.5) * 5000
    const w = rand() < 0.1 ? 0 : rand() * 4000, h = rand() < 0.1 ? 0 : rand() * 4000
    const state = {
      bounds: { minX: cx - w / 2, minY: cy - h / 2, maxX: cx + w / 2, maxY: cy + h / 2 },
      radius: 20 + rand() * 40,
      width: 200 + rand() * 1800,
      height: 200 + rand() * 1200,
      pixelRatio: [1, 1.5, 2, 3][Math.floor(rand() * 4)],
    }
    const view = fitZoom(state)
    assert.ok(view && view.zoom > 0 && view.zoom <= FIT_MAX_ZOOM, `zoom ${view?.zoom}`)
    const s = onScreen(state, view)
    const eps = 1e-6
    assert.ok(s.left >= FIT_MARGIN - eps && s.top >= FIT_MARGIN - eps, JSON.stringify({ state, view, s }))
    assert.ok(s.right <= state.width - FIT_MARGIN + eps && s.bottom <= state.height - FIT_MARGIN + eps, JSON.stringify({ state, view, s }))
  }
})

// A fresh Force layout in the Query view of a 1280 by 800 window (#435).
const TALL = {
  positions: [{ id: '1', x: -320, y: -700 }, { id: '2', x: 400, y: 730 }],
  layout: 'forceDirected', fresh: true, pinned: false,
  width: 736, height: 369, radius: 25, pixelRatio: 2,
}

test('a quarter turn fits a tall Force layout whole with captions in a wide view', () => {
  const before = fitZoom({ ...TALL, bounds: fitBounds(TALL.positions) })
  const fit = fitLayout(TALL)
  assert.deepEqual(fit.positions, [{ id: '1', x: 700, y: -320 }, { id: '2', x: -730, y: 400 }])
  assert.ok(before.zoom * TALL.radius < 15.6 && fit.zoom * TALL.radius >= 15.6)
  const state = { ...TALL, bounds: fitBounds(fit.positions) }
  const view = fitZoom(state)
  assert.equal(fit.zoom, view.zoom)
  const screen = onScreen(state, view)
  const eps = 1e-6
  assert.ok(screen.left >= FIT_MARGIN - eps && screen.right <= state.width - FIT_MARGIN + eps)
  assert.ok(screen.top >= FIT_MARGIN - eps && screen.bottom <= state.height - FIT_MARGIN + eps)
  assert.equal(fitLayout({ ...TALL, positions: fit.positions }).positions, null)
  assert.ok(fitLayout({ ...TALL, positions: fit.positions, width: TALL.height, height: TALL.width }).positions)
})

test('only a complete, fresh, unpinned Force layout with a better zoom turns', () => {
  for (const change of [
    { layout: 'hierarchical' }, { layout: 'free' }, { pinned: true }, { fresh: false },
    { width: 650, height: 650 }, { width: 0 }, { width: 1800, height: 1000 },
    { positions: [...TALL.positions, { id: '3', x: 2, y: NaN }] },
    { positions: [] },
  ]) {
    const state = { ...TALL, ...change }
    const view = fitZoom({ ...state, bounds: fitBounds(state.positions) })
    assert.deepEqual(fitLayout(state), { positions: null, zoom: view?.zoom }, JSON.stringify(change))
  }
})

test('a nearly square Force layout fits all 13 captions without crowding the nodes', () => {
  const positions = Array.from({ length: 13 }, (_, i) => ({
    id: String(i), x: (i % 4) * 500, y: Math.floor(i / 4) * 460,
  }))
  const state = { ...TALL, positions }
  const fit = fitLayout(state)
  assert.ok(fit.zoom * state.radius >= 15.6)
  assert.deepEqual(fit.positions.map((p) => [p.id, p.x]), positions.map((p) => [p.id, p.x]))
  const bounds = fitBounds(fit.positions)
  const view = fitZoom({ ...state, bounds })
  assert.equal(fit.zoom, view.zoom)
  const screen = onScreen({ ...state, bounds }, view)
  assert.ok(screen.left >= FIT_MARGIN && screen.right <= state.width - FIT_MARGIN)
  assert.ok(screen.top >= FIT_MARGIN && screen.bottom <= state.height - FIT_MARGIN)
  for (const p of fit.positions) for (const q of fit.positions) {
    if (p.id !== q.id) assert.ok(Math.hypot(p.x - q.x, p.y - q.y) > 2 * state.radius * state.pixelRatio)
  }
  for (const change of [{ pinned: true }, { fresh: false }, { layout: 'hierarchical' }, { captions: false }]) {
    assert.equal(fitLayout({ ...state, ...change }).positions, null)
  }
})

test('keep the whole-graph fit if tighter spacing would touch another node', () => {
  const positions = [{ id: 'a', x: 0, y: 0 }, { id: 'b', x: 0, y: 120 }, { id: 'c', x: 1600, y: 1400 }]
  const fit = fitLayout({ ...TALL, positions })
  assert.equal(fit.positions, null)
  assert.equal(fit.zoom, fitZoom({ ...TALL, bounds: fitBounds(positions) }).zoom)
})

test('the cap holds, for one node and for a point', () => {
  const one = fitZoom({ bounds: { minX: 5, minY: 5, maxX: 5, maxY: 5 }, radius: 25, width: 800, height: 600 })
  assert.equal(one.zoom, FIT_MAX_ZOOM)
  const point = fitZoom({ bounds: { minX: 5, minY: 5, maxX: 5, maxY: 5 }, radius: 0, width: 800, height: 600 })
  assert.equal(point.zoom, FIT_MAX_ZOOM)
  assert.equal(fitZoom({ bounds: { minX: 0, minY: 0, maxX: 10, maxY: 10 }, radius: 1, width: 800, height: 600, maxZoom: 3 }).zoom, 3)
})

test('a zero container, no room inside the margin, or no nodes gives null', () => {
  const bounds = { minX: 0, minY: 0, maxX: 100, maxY: 100 }
  assert.equal(fitZoom({ bounds, radius: 25, width: 0, height: 0 }), null)
  assert.equal(fitZoom({ bounds, radius: 25, width: 800, height: 0 }), null)
  assert.equal(fitZoom({ bounds, radius: 25, width: NaN, height: 600 }), null)
  assert.equal(fitZoom({ bounds, radius: 25, width: 2 * FIT_MARGIN, height: 600 }), null)
  assert.equal(fitZoom({ bounds: null, radius: 25, width: 800, height: 600 }), null)
})

test('the bounds leave out positions that are not numbers yet', () => {
  assert.equal(fitBounds([]), null)
  assert.equal(fitBounds([{ x: NaN, y: 1 }, { x: undefined, y: 2 }]), null)
  assert.deepEqual(fitBounds([{ x: 3, y: -1 }, { x: NaN, y: 9 }, { x: -2, y: 4 }]), { minX: -2, minY: -1, maxX: 3, maxY: 4 })
})

test('a viewport Rust sent still wins over the fit, with no zoom-in', () => {
  // The zoom-in belongs to the fit action only; a restore shows the viewport as sent.
  const step = fitOrRestore({ plan: { fit: true, pending: false }, viewport: VIEW })
  assert.equal(step.action, 'restore')
  assert.deepEqual(VIEW, { zoom: 2.5, panX: -40, panY: 12 })
  const small = { zoom: 0.2, panX: 0, panY: 0 }
  assert.equal(fitOrRestore({ plan: { fit: true, pending: true }, viewport: small }).action, 'restore')
  const run = playViewport([{ cmd: 'setGraph' }, { cmd: 'setViewport' }, { why: 'layoutDone' }])
  assert.deepEqual(run.did, ['restore@layoutDone'])
})

// A node in the fit's place (issue #436): Rust sends `focus` after a search hit's new
// sample, and the page centres that node at NVL's natural size where it would have
// fitted the graph.
test('a focus centres its node at the natural size, or nothing without a position', () => {
  assert.deepEqual(focusView({ position: { x: 120, y: -35.5 } }), { zoom: FIT_MAX_ZOOM, panX: 120, panY: -35.5 })
  assert.equal(focusView({ position: undefined }), null)
  assert.equal(focusView({ position: null }), null)
  assert.equal(focusView({ position: { x: NaN, y: 2 } }), null)
})

test('a pending focus wins over the saved viewport and follows layout changes', () => {
  const early = fitPlan({ pending: true, why: 'timer', width: 800, height: 600, settled: false })
  const final = fitPlan({ pending: true, why: 'layoutDone', width: 800, height: 600 })
  const first = focusView({ position: { x: 1, y: 2 } })
  const last = focusView({ position: { x: 3, y: 4 } })
  for (const [plan, focus] of [[early, first], [final, last]]) {
    assert.deepEqual(fitOrRestore({ plan, viewport: VIEW, focus }), { action: 'focus', view: focus, fresh: false })
  }
  // The search hit may acquire its first position after the timer.
  assert.deepEqual(fitOrRestore({ plan: early, viewport: null, focus: null }), { action: 'fit', view: null, fresh: false })
  assert.equal(early.pending, true)
  assert.equal(fitOrRestore({ plan: final, viewport: null, focus: last }).view, last)
})

test('a missing focus on the first visible resize gets a fresh fit or the saved viewport', () => {
  const hidden = fitPlan({ pending: true, why: 'layoutDone', width: 0, height: 0 })
  assert.equal(hidden.pending, true)
  assert.equal(fitOrRestore({ plan: hidden, viewport: VIEW, focus: VIEW }).action, 'none')
  const plan = fitPlan({ pending: hidden.pending, why: 'resize', width: 800, height: 600, settled: true })
  const focus = focusView({ position: undefined })
  assert.deepEqual(fitOrRestore({ plan, viewport: null, focus }), { action: 'fit', view: null, fresh: true })
  assert.deepEqual(fitOrRestore({ plan, viewport: VIEW, focus }), { action: 'restore', view: VIEW, fresh: false })
  assert.equal(fitOrRestore({ plan, viewport: null, focus: VIEW }).action, 'focus')
  assert.equal(fitOrRestore({ plan: { fit: false, pending: false }, viewport: null, focus: VIEW }).action, 'none')
})
