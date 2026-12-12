// Checks the page's bridge schema (src/bridge.ts) against the samples Rust writes
// (bridge-samples.json, from relatitor_core::graph::bridge::samples). Rust's own test,
// crates/relatitor/tests/bridge_schema.rs, fails when the file is out of date, so a
// change on either side that the other does not make fails one of the two.
//
//   npm test
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { build } from 'esbuild'

const here = dirname(fileURLToPath(import.meta.url))

// Node cannot import TypeScript on every supported version, so esbuild compiles it.
async function loadBridge() {
  const dir = mkdtempSync(join(tmpdir(), 'relatitor-bridge-'))
  const outfile = join(dir, 'bridge.mjs')
  try {
    await build({ entryPoints: [join(here, '..', 'src', 'bridge.ts')], outfile, format: 'esm', bundle: true, logLevel: 'silent' })
    return await import(pathToFileURL(outfile).href)
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
}

const bridge = await loadBridge()
const samples = JSON.parse(readFileSync(join(here, 'bridge-samples.json'), 'utf8'))

test('both sides use the same bridge version', () => {
  assert.equal(samples.version, bridge.BRIDGE_VERSION)
})

test('every command Rust writes matches the page schema', () => {
  for (const cmd of samples.toPage) {
    assert.deepEqual(bridge.checkCommand(cmd), [], JSON.stringify(cmd))
  }
})

test('every page message Rust reads matches the page schema', () => {
  for (const msg of samples.fromPage) {
    assert.deepEqual(bridge.checkMessage(msg), [], JSON.stringify(msg))
  }
})

test('the two sides know the same messages', () => {
  assert.deepEqual(samples.toPage.map((c) => c.cmd).sort(), Object.keys(bridge.TO_PAGE).sort())
  assert.deepEqual(samples.fromPage.map((m) => m.t).sort(), Object.keys(bridge.FROM_PAGE).sort())
})

test('every enum value Rust can write is known to the page', () => {
  const layouts = samples.toPage.filter((c) => c.cmd === 'setLayout').map((c) => c.layout)
  for (const layout of layouts) assert.ok(bridge.ENUMS.Layout.includes(layout), layout)
})

test('the checker refuses what does not match', () => {
  assert.notDeepEqual(bridge.checkCommand({ cmd: 'teleport', reqId: null }), [])
  assert.notDeepEqual(bridge.checkCommand({ cmd: 'fit', reqId: 1 }), [], 'a missing field')
  assert.notDeepEqual(bridge.checkCommand({ cmd: 'fit', reqId: 1, nodes: [], extra: 1 }), [], 'an extra field')
  assert.notDeepEqual(bridge.checkCommand({ cmd: 'zoom', reqId: null, scale: '2' }), [], 'a wrong type')
  assert.notDeepEqual(bridge.checkCommand({ cmd: 'setMode', reqId: null, mode: 'lasso' }), [], 'an unknown enum value')
  assert.notDeepEqual(
    bridge.checkCommand({ cmd: 'remove', reqId: null, nodes: [9007199254740993], relationships: [] }),
    [],
    'an id as a number',
  )
  assert.deepEqual(bridge.checkCommand({ cmd: 'fit', reqId: null, nodes: [] }), [])
  assert.notDeepEqual(bridge.checkMessage({ t: 'hover' }), [])
  assert.notDeepEqual(bridge.checkMessage({ t: 'hover', target: null }), [], 'a missing position')
  assert.deepEqual(bridge.checkMessage({ t: 'hover', target: null, at: null }), [])
  assert.deepEqual(bridge.checkCommand({ cmd: 'relayout', reqId: null }), [])
})
