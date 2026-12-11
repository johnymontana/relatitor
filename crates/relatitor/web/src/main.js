// The graph surface page: NVL inside a web view in the GPUI window (ADR-0008).
//
// Rust owns the graph and the page is a view (ADR-0009). Before this script runs, the
// app's initialization script sets window.__RELATITOR to the run options, the theme
// and the graph, and installs error, CSP-violation and unhandled-rejection listeners.
//
// Bridge: page -> Rust with window.ipc.postMessage(JSON); Rust -> page with
// window.nvlBridge.receive(obj). The Rust half is crates/relatitor/src/graph/bridge.rs.
// Ported from spikes/nvl-gpui-desktop/web/src/main.js.
import { NVL } from '@neo4j-nvl/base'
import {
  ZoomInteraction, PanInteraction, DragNodeInteraction, ClickInteraction,
  HoverInteraction, BoxSelectInteraction,
} from '@neo4j-nvl/interaction-handlers'

const cfg = window.__RELATITOR ?? { selftest: false, sabotage: false, theme: null, graph: { nodes: [], rels: [] } }

const toHost = (msg) => {
  const s = JSON.stringify(msg)
  if (window.ipc?.postMessage) window.ipc.postMessage(s)
  else console.log('[no host]', s)
}

// The listeners are normally installed by the host before any markup is parsed, so a
// blocked static resource in index.html is reported too. Fallback for a plain browser:
if (!window.__RELATITOR_GUARDS) {
  window.addEventListener('error', (e) => toHost({ t: 'error', msg: `${e.message} @${e.filename}:${e.lineno}` }))
  document.addEventListener('securitypolicyviolation', (e) => toHost({ t: 'error', msg: `CSP blocked ${e.violatedDirective}: ${e.blockedURI}` }))
  window.addEventListener('unhandledrejection', (e) => toHost({ t: 'error', msg: `unhandledrejection: ${e.reason}` }))
}

// ---- theme and styling ---------------------------------------------------------
// Every colour comes from the app's theme (role tokens and label slots); none is
// written here. NVL nodes have no labels field, so the page keeps labels, properties
// and the label slot beside NVL.
let theme = cfg.theme
const fill = (slot) => {
  const fills = theme?.labelFills ?? []
  return fills[Math.min(slot ?? fills.length - 1, fills.length - 1)]
}
const info = new Map() // id -> { labels, properties, slot }
const remember = (n) => info.set(n.id, { labels: n.labels ?? [], properties: n.properties ?? {}, slot: n.slot })
const styleNode = (n) => ({ id: n.id, color: fill(n.slot), caption: n.caption ?? n.id, size: 30 })
const styleRel = (r) => ({ id: r.id, from: r.from, to: r.to, caption: r.type, color: theme?.muted })
const styling = () => theme && {
  defaultNodeColor: fill(theme.labelFills.length - 1),
  defaultRelationshipColor: theme.muted,
  selectedBorderColor: theme.select,
  selectedInnerBorderColor: theme.selectHalo,
  overlayLineColor: theme.text,
}

const applyTheme = (t) => {
  theme = t
  const s = document.documentElement.style
  s.setProperty('--canvas', t.canvas)
  s.setProperty('--text', t.text)
  const nodes = nvl.getNodes().map((n) => ({ id: n.id, color: fill(info.get(n.id)?.slot) }))
  const rels = nvl.getRelationships().map((r) => ({ id: r.id, color: t.muted }))
  nvl.updateElementsInGraph(nodes, rels)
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

// ---- the graph ---------------------------------------------------------------
cfg.graph.nodes.forEach(remember)
const container = document.getElementById('viz')
let renderedSent = false
const nvl = new NVL(container, cfg.graph.nodes.map(styleNode), cfg.graph.rels.map(styleRel), {
  renderer: 'canvas',
  layout: 'forceDirected',
  disableTelemetry: true,
  disableWebWorkers: true,
  ...(styling() ? { styling: styling() } : {}),
}, {
  onLayoutDone: () => checkRendered('layoutDone'),
  onError: (e) => toHost({ t: 'error', msg: `nvl: ${e?.message ?? e}` }),
})
setTimeout(() => checkRendered('timer3s'), 3000)

// ---- interactions --------------------------------------------------------------
const reportNodeClick = (node, synthetic) => {
  const p = info.get(node.id) ?? { labels: [], properties: {} }
  toHost({ t: 'nodeClick', id: node.id, labels: p.labels, properties: p.properties, synthetic })
}
let dragFired = null // resolver used by the self-test
const reportMoved = (ids, synthetic) => {
  const set = new Set(ids)
  const positions = nvl.getNodePositions().filter((p) => set.has(p.id)).map(({ id, x, y }) => ({ id, x, y }))
  toHost({ t: 'nodesMoved', positions, synthetic })
}

new ZoomInteraction(nvl)
new PanInteraction(nvl)
new HoverInteraction(nvl, { drawShadowOnHover: true })
const click = new ClickInteraction(nvl, { selectOnClick: true })
click.updateCallback('onNodeClick', (n) => reportNodeClick(n, false))
click.updateCallback('onCanvasClick', () => toHost({ t: 'canvasClick' }))
const drag = new DragNodeInteraction(nvl)
// onDragEnd nodes carry ids only; positions are read back from NVL.
drag.updateCallback('onDragEnd', (ns) => {
  const ids = ns.map((n) => n.id)
  if (dragFired) { dragFired(ids); dragFired = null } else reportMoved(ids, false)
})
new BoxSelectInteraction(nvl, { selectOnRelease: true })

new ResizeObserver(() => toHost({ t: 'resized', w: container.clientWidth, h: container.clientHeight })).observe(container)

// ---- render check --------------------------------------------------------------
// Samples NVL's live on-screen canvases (not getImageDataUrl, which redraws off
// screen) and checks they are visible: CSS visibility, inside the viewport, and
// hit-testable at the first node (elementFromPoint). It cannot prove that the OS
// composited the web view into the window; only a screenshot shows that.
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
  // Retry for up to ~2 s of frames: NVL paints on requestAnimationFrame after layout and fit.
  let tries = 0
  const attempt = () => {
    const r = liveCanvasReport()
    // Node fills and captions give many colours; one or two means blank.
    const nonBlank = r.visibleCanvases > 0 && r.colours > 2 && r.hitOk
    if (!nonBlank && ++tries < 40) return setTimeout(attempt, 50)
    toHost({ t: 'rendered', nodeCount: nvl.getNodes().length, relCount: nvl.getRelationships().length, nonBlank, colours: r.colours, why: `${why} live=${r.visibleCanvases}/${r.canvases} hit=${r.hit}` })
    if (cfg.selftest) reportNodeClick(nvl.getNodes()[0], true) // the real click handler's function
  }
  requestAnimationFrame(() => requestAnimationFrame(attempt))
}

// ---- synthetic drag (self-test) ------------------------------------------------
function selftestDrag() {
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

// ---- inbound bridge ------------------------------------------------------------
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
        case 'theme': {
          applyTheme(m.theme)
          // Read back what the page and NVL now use.
          const background = getComputedStyle(document.body).backgroundColor
          const first = nvl.getNodes()[0]
          const nodeColour = first ? nvl.getNodeById(first.id).color : null
          const wantNode = first ? fill(info.get(first.id)?.slot) : null
          const ok = background === computedColour(m.theme.canvas) && nodeColour === wantNode
          ack(m.cmd, m.reqId, ok, { appearance: m.theme.appearance, background, nodeColour })
          break
        }
        case 'selftestDrag':
          ack(m.cmd, m.reqId, true, selftestDrag())
          break
        case 'offlineReport':
          // In WKWebView the resource timing list is empty for custom-scheme loads, so
          // `names` proves nothing there; the CSP listener and Rust's request log do.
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
