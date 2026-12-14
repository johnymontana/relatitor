// The page's copy of the bridge message set (ADR-0009).
//
// The Rust half is crates/relatitor-core/src/graph/bridge.rs. The two must agree, and
// BRIDGE_VERSION changes, here and there, whenever the messages change. The page
// reports its version in `ready` and the app refuses a page of another version.
//
// The types say what each message holds. SCHEMA says the same at run time: the page
// checks every command against it before acting on it, and `npm test` checks every
// sample Rust writes (test/bridge-samples.json) against it. `tsc` checks that SCHEMA
// lists exactly the fields of the types, so the types, the schema and Rust cannot
// drift apart without a failing test.
//
// Element ids are strings: Relate's 64-bit ids do not fit a JavaScript number.

export const BRIDGE_VERSION = 11

// ---- shared shapes ---------------------------------------------------------------

export type Point = { x: number; y: number }
export type NodePosition = { id: string; x: number; y: number }

export type GraphNode = {
  id: string
  labels: string[]
  caption: string
  /** The label colour slot (ADR-0017); the colour comes from the theme. */
  slot: number
  size: number
  pinned: Point | null
  /** The step on the amounts scale, 1 to 4, when the label is coloured by a number; drawn instead of the slot. */
  amount: number | null
}

export type GraphRelationship = {
  id: string
  from: string
  to: string
  type: string
  caption: string
  /** The line width, in NVL's units. */
  width: number
}

export type Selection = { nodes: string[]; relationships: string[] }

export type GraphStyle = {
  nodeCaptions: boolean
  relationshipCaptions: boolean
  relationshipWidth: number
}

export type Layout = 'forceDirected' | 'hierarchical' | 'grid' | 'circular' | 'free'
export type FieldEdit = 'selectAll' | 'copy' | 'cut' | 'paste' | 'undo' | 'redo'
export type Mode = 'select' | 'pan' | 'draw'
export type Appearance = 'dark' | 'light'

export type ThemeColours = {
  appearance: Appearance
  canvas: string
  text: string
  muted: string
  select: string
  selectHalo: string
  labelFills: string[]
  /** The amounts scale, h1 to h4. */
  amountFills: string[]
}

export type PopupKind = 'menu' | 'tooltip' | 'editor'
export type PopupItem = { action: string; label: string; enabled: boolean }
export type PopupField = { label: string; value: string }
export type Popup = {
  id: number; at: Point; kind: PopupKind; title: string
  items: PopupItem[]; fields: PopupField[]
}
export type Modifiers = { shift: boolean; ctrl: boolean; alt: boolean; meta: boolean }
export type Target = { kind: 'node' | 'relationship'; id: string }
export type SelectionSource = 'click' | 'box' | 'canvas'

// ---- Rust -> page ----------------------------------------------------------------

export type ToPage =
  | { cmd: 'setGraph'; layout: Layout; positions: NodePosition[]; nodes: GraphNode[]; relationships: GraphRelationship[]; selection: Selection }
  | { cmd: 'add'; nodes: GraphNode[]; relationships: GraphRelationship[] }
  | { cmd: 'update'; nodes: GraphNode[]; relationships: GraphRelationship[] }
  | { cmd: 'remove'; nodes: string[]; relationships: string[] }
  | { cmd: 'setSelection'; selection: Selection }
  | { cmd: 'setStyle'; style: GraphStyle }
  | { cmd: 'setLayout'; layout: Layout }
  | { cmd: 'relayout' }
  | { cmd: 'fit'; nodes: string[] }
  | { cmd: 'zoom'; scale: number }
  | { cmd: 'zoomBy'; factor: number }
  | { cmd: 'setViewport'; zoom: number; panX: number; panY: number }
  | { cmd: 'focus'; node: string }
  | { cmd: 'setMode'; mode: Mode }
  | { cmd: 'setTheme'; theme: ThemeColours }
  | { cmd: 'setPopup'; popup: Popup | null }
  | { cmd: 'selftestClick'; node: string }
  | { cmd: 'selftestDrag' }
  | { cmd: 'selftestReload' }
  | { cmd: 'selftestThrow'; asynchronous: boolean }
  | { cmd: 'offlineReport' }
  | { cmd: 'keyProbe'; field: boolean; preventDefault: boolean }
  | { cmd: 'keyReport' }
  | { cmd: 'editField'; field: number; edit: FieldEdit; text: string | null }

/** A command as sent: the body and the request id an acknowledgement carries back. */
export type Command = ToPage & { reqId: number | null }

// ---- page -> Rust ----------------------------------------------------------------

export type FromPage =
  | { t: 'ready'; version: number; width: number; height: number; webgl2: boolean; href: string }
  | { t: 'rendered'; nodeCount: number; relationshipCount: number; nonBlank: boolean; colours: number; why: string }
  | { t: 'nodeClick'; id: string; modifiers: Modifiers; trusted: boolean }
  | { t: 'nodeDoubleClick'; id: string; modifiers: Modifiers; at: Point | null }
  | { t: 'relationshipClick'; id: string; modifiers: Modifiers }
  | { t: 'canvasClick'; modifiers: Modifiers }
  | { t: 'canvasDoubleClick'; at: Point; position: Point }
  | { t: 'hover'; target: Target | null; at: Point | null }
  | { t: 'selectionChanged'; selection: Selection; source: SelectionSource }
  | { t: 'nodesMoved'; positions: NodePosition[]; trusted: boolean }
  | { t: 'drawEnded'; from: string; to: string | null; at: Point | null }
  | { t: 'contextMenu'; at: Point; target: Target | null; position: Point | null }
  | { t: 'popupResult'; id: number; action: string | null; values: string[] }
  | { t: 'unhandledKey'; key: string; code: string; modifiers: Modifiers; repeat: boolean }
  | { t: 'error'; message: string }
  | { t: 'resized'; width: number; height: number }
  | { t: 'layoutPositions'; setGraph: number; positions: NodePosition[] }
  | { t: 'viewport'; setGraph: number; zoom: number; panX: number; panY: number }
  | { t: 'ack'; cmd: string; reqId: number | null; ok: boolean; detail: unknown }
  | { t: 'resources'; origin: string; names: string[] }
  | { t: 'fieldFocus'; field: number | null }

// ---- the run-time schema ---------------------------------------------------------

/**
 * A field's type: a primitive, `any`, a shape or enum named in SHAPES or ENUMS, with
 * `[]` for a list of it and a leading `?` for "or null".
 */
export type FieldType = string

type Fields<T> = { [K in keyof T]-?: FieldType }
type Body<U, K extends string, V> = Omit<Extract<U, Record<K, V>>, K>

export const ENUMS = {
  PopupKind: ['menu', 'tooltip', 'editor'],
  Layout: ['forceDirected', 'hierarchical', 'grid', 'circular', 'free'],
  Mode: ['select', 'pan', 'draw'],
  FieldEdit: ['selectAll', 'copy', 'cut', 'paste', 'undo', 'redo'],
  Appearance: ['dark', 'light'],
  TargetKind: ['node', 'relationship'],
  SelectionSource: ['click', 'box', 'canvas'],
} satisfies {
  PopupKind: PopupKind[]
  Layout: Layout[]
  Mode: Mode[]
  FieldEdit: FieldEdit[]
  Appearance: Appearance[]
  TargetKind: Target['kind'][]
  SelectionSource: SelectionSource[]
}

export const SHAPES = {
  PopupItem: { action: 'string', label: 'string', enabled: 'boolean' } satisfies Fields<PopupItem>,
  PopupField: { label: 'string', value: 'string' } satisfies Fields<PopupField>,
  Popup: {
    id: 'number', at: 'Point', kind: 'PopupKind', title: 'string', items: 'PopupItem[]', fields: 'PopupField[]',
  } satisfies Fields<Popup>,
  Point: { x: 'number', y: 'number' } satisfies Fields<Point>,
  NodePosition: { id: 'string', x: 'number', y: 'number' } satisfies Fields<NodePosition>,
  GraphNode: {
    id: 'string', labels: 'string[]', caption: 'string', slot: 'number', size: 'number', pinned: '?Point',
    amount: '?number',
  } satisfies Fields<GraphNode>,
  GraphRelationship: {
    id: 'string', from: 'string', to: 'string', type: 'string', caption: 'string', width: 'number',
  } satisfies Fields<GraphRelationship>,
  Selection: { nodes: 'string[]', relationships: 'string[]' } satisfies Fields<Selection>,
  GraphStyle: {
    nodeCaptions: 'boolean', relationshipCaptions: 'boolean', relationshipWidth: 'number',
  } satisfies Fields<GraphStyle>,
  ThemeColours: {
    appearance: 'Appearance', canvas: 'string', text: 'string', muted: 'string',
    select: 'string', selectHalo: 'string', labelFills: 'string[]', amountFills: 'string[]',
  } satisfies Fields<ThemeColours>,
  Modifiers: { shift: 'boolean', ctrl: 'boolean', alt: 'boolean', meta: 'boolean' } satisfies Fields<Modifiers>,
  Target: { kind: 'TargetKind', id: 'string' } satisfies Fields<Target>,
}

type CommandBody<K extends ToPage['cmd']> = Body<ToPage, 'cmd', K>
type MessageBody<K extends FromPage['t']> = Body<FromPage, 't', K>

/** The fields of each command, besides `cmd` and `reqId`. */
export const TO_PAGE = {
  setGraph: { layout: 'Layout', positions: 'NodePosition[]', nodes: 'GraphNode[]', relationships: 'GraphRelationship[]', selection: 'Selection' } satisfies Fields<CommandBody<'setGraph'>>,
  add: { nodes: 'GraphNode[]', relationships: 'GraphRelationship[]' } satisfies Fields<CommandBody<'add'>>,
  update: { nodes: 'GraphNode[]', relationships: 'GraphRelationship[]' } satisfies Fields<CommandBody<'update'>>,
  remove: { nodes: 'string[]', relationships: 'string[]' } satisfies Fields<CommandBody<'remove'>>,
  setSelection: { selection: 'Selection' } satisfies Fields<CommandBody<'setSelection'>>,
  setStyle: { style: 'GraphStyle' } satisfies Fields<CommandBody<'setStyle'>>,
  setLayout: { layout: 'Layout' } satisfies Fields<CommandBody<'setLayout'>>,
  relayout: {} satisfies Fields<CommandBody<'relayout'>>,
  fit: { nodes: 'string[]' } satisfies Fields<CommandBody<'fit'>>,
  zoom: { scale: 'number' } satisfies Fields<CommandBody<'zoom'>>,
  zoomBy: { factor: 'number' } satisfies Fields<CommandBody<'zoomBy'>>,
  setViewport: { zoom: 'number', panX: 'number', panY: 'number' } satisfies Fields<CommandBody<'setViewport'>>,
  focus: { node: 'string' } satisfies Fields<CommandBody<'focus'>>,
  setMode: { mode: 'Mode' } satisfies Fields<CommandBody<'setMode'>>,
  setTheme: { theme: 'ThemeColours' } satisfies Fields<CommandBody<'setTheme'>>,
  setPopup: { popup: '?Popup' } satisfies Fields<CommandBody<'setPopup'>>,
  selftestClick: { node: 'string' } satisfies Fields<CommandBody<'selftestClick'>>,
  selftestDrag: {} satisfies Fields<CommandBody<'selftestDrag'>>,
  selftestReload: {} satisfies Fields<CommandBody<'selftestReload'>>,
  selftestThrow: { asynchronous: 'boolean' } satisfies Fields<CommandBody<'selftestThrow'>>,
  offlineReport: {} satisfies Fields<CommandBody<'offlineReport'>>,
  keyProbe: { field: 'boolean', preventDefault: 'boolean' } satisfies Fields<CommandBody<'keyProbe'>>,
  keyReport: {} satisfies Fields<CommandBody<'keyReport'>>,
  editField: { field: 'number', edit: 'FieldEdit', text: '?string' } satisfies Fields<CommandBody<'editField'>>,
} satisfies { [K in ToPage['cmd']]: object }

/** The fields of each page message, besides `t`. */
export const FROM_PAGE = {
  ready: { version: 'number', width: 'number', height: 'number', webgl2: 'boolean', href: 'string' } satisfies Fields<MessageBody<'ready'>>,
  rendered: {
    nodeCount: 'number', relationshipCount: 'number', nonBlank: 'boolean', colours: 'number', why: 'string',
  } satisfies Fields<MessageBody<'rendered'>>,
  nodeClick: { id: 'string', modifiers: 'Modifiers', trusted: 'boolean' } satisfies Fields<MessageBody<'nodeClick'>>,
  nodeDoubleClick: { id: 'string', modifiers: 'Modifiers', at: '?Point' } satisfies Fields<MessageBody<'nodeDoubleClick'>>,
  relationshipClick: { id: 'string', modifiers: 'Modifiers' } satisfies Fields<MessageBody<'relationshipClick'>>,
  canvasClick: { modifiers: 'Modifiers' } satisfies Fields<MessageBody<'canvasClick'>>,
  canvasDoubleClick: { at: 'Point', position: 'Point' } satisfies Fields<MessageBody<'canvasDoubleClick'>>,
  hover: { target: '?Target', at: '?Point' } satisfies Fields<MessageBody<'hover'>>,
  selectionChanged: { selection: 'Selection', source: 'SelectionSource' } satisfies Fields<MessageBody<'selectionChanged'>>,
  nodesMoved: { positions: 'NodePosition[]', trusted: 'boolean' } satisfies Fields<MessageBody<'nodesMoved'>>,
  drawEnded: { from: 'string', to: '?string', at: '?Point' } satisfies Fields<MessageBody<'drawEnded'>>,
  contextMenu: { at: 'Point', target: '?Target', position: '?Point' } satisfies Fields<MessageBody<'contextMenu'>>,
  popupResult: { id: 'number', action: '?string', values: 'string[]' } satisfies Fields<MessageBody<'popupResult'>>,
  unhandledKey: { key: 'string', code: 'string', modifiers: 'Modifiers', repeat: 'boolean' } satisfies Fields<MessageBody<'unhandledKey'>>,
  error: { message: 'string' } satisfies Fields<MessageBody<'error'>>,
  resized: { width: 'number', height: 'number' } satisfies Fields<MessageBody<'resized'>>,
  layoutPositions: { setGraph: 'number', positions: 'NodePosition[]' } satisfies Fields<MessageBody<'layoutPositions'>>,
  viewport: { setGraph: 'number', zoom: 'number', panX: 'number', panY: 'number' } satisfies Fields<MessageBody<'viewport'>>,
  ack: { cmd: 'string', reqId: '?number', ok: 'boolean', detail: 'any' } satisfies Fields<MessageBody<'ack'>>,
  resources: { origin: 'string', names: 'string[]' } satisfies Fields<MessageBody<'resources'>>,
  fieldFocus: { field: '?number' } satisfies Fields<MessageBody<'fieldFocus'>>,
} satisfies { [K in FromPage['t']]: object }

// ---- checking --------------------------------------------------------------------

const PRIMITIVES = new Set(['string', 'number', 'boolean'])

function checkValue(value: unknown, type: FieldType, path: string, errors: string[]): void {
  if (type.startsWith('?')) {
    if (value === null) return
    return checkValue(value, type.slice(1), path, errors)
  }
  if (type === 'any') return
  if (type.endsWith('[]')) {
    if (!Array.isArray(value)) {
      errors.push(`${path}: expected a list`)
      return
    }
    value.forEach((item, i) => checkValue(item, type.slice(0, -2), `${path}[${i}]`, errors))
    return
  }
  if (PRIMITIVES.has(type)) {
    if (typeof value !== type || (type === 'number' && !Number.isFinite(value))) {
      errors.push(`${path}: expected ${type}, got ${JSON.stringify(value)}`)
    }
    return
  }
  const values = (ENUMS as Record<string, readonly string[]>)[type]
  if (values) {
    if (typeof value !== 'string' || !values.includes(value)) {
      errors.push(`${path}: expected one of ${values.join(', ')}, got ${JSON.stringify(value)}`)
    }
    return
  }
  const shape = (SHAPES as Record<string, Record<string, FieldType>>)[type]
  if (!shape) {
    errors.push(`${path}: the schema has no type ${type}`)
    return
  }
  checkFields(value, shape, path, errors)
}

function checkFields(value: unknown, fields: Record<string, FieldType>, path: string, errors: string[], extra: string[] = []): void {
  if (typeof value !== 'object' || value === null || Array.isArray(value)) {
    errors.push(`${path}: expected an object`)
    return
  }
  const record = value as Record<string, unknown>
  for (const [name, type] of Object.entries(fields)) {
    if (!(name in record)) errors.push(`${path}.${name}: missing`)
    else checkValue(record[name], type, `${path}.${name}`, errors)
  }
  for (const name of Object.keys(record)) {
    if (!(name in fields) && !extra.includes(name)) errors.push(`${path}.${name}: not in the schema`)
  }
}

/** The problems with a command, or an empty list if it matches the schema. */
export function checkCommand(value: unknown): string[] {
  const errors: string[] = []
  const cmd = (value as { cmd?: unknown } | null)?.cmd
  const fields = typeof cmd === 'string' ? (TO_PAGE as Record<string, Record<string, FieldType>>)[cmd] : undefined
  if (!fields) return [`unknown command ${JSON.stringify(cmd)}`]
  checkValue((value as { reqId?: unknown }).reqId ?? null, '?number', `${cmd}.reqId`, errors)
  checkFields(value, fields, cmd as string, errors, ['cmd', 'reqId'])
  return errors
}

/** The problems with a page message, or an empty list if it matches the schema. */
export function checkMessage(value: unknown): string[] {
  const errors: string[] = []
  const t = (value as { t?: unknown } | null)?.t
  const fields = typeof t === 'string' ? (FROM_PAGE as Record<string, Record<string, FieldType>>)[t] : undefined
  if (!fields) return [`unknown message ${JSON.stringify(t)}`]
  checkFields(value, fields, t as string, errors, ['t'])
  return errors
}
