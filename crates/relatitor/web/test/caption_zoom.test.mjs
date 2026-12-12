// Checks the caption floor (src/caption_zoom.js): the zoom a fit keeps so that NVL
// draws node captions (issue #215).
//
//   npm test
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  CAPTION_FLOOR_MAX_NODES, NVL_CAPTION_SCREEN_RADIUS, captionZoomFloor, median,
} from '../src/caption_zoom.js'

const close = (actual, expected, digits = 3) =>
  assert.ok(Math.abs(actual - expected) < 10 ** -digits, `${actual} is not ${expected}`)

// NVL 2.1.2's caption test, as in its `zs`: level 2 (captions drawn) when
// pi * (size * zoom)^2 / 19200 is at least 0.04. The device pixel ratio cancels.
const nvlDrawsCaption = (size, zoom) => (Math.PI * (size * zoom) ** 2) / 19200 >= 0.04

test('the screen radius is just above NVL\'s threshold', () => {
  const exact = Math.sqrt((0.04 * 19200) / Math.PI)
  assert.ok(NVL_CAPTION_SCREEN_RADIUS >= exact)
  assert.ok(NVL_CAPTION_SCREEN_RADIUS - exact < 0.1)
})

test('twenty nodes of size 25 get a floor of about 0.628', () => {
  const floor = captionZoomFloor(Array(20).fill(25))
  close(floor, 0.628)
  assert.ok(nvlDrawsCaption(25, floor))
  assert.ok(!nvlDrawsCaption(25, 0.62))
})

test('no nodes, no floor', () => {
  assert.equal(captionZoomFloor([]), null)
})

test('more nodes than the cap, no floor', () => {
  assert.equal(CAPTION_FLOOR_MAX_NODES, 100)
  assert.notEqual(captionZoomFloor(Array(100).fill(25)), null)
  assert.equal(captionZoomFloor(Array(101).fill(25)), null)
})

test('mixed sizes use the median, so one large node does not decide', () => {
  close(captionZoomFloor([10, 25, 25, 25, 400]), NVL_CAPTION_SCREEN_RADIUS / 25)
  close(captionZoomFloor([20, 30]), NVL_CAPTION_SCREEN_RADIUS / 25)
})

test('sizes NVL does not accept count as its default of 25; size 0 does not count', () => {
  close(captionZoomFloor([undefined, null, -3, Number.NaN]), NVL_CAPTION_SCREEN_RADIUS / 25)
  close(captionZoomFloor([0, 50]), NVL_CAPTION_SCREEN_RADIUS / 50)
  assert.equal(captionZoomFloor([0, 0]), null)
})

test('the floor is clamped to NVL\'s maximum zoom', () => {
  assert.equal(captionZoomFloor([1], { maxZoom: 10 }), 10)
  close(captionZoomFloor([25], { maxZoom: 10 }), NVL_CAPTION_SCREEN_RADIUS / 25)
})

test('median', () => {
  assert.equal(median([3, 1, 2]), 2)
  assert.equal(median([4, 1, 3, 2]), 2.5)
  assert.equal(median([7]), 7)
})
