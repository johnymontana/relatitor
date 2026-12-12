// Checks the page's drop guard (src/drop_guard.js): a drag over the page and a drop
// on it have their default prevented, so a dropped file cannot navigate the page.
//
//   npm test
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { installDropGuard } from '../src/drop_guard.js'

const cancelable = (type) => new Event(type, { cancelable: true })

test('dragover and drop have their default prevented', () => {
  const target = new EventTarget()
  installDropGuard(target)
  for (const type of ['dragover', 'drop']) {
    const event = cancelable(type)
    target.dispatchEvent(event)
    assert.equal(event.defaultPrevented, true, type)
  }
})

test('other events are left alone', () => {
  const target = new EventTarget()
  installDropGuard(target)
  for (const type of ['dragenter', 'dragleave', 'click']) {
    const event = cancelable(type)
    target.dispatchEvent(event)
    assert.equal(event.defaultPrevented, false, type)
  }
})

test('without the guard a drop keeps its default', () => {
  const target = new EventTarget()
  const event = cancelable('drop')
  target.dispatchEvent(event)
  assert.equal(event.defaultPrevented, false)
})
