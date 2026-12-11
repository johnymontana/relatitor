// NVL page hosted inside a GPUI window (wry WKWebView / WebView2 / WebKitGTK).
// Bridge: JS -> Rust via window.ipc.postMessage(JSON); Rust -> JS via window.nvlBridge.receive(obj).
import { NVL } from '@neo4j-nvl/base'
import {
  ZoomInteraction, PanInteraction, DragNodeInteraction, ClickInteraction,
  HoverInteraction, BoxSelectInteraction, DrawInteraction,
} from '@neo4j-nvl/interaction-handlers'

const cfg = window.__RELATITOR ?? { selftest: false, sabotage: false }

const toHost = (msg) => {
  const s = JSON.stringify(msg)
  if (window.ipc?.postMessage) window.ipc.postMessage(s)
  else if (window.webkit?.messageHandlers?.nvl) window.webkit.messageHandlers.nvl.postMessage(s)
  else if (window.chrome?.webview) window.chrome.webview.postMessage(s)
  else console.log('[no host]', s)
}

// error / CSP-violation / unhandledrejection listeners are installed by the host's
// initialization script (src/host.rs), which runs before any page markup is parsed, so a
// blocked static resource in index.html is reported too. Fallback for a plain browser:
if (!window.__RELATITOR_GUARDS) {
  window.addEventListener('error', (e) => toHost({ t: 'error', msg: `${e.message} @${e.filename}:${e.lineno}` }))
  document.addEventListener('securitypolicyviolation', (e) => toHost({ t: 'error', msg: `CSP blocked ${e.violatedDirective}: ${e.blockedURI}` }))
  window.addEventListener('unhandledrejection', (e) => toHost({ t: 'error', msg: `unhandledrejection: ${e.reason}` }))
}

// Styling by label is host-side: NVL nodes have no labels field.
const LABEL_COLORS = { Person: '#4C8EDA', Movie: '#F79767', Genre: '#57C7E3', New: '#8DCC93' }
const props = new Map() // id -> { labels, properties } (NVL keeps only visual fields)
const styleNode = (n) => ({ id: n.id, color: LABEL_COLORS[n.labels?.[0]] ?? '#A5ABB6', caption: n.properties?.name ?? n.id, size: 30 })
const styleRel = (r) => ({ id: r.id, from: r.from, to: r.to, caption: r.type })
const remember = (n) => props.set(n.id, { labels: n.labels ?? [], properties: n.properties ?? {} })

const nodes = [
  { id: 'p1', labels: ['Person'], properties: { name: 'Keanu', born: 1964 } },
  { id: 'p2', labels: ['Person'], properties: { name: 'Carrie', born: 1967 } },
  { id: 'p3', labels: ['Person'], properties: { name: 'Lana', born: 1965 } },
  { id: 'm1', labels: ['Movie'], properties: { name: 'The Matrix', released: 1999 } },
  { id: 'm2', labels: ['Movie'], properties: { name: 'Speed', released: 1994 } },
  { id: 'g1', labels: ['Genre'], properties: { name: 'Sci-Fi' } },
]
const rels = [
  { id: 'r1', from: 'p1', to: 'm1', type: 'ACTED_IN' },
  { id: 'r2', from: 'p2', to: 'm1', type: 'ACTED_IN' },
  { id: 'r3', from: 'p3', to: 'm1', type: 'DIRECTED' },
  { id: 'r4', from: 'p1', to: 'm2', type: 'ACTED_IN' },
  { id: 'r5', from: 'm1', to: 'g1', type: 'IN_GENRE' },
  { id: 'r6', from: 'm2', to: 'g1', type: 'IN_GENRE' },
]
nodes.forEach(remember)

const container = document.getElementById('viz')
let renderedSent = false
const nvl = new NVL(container, nodes.map(styleNode), rels.map(styleRel), {
  renderer: 'canvas',
  layout: 'forceDirected',
  disableTelemetry: true,
  disableWebWorkers: true,
}, {
  onLayoutDone: () => checkRendered('layoutDone'),
  onError: (e) => toHost({ t: 'error', msg: `nvl: ${e?.message ?? e}` }),
})
setTimeout(() => checkRendered('timer3s'), 3000)
// NVL has no public layout getter; record what is actually applied (DrawInteraction calls
// nvl.setLayout('free') itself), so the 'mode' ack reports real state.
let currentLayout = 'forceDirected'
{
  const setLayout = nvl.setLayout.bind(nvl)
  nvl.setLayout = (l) => { currentLayout = l; return setLayout(l) }
}

// ---- interactions --------------------------------------------------------
const reportNodeClick = (node, synthetic) => {
  const p = props.get(node.id) ?? { labels: [], properties: {} }
  toHost({ t: 'nodeClick', id: node.id, labels: p.labels, properties: p.properties, synthetic })
}
let dragFired = null // resolver used by the self-test
const reportMoved = (ids, synthetic) => {
  const set = new Set(ids)
  const positions = nvl.getNodePositions().filter((p) => set.has(p.id)).map(({ id, x, y }) => ({ id, x, y }))
  toHost({ t: 'nodesMoved', positions, synthetic })
}

new ZoomInteraction(nvl)
let pan = new PanInteraction(nvl)
new HoverInteraction(nvl, { drawShadowOnHover: true })
const click = new ClickInteraction(nvl, { selectOnClick: true })
click.updateCallback('onNodeClick', (n) => reportNodeClick(n, false))
click.updateCallback('onCanvasClick', () => toHost({ t: 'canvasClick' }))

let drag = null, box = null, draw = null
const wireSelect = () => {
  drag = new DragNodeInteraction(nvl)
  // onDragEnd nodes carry ids only; positions are read back from NVL.
  drag.updateCallback('onDragEnd', (ns) => {
    const ids = ns.map((n) => n.id)
    if (dragFired) { dragFired(ids); dragFired = null } else reportMoved(ids, false)
  })
  box = new BoxSelectInteraction(nvl, { selectOnRelease: true })
}
wireSelect()
// DrawInteraction is exported but @internal; it forces layout 'free' and mints random ids.
const setMode = (mode) => {
  const wasDraw = draw !== null
  draw?.destroy(); drag?.destroy(); box?.destroy(); draw = drag = box = null
  if (mode === 'draw') {
    // Found with real input: PanInteraction and DrawInteraction both act on the same drag,
    // so the canvas pans under the stroke and the drop never lands on an existing node.
    pan?.destroy(); pan = null
    draw = new DrawInteraction(nvl)
    draw.updateCallback('onDrawEnded', (rel, node) => {
      if (node) remember({ id: node.id, labels: ['New'], properties: {} })
      toHost({ t: 'drawEnded', rel: rel && { id: rel.id, from: rel.from, to: rel.to }, node: node && { id: node.id } })
    })
  } else {
    if (!pan) pan = new PanInteraction(nvl)
    wireSelect()
    if (wasDraw) nvl.setLayout('forceDirected') // DrawInteraction forced 'free'; restore
  }
  return { mode, layout: currentLayout, draw: draw !== null, drag: drag !== null, box: box !== null }
}

// Real-input pass: report every key the page receives, so focus routing can be observed.
window.addEventListener('keydown', (e) => toHost({ t: 'key', key: e.key, meta: e.metaKey, ctrl: e.ctrlKey, shift: e.shiftKey, alt: e.altKey }))

new ResizeObserver(() => toHost({ t: 'resized', w: container.clientWidth, h: container.clientHeight })).observe(container)

// ---- render check ----------------------------------------------------------
// Samples NVL's LIVE on-screen canvases (not getImageDataUrl, which redraws off-screen),
// and checks they are actually visible: CSS visibility/opacity/display, inside the
// viewport, and hit-testable at the first node's position (elementFromPoint).
// This still cannot prove the OS composited the web view into the window; on-screen
// compositing is evidenced by screenshots only (see README).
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
  const hitOk = !!hit && hit.tagName === 'CANVAS' && container.contains(hit)
  return { canvases: canvases.length, visibleCanvases: visible.length, colours: seen.size, hitOk, hit: hit ? hit.tagName.toLowerCase() + (hit.id ? '#' + hit.id : '') : 'none' }
}

function checkRendered(why) {
  if (renderedSent) return
  renderedSent = true
  nvl.fit(nvl.getNodes().map((n) => n.id))
  // Retry for up to ~2 s of frames: NVL paints on rAF after layout/fit.
  let tries = 0
  const attempt = () => {
    const r = liveCanvasReport()
    // Painted node fills + captions + background give many colours; 1 means blank.
    const nonBlank = r.visibleCanvases > 0 && r.colours > 2 && r.hitOk
    if (!nonBlank && ++tries < 40) return setTimeout(attempt, 50)
    toHost({ t: 'rendered', nodeCount: nvl.getNodes().length, relCount: nvl.getRelationships().length, nonBlank, colours: r.colours, why: `${why} live=${r.visibleCanvases}/${r.canvases} hit=${r.hit}` })
    if (cfg.selftest) {
      const first = nvl.getNodes()[0]
      reportNodeClick(first, true) // same function as the real ClickInteraction handler
    }
  }
  requestAnimationFrame(() => requestAnimationFrame(attempt))
}

// ---- synthetic drag (self-test) -------------------------------------------
function selftestDrag(reqId) {
  const n = nvl.getNodes()[0]
  const rect = container.getBoundingClientRect()
  const x0 = rect.left + n.clientPosition.x, y0 = rect.top + n.clientPosition.y
  const target = container.querySelector('canvas:last-of-type') ?? container
  const ev = (type, x, y, buttons) => new MouseEvent(type, { bubbles: true, cancelable: true, clientX: x, clientY: y, button: 0, buttons, view: window })
  let done = false
  dragFired = (ids) => { done = true; reportMoved(ids, 'dom-events') }
  target.dispatchEvent(ev('mousedown', x0, y0, 1))
  for (let i = 1; i <= 6; i++) target.dispatchEvent(ev('mousemove', x0 + i * 10, y0 + i * 5, 1))
  target.dispatchEvent(ev('mouseup', x0 + 60, y0 + 30, 0))
  setTimeout(() => {
    if (done) return
    dragFired = null
    const p = nvl.getNodePositions().find((q) => q.id === n.id)
    nvl.setNodePositions([{ id: n.id, x: p.x + 60, y: p.y + 30, pinned: true }], true)
    reportMoved([n.id], 'api-fallback')
  }, 1000)
  return { node: n.id, at: [x0, y0] }
}

// ---- inbound bridge --------------------------------------------------------
const ack = (cmd, reqId, ok, detail) => toHost({ t: 'ack', cmd, reqId, ok, detail })
window.nvlBridge = {
  receive(m) {
    try {
      switch (m.cmd) {
        case 'addNodeAndRel': {
          remember(m.node)
          const before = nvl.getNodes().length
          nvl.addAndUpdateElementsInGraph([styleNode(m.node)], [styleRel(m.rel)])
          const ids = nvl.getNodes().map((n) => n.id) // read back from NVL, not from our own state
          if (cfg.sabotage) return // deliberately drop the ack so the watchdog fires
          ack(m.cmd, m.reqId, ids.length === before + 1 && ids.includes(m.node.id), { nodes: ids.length, rels: nvl.getRelationships().length, hasNew: ids.includes(m.node.id) })
          break
        }
        case 'fit': {
          const ids = nvl.getNodes().map((n) => n.id)
          nvl.fit(ids)
          ack(m.cmd, m.reqId, true, { nodes: ids.length, scale: nvl.getScale() })
          break
        }
        case 'mode': {
          const st = setMode(m.value) // state read back after the switch
          const ok = m.value === 'draw' ? (st.draw && !st.drag && !st.box && st.layout === 'free') : (!st.draw && st.drag && st.box)
          ack(m.cmd, m.reqId, ok, st)
          break
        }
        case 'selftestDrag':
          ack(m.cmd, m.reqId, true, selftestDrag(m.reqId))
          break
        case 'offlineReport':
          // NB: in WKWebView the resource timing list is empty for custom-scheme loads, so
          // `names` is uninformative there; the CSP listener and Rust's served/404 log carry the check.
          toHost({ t: 'resources', origin: location.href, names: performance.getEntriesByType('resource').map((e) => e.name) })
          break
        default:
          ack(m.cmd, m.reqId, false, 'unknown cmd')
      }
    } catch (e) {
      toHost({ t: 'error', msg: `receive(${m.cmd}): ${e?.message ?? e}` })
    }
  },
}

toHost({ t: 'ready', w: container.clientWidth, h: container.clientHeight, webgl2: !!document.createElement('canvas').getContext('webgl2'), href: location.href })
