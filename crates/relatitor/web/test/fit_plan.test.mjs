// Checks when the page fits a new graph (src/fit_plan.js, issue #266): once its first
// layout settles, again if the timer fitted before that, on the first nonzero size if
// it was hidden, and never on an ordinary resize.
//
//   npm test
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { fitPlan } from '../src/fit_plan.js'

const SIZE = { width: 800, height: 600 }

// Plays a run of moments through the plan, as the page does, and lists those that fit.
function play(steps, { pending = true } = {}) {
  let p = pending
  let settled = false
  const fitted = []
  for (const s of steps) {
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
