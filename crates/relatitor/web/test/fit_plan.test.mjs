// Checks when the page fits a new graph (src/fit_plan.js, issue #266): once its first
// layout settles, again if the timer fitted before that, on the first nonzero size if
// it was hidden, and never on an ordinary resize. A layout switch and Re-run layout fit
// again in the same way (issue #314).
//
//   npm test
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { armFit, armsFit, fitPlan } from '../src/fit_plan.js'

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
      if (armsFit(s.cmd)) ({ pending: p, settled } = armFit({ nodes: s.nodes ?? 10 }))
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
