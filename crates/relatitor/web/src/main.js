// The graph surface page: NVL inside a web view in the GPUI window (ADR-0008).
//
// Rust owns the graph and the page is a view (ADR-0009). Before this script runs, the
// app's initialization script sets window.__RELATITOR to the run options, the bridge
// version and the theme, installs error, CSP-violation and unhandled-rejection
// listeners, and puts a stand-in window.nvlBridge that keeps early commands.
//
// Bridge: page -> Rust with window.ipc.postMessage(JSON); Rust -> page with
// window.nvlBridge.receive(command). The messages are typed in ./bridge.ts, which
// mirrors crates/relatitor-core/src/graph/bridge.rs. The page keeps only what it needs
// to draw: Rust's nodes and relationships by id, the theme and the style. A gesture
// that would change data, such as a drawn relationship, is reported and not kept.
import { attachLocalHistory, textFieldEdits } from './text_field.js'
import { NVL } from '@neo4j-nvl/base'
import {
  ZoomInteraction, PanInteraction, DragNodeInteraction, ClickInteraction,
  HoverInteraction, BoxSelectInteraction, DrawInteraction,
} from '@neo4j-nvl/interaction-handlers'
import { BRIDGE_VERSION, checkCommand, checkMessage } from './bridge.ts'
import { graphPopups } from './popup.js'
import { installDropGuard } from './drop_guard.js'
import { advanceFit, armFit, fitLayout, focusView, viewportOnArrival } from './fit_plan.js'

// A file dropped on the page must not navigate it; the app opens drops (issue #181).
installDropGuard(window)

const cfg = window.__RELATITOR ?? { selftest: false, sabotage: false, keyProbe: false, theme: null }

const post = (msg) => {
  const s = JSON.stringify(msg)
  if (window.ipc?.postMessage) window.ipc.postMessage(s)
  else console.log('[no host]', s)
}
// Every message is checked against the schema before it goes, so a page that drifts
// from the Rust types says so instead of sending something Rust cannot read.
const toHost = (msg) => {
  const problems = checkMessage(msg)
  if (problems.length > 0) post({ t: 'error', message: `schema: ${problems.join('; ')}` })
  else post(msg)
}

// The listeners are normally installed by the host before any markup is parsed, so a
// blocked static resource in index.html is reported too. Fallback for a plain browser:
if (!window.__RELATITOR_GUARDS) {
  window.addEventListener('error', (e) => post({ t: 'error', message: `${e.message} @${e.filename}:${e.lineno}` }))
  document.addEventListener('securitypolicyviolation', (e) => post({ t: 'error', message: `CSP blocked ${e.violatedDirective}: ${e.blockedURI}` }))
  window.addEventListener('unhandledrejection', (e) => post({ t: 'error', message: `unhandledrejection: ${e.reason}` }))
}

// ---- what Rust gave us ---------------------------------------------------------
// Every colour comes from the app's theme (role tokens and label slots); none is
// written here.
let theme = cfg.theme
let style = { nodeCaptions: true, relationshipCaptions: true, relationshipWidth: 1 }
const nodes = new Map() // id -> GraphNode, as Rust sent it
const rels = new Map() // id -> GraphRelationship

const fill = (slot) => {
  const fills = theme?.labelFills ?? []
  return fills[Math.min(slot ?? fills.length - 1, fills.length - 1)]
}
// A node's colour: its step on the amounts scale when its label is coloured by a
// number, otherwise its label slot's fill.
const nodeFill = (n) => {
  const amounts = theme?.amountFills ?? []
  return n?.amount && amounts.length ? amounts[Math.min(n.amount, amounts.length) - 1] : fill(n?.slot)
}
// A pending change must remain legible when ordinary captions are hidden.
const staged = (caption) => caption.startsWith('Pending · ') || caption.startsWith('Delete · ')

// NVL's form of a node. A node that is not pinned keeps the position the layout gave it.
const nvlNode = (n, selected) => ({
  id: n.id,
  color: nodeFill(n),
  caption: style.nodeCaptions || staged(n.caption) ? n.caption : '',
  size: n.size,
  pinned: n.pinned !== null,
  ...(n.pinned ? { x: n.pinned.x, y: n.pinned.y } : {}),
  ...(selected === undefined ? {} : { selected }),
})
const nvlRel = (r, selected) => ({
  id: r.id,
  from: r.from,
  to: r.to,
  caption: style.relationshipCaptions || staged(r.caption) ? r.caption : '',
  color: theme?.muted,
  width: r.width ?? style.relationshipWidth,
  ...(selected === undefined ? {} : { selected }),
})
const styling = () => theme && {
  defaultNodeColor: fill(theme.labelFills.length - 1),
  defaultRelationshipColor: theme.muted,
  selectedBorderColor: theme.select,
  selectedInnerBorderColor: theme.selectHalo,
  overlayLineColor: theme.text,
}

// The browser's own reading of a CSS colour, so two spellings of one colour compare equal.
const computedColour = (css) => {
  const probe = document.createElement('div')
  probe.style.color = css
  document.body.appendChild(probe)
  const c = getComputedStyle(probe).color
  probe.remove()
  return c
}

// ---- NVL -----------------------------------------------------------------------
let graphRequest = null // request id of the setGraph these reports belong to
let fit = armFit({ nodes: 0 })
let fitTimer = null // the fallback fit after a layout switch or Re-run layout
let viewportTimer = null // the viewport report waiting for the zoom or pan to rest
const container = document.getElementById('viz')
const fieldEdits = textFieldEdits(document, toHost)
const attachField = cfg.hostFieldEdits ? fieldEdits.attach : cfg.localFieldHistory ? attachLocalHistory : null
const popups = graphPopups(container, () => theme, toHost, attachField)
const nvl = new NVL(container, [], [], {
  renderer: 'canvas',
  layout: 'forceDirected',
  disableTelemetry: true,
  disableWebWorkers: true,
  // WebKitGTK under software GL reported WebGL 2 but collapsed the force
  // layout into a few pixels. Keep NVL's CPU path for this host (#75).
  ...(cfg.cpuLayout ? { disableWebGL: true } : {}),
  ...(styling() ? { styling: styling() } : {}),
}, {
  onLayoutDone: () => {
    fitIfPending('layoutDone')
    checkRendered('layoutDone')
  },
  // A fit's animation has ended: report where it left the viewport.
  onZoomTransitionDone: () => reportViewport(),
  onError: (e) => toHost({ t: 'error', message: `nvl: ${e?.message ?? e}` }),
})

const selectionNow = () => ({
  nodes: nvl.getSelectedNodes().map((n) => n.id),
  relationships: nvl.getSelectedRelationships().map((r) => r.id),
})
const counts = () => ({ nodes: nvl.getNodes().length, relationships: nvl.getRelationships().length })

// ---- gestures ------------------------------------------------------------------
const modifiers = (e) => ({ shift: !!e?.shiftKey, ctrl: !!e?.ctrlKey, alt: !!e?.altKey, meta: !!e?.metaKey })
const targetOf = (element) => {
  if (!element) return null
  return { kind: 'from' in element ? 'relationship' : 'node', id: element.id }
}
const pagePoint = (e) => {
  const r = container.getBoundingClientRect()
  return { x: e.clientX - r.left, y: e.clientY - r.top }
}

// NVL 2.1.2 exposes element positions in layout units, and pointer
// events in CSS pixels. Invert its clientPosition transform at this zoom.
const graphPoint = (at) => {
  const rect = container.getBoundingClientRect()
  const pan = nvl.getPan()
  const units = (window.devicePixelRatio || 1) / nvl.getScale()
  return { x: pan.x + (at.x - rect.width / 2) * units, y: pan.y + (at.y - rect.height / 2) * units }
}

let selftestDragDone = null // set while the self-test drags
const reportMoved = (ids, trusted) => {
  const set = new Set(ids)
  const positions = nvl.getNodePositions().filter((p) => set.has(p.id)).map(({ id, x, y }) => ({ id, x, y }))
  toHost({ t: 'nodesMoved', positions, trusted })
}

new ZoomInteraction(nvl).updateCallback('onZoomAndPan', () => reportViewport())

let hovered = null
const hover = new HoverInteraction(nvl, { drawShadowOnHover: true })
// Rust draws the tooltip (ADR-0011), so the page says where the pointer was when it
// moved onto an element, in the same CSS pixels a context menu uses.
hover.updateCallback('onHover', (element, _hits, e) => {
  const target = targetOf(element)
  const key = target ? `${target.kind}:${target.id}` : null
  if (key === hovered) return
  hovered = key
  const at = e && Number.isFinite(e.clientX) ? pagePoint(e) : null
  toHost({ t: 'hover', target, at })
})

const click = new ClickInteraction(nvl, { selectOnClick: true })
click.updateCallback('onNodeClick', (n, _hits, e) => {
  toHost({ t: 'nodeClick', id: n.id, modifiers: modifiers(e), trusted: !!e?.isTrusted })
  toHost({ t: 'selectionChanged', selection: selectionNow(), source: 'click' })
})
click.updateCallback('onRelationshipClick', (r, _hits, e) => {
  toHost({ t: 'relationshipClick', id: r.id, modifiers: modifiers(e) })
  toHost({ t: 'selectionChanged', selection: selectionNow(), source: 'click' })
})
click.updateCallback('onCanvasClick', (e) => {
  toHost({ t: 'canvasClick', modifiers: modifiers(e) })
  toHost({ t: 'selectionChanged', selection: selectionNow(), source: 'canvas' })
})
click.updateCallback('onNodeDoubleClick', (n, _hits, e) => {
  flushViewport()
  const at = Number.isFinite(e?.clientX) && Number.isFinite(e?.clientY) ? pagePoint(e) : null
  toHost({ t: 'nodeDoubleClick', id: n.id, modifiers: modifiers(e), at })
})
click.updateCallback('onCanvasDoubleClick', (e) => {
  flushViewport()
  const at = pagePoint(e)
  toHost({ t: 'canvasDoubleClick', at, position: graphPoint(at) })
})
const contextMenu = (element, e) => {
  flushViewport()
  const at = pagePoint(e)
  toHost({ t: 'contextMenu', at, target: targetOf(element), position: graphPoint(at) })
}
click.updateCallback('onNodeRightClick', (n, _hits, e) => contextMenu(n, e))
click.updateCallback('onRelationshipRightClick', (r, _hits, e) => contextMenu(r, e))
click.updateCallback('onCanvasRightClick', (e) => contextMenu(null, e))

// The app's context menus are its own (ADR-0011): WebKit's menu (Reload, Inspect
// Element) never shows. NVL's click handler already does this over the graph.
document.addEventListener('contextmenu', (e) => e.preventDefault())

// ---- keyboard (ADR-0010) ---------------------------------------------------------
// The page sees a key first while it has the keyboard. A key it does not use goes
// back to the app, where GPUI drops plain keys and keeps command shortcuts. The page
// tells Rust of each plain key it did not use with `unhandledKey`, so Rust can act.
const editable = (el) => !!el && (el.isContentEditable || ['INPUT', 'TEXTAREA', 'SELECT'].includes(el.tagName))

// The key probe (self-test and `--key-probe`): a log of every key and editing event
// the page sees, an optional text field, and an optional preventDefault on every key.
const probe = { on: false, preventDefault: false, keys: [], events: [], field: null, panel: null }
const probeLine = (s) => {
  if (!cfg.keyProbe) return
  if (!probe.panel) {
    probe.panel = document.createElement('pre')
    probe.panel.id = 'probe-log'
    document.body.appendChild(probe.panel)
  }
  probe.panel.textContent = [s, ...probe.panel.textContent.split('\n')].slice(0, 14).join('\n')
}
const showField = (show) => {
  // A fresh field owns a fresh history.
  if (probe.field) {
    probe.field.blur()
    probe.field.remove()
    probe.field = null
  }
  if (show) {
    probe.field = document.createElement('input')
    probe.field.id = 'probe-field'
    probe.field.placeholder = 'In-page text field'
    fieldEdits.attach(probe.field)
    document.body.appendChild(probe.field)
  }
  if (probe.field) probe.field.focus()
}
// The `key` values of a modifier key pressed alone; such a key down is not reported.
const MODIFIER_KEYS = new Set(['Meta', 'Control', 'Alt', 'Shift', 'CapsLock', 'Fn', 'FnLock', 'Hyper', 'Super', 'OS', 'AltGraph'])
const mods = (e) => Object.entries(modifiers(e)).filter(([, v]) => v).map(([k]) => k).join('+')

window.addEventListener('keydown', (e) => {
  if (probe.preventDefault && !editable(e.target)) e.preventDefault()
}, true)
window.addEventListener('keydown', (e) => {
  const inField = editable(e.target)
  const composing = e.isComposing || e.keyCode === 229
  if (probe.on) {
    probe.keys.push({ key: e.key, code: e.code, modifiers: modifiers(e), prevented: e.defaultPrevented, editable: inField, composing })
  }
  probeLine(`page keydown ${mods(e) ? mods(e) + '+' : ''}${e.key}${e.defaultPrevented ? ' prevented' : ''}${inField ? ' in-field' : ''}${composing ? ' composing' : ''}`)
  if (e.defaultPrevented || inField || composing) return
  // A modifier going down by itself is no key the app acts on (issue #123).
  if (MODIFIER_KEYS.has(e.key)) return
  if (e.key === 'ContextMenu') {
    const r = container.getBoundingClientRect()
    e.preventDefault()
    toHost({ t: 'contextMenu', at: { x: r.width / 2, y: r.height / 2 }, target: null, position: null })
    return
  }
  toHost({ t: 'unhandledKey', key: e.key, code: e.code, modifiers: modifiers(e), repeat: e.repeat })
})
for (const type of ['beforecopy', 'copy', 'cut', 'paste', 'beforeinput', 'input', 'compositionstart', 'compositionend']) {
  document.addEventListener(type, (e) => {
    // The probes use only the private clipboard, even for native browser commands.
    if ((cfg.selftest || cfg.keyProbe) && ['copy', 'cut', 'paste'].includes(type)) e.preventDefault()
    if (!probe.on && !cfg.keyProbe) return
    const detail = e.inputType ?? (typeof e.data === 'string' && type.startsWith('composition') ? e.data : '')
    if (probe.on) probe.events.push({ type, detail })
    probeLine(`page ${type}${detail ? ' ' + detail : ''}`)
  }, true)
}

// What a drag on the canvas does depends on the mode. Each mode owns its handlers.
let modeHandlers = []
const dragHandler = () => {
  const drag = new DragNodeInteraction(nvl)
  // onDragEnd nodes carry ids only; positions are read back from NVL. A dragged node
  // stays where it was dropped, here and in Rust's model.
  drag.updateCallback('onDragEnd', (ns, e) => {
    const ids = ns.map((n) => n.id)
    ids.forEach((id) => nvl.pinNode(id))
    reportMoved(ids, !!e?.isTrusted)
    if (selftestDragDone) { selftestDragDone(); selftestDragDone = null }
  })
  return drag
}
const setMode = (mode) => {
  modeHandlers.forEach((h) => h.destroy())
  modeHandlers = []
  if (mode === 'pan') {
    const pan = new PanInteraction(nvl)
    pan.updateCallback('onPan', () => { popups.dismiss(); reportViewport() })
    modeHandlers.push(pan, dragHandler())
  } else if (mode === 'select') {
    const box = new BoxSelectInteraction(nvl, { selectOnRelease: true })
    box.updateCallback('onBoxSelect', () => toHost({ t: 'selectionChanged', selection: selectionNow(), source: 'box' }))
    modeHandlers.push(box, dragHandler())
  } else if (mode === 'draw') {
    const draw = new DrawInteraction(nvl)
    draw.updateCallback('onDrawEnded', (rel, node, e) => {
      if (!rel) return
      // NVL has drawn the proposal into the graph; take it out again. Rust stages it
      // and sends it back with `add` if it accepts it.
      // NVL 2.1.2 inserts the provisional node at (0, 0). Use the actual
      // release point, in the same coordinates as a canvas double click.
      const at = node ? graphPoint(pagePoint(e)) : null
      nvl.removeRelationshipsWithIds([rel.id])
      if (node) nvl.removeNodesWithIds([node.id])
      flushViewport()
      toHost({
        t: 'drawEnded',
        from: rel.from,
        to: node ? null : rel.to,
        at,
      })
    })
    modeHandlers.push(draw)
  } else {
    throw new Error(`unknown mode ${mode}`)
  }
}
setMode('pan')

new ResizeObserver(() => {
  toHost({ t: 'resized', width: container.clientWidth, height: container.clientHeight })
  fitIfPending('resize')
}).observe(container)

// ---- fit -----------------------------------------------------------------------
// A fit always shows every node it is given (issue #266). NVL draws captions only past
// about 15.6 px of node radius, so a fitted graph of many nodes shows none until the
// person zooms in. A small graph is zoomed in as far as it still fits whole, up to
// NVL's natural size (issue #315): `fitZoom` gives the fit its lowest zoom, and NVL
// zooms to the larger of that and its own fit, in the same animation.
function fitNodes(ids, fresh = false) {
  const set = new Set(ids)
  const radius = ids.reduce((r, id) => Math.max(r, nodes.get(id)?.size ?? nvl.getNodeById(id)?.size ?? 25), 0)
  const positions = nvl.getNodePositions().filter((p) => set.has(p.id))
  const fit = fitLayout({
    positions,
    layout,
    fresh: fresh && positions.length === ids.length,
    captions: style.nodeCaptions,
    // A drag pins in NVL before Rust gets the move.
    pinned: fresh && ids.some((id) => nodes.get(id)?.pinned || nvl.getNodeById(id)?.pinned),
    radius,
    width: container.clientWidth,
    height: container.clientHeight,
    pixelRatio: window.devicePixelRatio || 1,
  })
  if (fit.positions) nvl.setNodePositions(fit.positions, false)
  nvl.fit(ids, fit.zoom ? { minZoom: fit.zoom } : undefined)
  // The fit animates; its end reports the viewport (onZoomTransitionDone). This later
  // report covers an animation whose end never comes, as in a hidden window.
  reportViewport(FIT_REPORT_MS)
}

// ---- viewport (issue #165) -------------------------------------------------------
// The page tells Rust its zoom and pan after any change, once the change has rested
// for VIEWPORT_REST_MS, so Rust can give each graph tab back the viewport it was left
// with. Rust sends that viewport with `setViewport` after the tab's graph, and the page
// shows it where it would have fitted the graph (./fit_plan.js, fitOrRestore).
const VIEWPORT_REST_MS = 150
const FIT_REPORT_MS = 1000
// The settled layout is not a set of user moves. Report it once at rest,
// never on each tick of the layout or each change of the viewport.
function reportPositions() {
  if (graphRequest === null || !nodes.size) return
  const positions = nvl.getNodePositions().map(({ id, x, y }) => ({ id, x, y }))
  if (positions.length !== nodes.size || positions.some((p) => !Number.isFinite(p.x) || !Number.isFinite(p.y))) return
  toHost({ t: 'layoutPositions', setGraph: graphRequest, positions })
}
function sendViewport() {
  clearTimeout(viewportTimer)
  viewportTimer = null
  const zoom = nvl.getScale()
  const pan = nvl.getPan()
  if (![zoom, pan?.x, pan?.y].every(Number.isFinite)) return
  if (graphRequest !== null) toHost({ t: 'viewport', setGraph: graphRequest, zoom, panX: pan.x, panY: pan.y })
}
function reportViewport(delay = VIEWPORT_REST_MS) {
  clearTimeout(viewportTimer)
  viewportTimer = setTimeout(sendViewport, delay)
}
// Send the last viewport before replacing a graph or asking Rust to open
// an editor. A late report would dismiss a popup that just opened.
function flushViewport() {
  if (viewportTimer !== null) sendViewport()
}
function showViewport(v) {
  nvl.setZoomAndPan(v.zoom, v.panX, v.panY)
  reportViewport()
}
// Recompute the viewport on every fit because the node can move between
// the timer, layout completion and the first nonzero resize (issue #436).
function focusViewport(id) {
  if (!nodes.has(id)) return null
  return focusView({ position: nvl.getNodePositions().find((p) => p.id === id) })
}

// A new graph is fitted whole once its first layout settles, without pressing Fit, and
// so is the graph after a layout switch or Re-run layout (issue #314). `fit.pending` is
// armed by setGraph, setLayout and relayout; ./fit_plan.js says when to fit and when
// the fit is done. Nothing else refits: an update, a restyle, a selection or an
// ordinary resize keeps the person's viewport. (`fit.pending` and `fit.settled` are
// declared above NVL, whose layoutDone callback reads them.)
function fitIfPending(why) {
  const step = advanceFit(fit, {
    why, width: container.clientWidth, height: container.clientHeight,
    moving: why === 'timer' && nvl.isLayoutMoving(),
  }, focusViewport)
  fit = step.state
  if (step.action === 'fit') fitNodes(nvl.getNodes().map((n) => n.id), step.fresh)
  else if (step.action === 'show') showViewport(step.view)
  // A deferred final fit can move nodes after the initial position report.
  if (step.report) reportPositions()
}

// Arms the fit for a layout that is about to start. Called before NVL is told to lay
// out, since NVL may report the layout done at once. A layout that never reports done
// (a hierarchical layout, or one with nothing to move) is fitted by the 3 s timer, which
// takes a layout that has stopped moving as settled.
function armLayoutFit() {
  fit = armFit({ nodes: nvl.getNodes().length }, fit.pending)
  clearTimeout(fitTimer)
  fitTimer = fit.pending ? setTimeout(() => fitIfPending('timer'), 3000) : null
}

// ---- render check --------------------------------------------------------------
// After each setGraph, samples NVL's live on-screen canvases (not getImageDataUrl,
// which redraws off screen) and checks they are visible: CSS visibility, inside the
// viewport, and hit-testable at the first node (elementFromPoint). It cannot prove that
// the OS composited the web view into the window; only a screenshot shows that.
let renderPending = false
let renderTimer = null
function liveCanvasReport() {
  const canvases = [...container.querySelectorAll('canvas')]
  const vw = window.innerWidth, vh = window.innerHeight
  const visible = canvases.filter((c) => {
    const r = c.getBoundingClientRect()
    const cssOk = c.checkVisibility ? c.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true }) : true
    return cssOk && r.width > 0 && r.height > 0 && r.right > 0 && r.bottom > 0 && r.left < vw && r.top < vh
  })
  const seen = new Set()
  for (const c of visible) {
    if (!c.width || !c.height) continue
    const t = document.createElement('canvas')
    t.width = c.width; t.height = c.height
    const g = t.getContext('2d')
    g.drawImage(c, 0, 0)
    const d = g.getImageData(0, 0, t.width, t.height).data
    for (let i = 0; i < d.length && seen.size < 64; i += 4 * 61) if (d[i + 3] > 0) seen.add((d[i] << 16) | (d[i + 1] << 8) | d[i + 2])
  }
  const n = nvl.getNodes()[0]
  const rect = container.getBoundingClientRect()
  const hit = n?.clientPosition ? document.elementFromPoint(rect.left + n.clientPosition.x, rect.top + n.clientPosition.y) : null
  // NVL stacks its canvases in wrapper elements, and which layer is on top depends on
  // the zoom, so any element inside the graph container counts.
  const hitOk = !!hit && hit !== container && container.contains(hit)
  const name = (el) => el.tagName.toLowerCase() + (el.id ? '#' + el.id : '') + (el.className && typeof el.className === 'string' ? '.' + el.className.split(' ')[0] : '')
  return { canvases: canvases.length, visibleCanvases: visible.length, colours: seen.size, hitOk, hit: hit ? name(hit) : 'none' }
}

function checkRendered(why) {
  if (!renderPending) return
  renderPending = false
  clearTimeout(renderTimer)
  // The timer came before the layout settled: fit now, and layoutDone fits again.
  if (why === 'timer3s') fitIfPending('timer')
  // Retry for up to ~2 s of frames: NVL paints on requestAnimationFrame after layout and fit.
  let tries = 0
  const attempt = () => {
    const r = liveCanvasReport()
    // Node fills and captions give many colours; one or two means blank.
    const nonBlank = r.visibleCanvases > 0 && r.colours > 2 && r.hitOk
    if (!nonBlank && ++tries < 40) return setTimeout(attempt, 50)
    const { nodes: nodeCount, relationships: relationshipCount } = counts()
    toHost({ t: 'rendered', nodeCount, relationshipCount, nonBlank, colours: r.colours, why: `${why} live=${r.visibleCanvases}/${r.canvases} hit=${r.hit}` })
  }
  requestAnimationFrame(() => requestAnimationFrame(attempt))
}

// ---- commands ------------------------------------------------------------------
function setGraph(m) {
  // A viewport report still waiting is about the graph going away: it goes first, so
  // Rust files it under the tab being left (issue #165).
  flushViewport()
  if (!fit.settled && !nvl.isLayoutMoving()) reportPositions()
  graphRequest = null
  nvl.removeRelationshipsWithIds(nvl.getRelationships().map((r) => r.id))
  nvl.removeNodesWithIds(nvl.getNodes().map((n) => n.id))
  // Returning to a tab uses the exact coordinates Rust kept. Free layout
  // leaves them in place without pinning anything. A new graph, a structural
  // change or a layout command uses the tab's chosen algorithm again.
  const restoring = m.positions.length > 0
  layout = m.layout
  nvl.setLayout(restoring ? 'free' : layout)
  nodes.clear()
  rels.clear()
  m.nodes.forEach((n) => nodes.set(n.id, n))
  m.relationships.forEach((r) => rels.set(r.id, r))
  const sn = new Set(m.selection.nodes), sr = new Set(m.selection.relationships)
  nvl.addAndUpdateElementsInGraph(m.nodes.map((n) => nvlNode(n, sn.has(n.id))), m.relationships.map((r) => nvlRel(r, sr.has(r.id))))
  if (restoring) nvl.setNodePositions(m.positions, false)
  graphRequest = m.reqId
  renderPending = m.nodes.length > 0
  fit = armFit({ nodes: m.nodes.length, restored: restoring })
  // A layout switch's fallback fit does not carry over to a new graph.
  clearTimeout(fitTimer)
  fitTimer = null
  clearTimeout(renderTimer)
  if (restoring) checkRendered('restored')
  else if (renderPending) renderTimer = setTimeout(() => checkRendered('timer3s'), 3000)
  return { ...counts(), selection: selectionNow() }
}

const pendingId = (id) => /^pending:[1-9][0-9]*$/.test(id)

// A preview is a delta over the settled result, not a new layout. As on
// viewport restoration, use free until a real change or layout request.
// Keep 'layout' intact so Re-run and normal expansion still use the chosen one.
function prepareDelta(nodeIds, relationshipIds) {
  if (!(nodeIds.length || relationshipIds.length)) return
  if (nodeIds.every(pendingId) && relationshipIds.every(pendingId)) {
    nvl.setLayout('free')
  } else {
    fit.settled = false
    nvl.setLayout(layout)
  }
}

function upsert(m) {
  if (m.cmd === 'add') prepareDelta(m.nodes.map((n) => n.id), m.relationships.map((r) => r.id))
  m.nodes.forEach((n) => nodes.set(n.id, n))
  m.relationships.forEach((r) => rels.set(r.id, r))
  nvl.addAndUpdateElementsInGraph(m.nodes.map((n) => nvlNode(n)), m.relationships.map((r) => nvlRel(r)))
  const placed = m.nodes.filter((n) => pendingId(n.id) && n.pinned).map((n) => ({ id: n.id, ...n.pinned }))
  if (placed.length) nvl.setNodePositions(placed, false)
  return counts()
}

function setSelection(selection) {
  const wantNodes = new Set(selection.nodes.filter((id) => nodes.has(id)))
  const wantRels = new Set(selection.relationships.filter((id) => rels.has(id)))
  const nodeUpdates = [
    ...nvl.getSelectedNodes().filter((n) => !wantNodes.has(n.id)).map((n) => ({ id: n.id, selected: false })),
    ...[...wantNodes].map((id) => ({ id, selected: true })),
  ]
  const relUpdates = [
    ...nvl.getSelectedRelationships().filter((r) => !wantRels.has(r.id)).map((r) => ({ id: r.id, selected: false })),
    ...[...wantRels].map((id) => ({ id, selected: true })),
  ]
  nvl.updateElementsInGraph(nodeUpdates, relUpdates)
  return selectionNow()
}

function restyle() {
  nvl.updateElementsInGraph([...nodes.values()].map((n) => nvlNode(n)), [...rels.values()].map((r) => nvlRel(r)))
}

// Lets every node go and lays the graph out again (issue #33). NVL re-runs a layout
// only when its type changes, so a settled force layout is woken with the nodes'
// own positions, and any other layout is left and taken again.
let layout = 'forceDirected'
function relayout() {
  const ids = nvl.getNodes().map((n) => n.id)
  for (const [id, n] of nodes) if (n.pinned) nodes.set(id, { ...n, pinned: null })
  nvl.unPinNode(ids)
  // The graph is fitted again once the new layout settles (issue #314).
  if (layout === 'forceDirected') {
    armLayoutFit()
    nvl.setLayout(layout)
    nvl.setNodePositions(nvl.getNodePositions().map(({ id, x, y }) => ({ id, x, y })), true)
  } else {
    nvl.setLayout(layout === 'free' ? 'forceDirected' : 'free')
    // Armed after the stop-over layout, so its own layoutDone does not take the fit.
    armLayoutFit()
    nvl.setLayout(layout)
  }
  return { nodes: ids.length, layout }
}

function setTheme(t) {
  theme = t
  const s = document.documentElement.style
  s.setProperty('--canvas', t.canvas)
  s.setProperty('--text', t.text)
  restyle()
  // Read back what the page and NVL now use.
  const background = getComputedStyle(document.body).backgroundColor
  const first = nvl.getNodes()[0]
  const nodeColour = first ? nvl.getNodeById(first.id).color : null
  const wantNode = first ? nodeFill(nodes.get(first.id)) : null
  const ok = background === computedColour(t.canvas) && nodeColour === wantNode
  return { ok, detail: { appearance: t.appearance, background, nodeColour } }
}

// Self-test only: a click on a node made of DOM mouse events, so NVL's own click
// handler decides what was hit and reports it.
function selftestClick(id) {
  const n = nvl.getNodes().find((q) => q.id === id)
  if (!n?.clientPosition) throw new Error(`node ${id} is not on screen`)
  const rect = container.getBoundingClientRect()
  const x = rect.left + n.clientPosition.x, y = rect.top + n.clientPosition.y
  const target = document.elementFromPoint(x, y) ?? container
  const ev = (type, buttons) => new MouseEvent(type, { bubbles: true, cancelable: true, clientX: x, clientY: y, button: 0, buttons, view: window })
  target.dispatchEvent(ev('mousedown', 1))
  target.dispatchEvent(ev('mouseup', 0))
  target.dispatchEvent(ev('click', 0))
  return { node: id, at: [x, y], hit: target.tagName.toLowerCase() }
}

// Self-test only: drags the first node with DOM mouse events. Resolves with the path
// that moved it: NVL's drag handler, or the API when the handler did not fire.
function selftestDrag() {
  const n = nvl.getNodes()[0]
  const rect = container.getBoundingClientRect()
  const x0 = rect.left + n.clientPosition.x, y0 = rect.top + n.clientPosition.y
  const target = container.querySelector('canvas:last-of-type') ?? container
  const ev = (type, x, y, buttons) => new MouseEvent(type, { bubbles: true, cancelable: true, clientX: x, clientY: y, button: 0, buttons, view: window })
  return new Promise((resolve) => {
    let done = false
    selftestDragDone = () => { done = true; resolve({ node: n.id, path: 'dom-events' }) }
    target.dispatchEvent(ev('mousedown', x0, y0, 1))
    for (let i = 1; i <= 6; i++) target.dispatchEvent(ev('mousemove', x0 + i * 10, y0 + i * 5, 1))
    target.dispatchEvent(ev('mouseup', x0 + 60, y0 + 30, 0))
    setTimeout(() => {
      if (done) return
      selftestDragDone = null
      const p = nvl.getNodePositions().find((q) => q.id === n.id)
      nvl.setNodePositions([{ id: n.id, x: p.x + 60, y: p.y + 30, pinned: true }], true)
      reportMoved([n.id], false)
      resolve({ node: n.id, path: 'api-fallback' })
    }, 1000)
  })
}

// Each handler returns the acknowledgement's detail, `{ ok, detail }` to say whether
// it worked, or a promise of either. A throw becomes an error message and a refusal.
const handlers = {
  setGraph: (m) => setGraph(m),
  add: (m) => upsert(m),
  update: (m) => upsert(m),
  remove: (m) => {
    prepareDelta(m.nodes, m.relationships)
    m.relationships.forEach((id) => rels.delete(id))
    m.nodes.forEach((id) => nodes.delete(id))
    nvl.removeRelationshipsWithIds(m.relationships)
    nvl.removeNodesWithIds(m.nodes)
    return counts()
  },
  setSelection: (m) => setSelection(m.selection),
  setStyle: (m) => { style = m.style; restyle(); return style },
  setLayout: (m) => {
    layout = m.layout
    // The graph is fitted again once the new layout settles (issue #314).
    armLayoutFit()
    nvl.setLayout(m.layout)
    return { layout: m.layout }
  },
  relayout: () => relayout(),
  fit: (m) => {
    fitNodes(m.nodes.length > 0 ? m.nodes : nvl.getNodes().map((n) => n.id))
    // The page's own report of its size and visibility, after one animation frame
    // when one comes within 200 ms. WebKit throttles animation frames in a window
    // that is hidden or covered, so `frame` says whether one came (issue #122).
    return new Promise((resolve) => {
      let done = false
      const report = (frame) => {
        if (done) return
        done = true
        resolve({
          nodes: nvl.getNodes().length,
          scale: nvl.getScale(),
          width: container.clientWidth,
          height: container.clientHeight,
          visible: document.visibilityState,
          frame,
        })
      }
      requestAnimationFrame(() => report(true))
      setTimeout(() => report(false), 200)
    })
  },
  zoom: (m) => { nvl.setZoom(m.scale); reportViewport(); return { scale: nvl.getScale() } },
  zoomBy: (m) => { nvl.setZoom(nvl.getScale() * m.factor); reportViewport(); return { scale: nvl.getScale() } },
  setViewport: (m) => {
    const viewport = { zoom: m.zoom, panX: m.panX, panY: m.panY }
    const arrival = viewportOnArrival({ pending: !!fit.pending, viewport })
    if (fit.pending) fit.pending.viewport = arrival.viewport
    if (arrival.show) showViewport(viewport)
    return { shown: arrival.show, scale: nvl.getScale() }
  },
  // Centres a node in the fit's place (issue #436): kept for the fit that is waiting,
  // with any saved viewport as a fallback, or shown now if no fit is waiting.
  focus: (m) => {
    if (fit.pending) {
      fit.pending.focus = m.node
      return { shown: false, held: nodes.has(m.node) }
    }
    const view = focusViewport(m.node)
    if (view) showViewport(view)
    return { shown: view !== null, held: nodes.has(m.node), scale: nvl.getScale() }
  },
  setMode: (m) => { setMode(m.mode); return { mode: m.mode } },
  setTheme: (m) => setTheme(m.theme),
  setPopup: (m) => { popups.show(m.popup); return {} },
  selftestClick: (m) => selftestClick(m.node),
  selftestDrag: () => selftestDrag(),
  selftestReload: () => { setTimeout(() => location.reload(), 50); return {} },
  selftestThrow: (m) => {
    if (!m.asynchronous) throw new Error('selftest: a deliberate error inside a command')
    setTimeout(() => { throw new Error('selftest: a deliberate error outside any command') }, 0)
    return {}
  },
  offlineReport: () => {
    // In WKWebView the resource timing list is empty for custom-scheme loads, so
    // `names` proves nothing there; the CSP listener and Rust's request log do.
    toHost({ t: 'resources', origin: location.href, names: performance.getEntriesByType('resource').map((e) => e.name) })
    return {}
  },
  keyProbe: (m) => {
    probe.on = true
    probe.preventDefault = m.preventDefault
    probe.keys = []
    probe.events = []
    showField(m.field)
    probeLine(`page probe field=${m.field} preventDefault=${m.preventDefault}`)
    return { field: !!probe.field, hasFocus: document.hasFocus() }
  },
  editField: (m) => fieldEdits.apply(m),
  keyReport: () => ({
    keys: probe.keys,
    events: probe.events,
    field: probe.field ? probe.field.value : null,
    fieldSettings: probe.field && {
      autocorrect: probe.field.getAttribute('autocorrect'),
      autocapitalize: probe.field.getAttribute('autocapitalize'),
      spellcheck: probe.field.spellcheck,
    },
    selected: probe.field && probe.field.value.slice(probe.field.selectionStart, probe.field.selectionEnd),
    hasFocus: document.hasFocus(),
    active: document.activeElement ? document.activeElement.tagName.toLowerCase() : null,
  }),
}

const ack = (m, ok, detail) => {
  if (m.reqId === null || m.reqId === undefined) return
  // Self-test sabotage: drop one acknowledgement, so Rust's watchdog must fire.
  if (cfg.sabotage && m.cmd === 'add') return
  toHost({ t: 'ack', cmd: m.cmd, reqId: m.reqId, ok, detail: detail ?? null })
}
const settle = (m, result) => {
  if (result && typeof result === 'object' && 'ok' in result && 'detail' in result) ack(m, result.ok, result.detail)
  else ack(m, true, result)
}
const fail = (m, e) => {
  toHost({ t: 'error', message: `receive(${m?.cmd}): ${e?.message ?? e}` })
  ack(m, false, `${e?.message ?? e}`)
}

function receive(m) {
  const problems = checkCommand(m)
  if (problems.length > 0) {
    toHost({ t: 'error', message: `receive: ${problems.join('; ')}` })
    if (m && typeof m === 'object' && 'reqId' in m && typeof m.cmd === 'string') ack(m, false, problems)
    return
  }
  try {
    if (['setGraph', 'setLayout', 'setMode', 'fit', 'zoom', 'zoomBy', 'setViewport', 'focus', 'relayout', 'setTheme'].includes(m.cmd)) popups.dismiss()
    const result = handlers[m.cmd](m)
    if (result instanceof Promise) result.then((r) => settle(m, r), (e) => fail(m, e))
    else settle(m, result)
  } catch (e) {
    fail(m, e)
  }
}

const early = window.nvlBridge?.early ?? []
window.nvlBridge = { receive }
early.forEach(receive)

toHost({
  t: 'ready',
  version: BRIDGE_VERSION,
  width: container.clientWidth,
  height: container.clientHeight,
  webgl2: !!document.createElement('canvas').getContext('webgl2'),
  href: location.href,
})
