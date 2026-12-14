import { test } from 'node:test'
import assert from 'node:assert/strict'
import { textFieldEdits } from '../src/text_field.js'

function setup() {
  const calls = []
  const reports = []
  const el = Object.assign(new EventTarget(), {
    type: 'text', value: 'name', selectionStart: 0, selectionEnd: 3,
    select() { this.setSelectionRange(0, this.value.length) },
    setRangeText(s, start, end) {
      this.value = this.value.slice(0, start) + s + this.value.slice(end)
      this.setSelectionRange(start + s.length, start + s.length)
    },
    setSelectionRange(start, end) { this.selectionStart = start; this.selectionEnd = end },
    setAttribute(name, value) { this[name] = value },
  })
  const doc = {
    activeElement: el, hasFocus: () => true,
    defaultView: { InputEvent: class extends Event {
      constructor(type, options) { super(type, options); this.inputType = options.inputType }
    } },
  }
  el.addEventListener('input', (e) => calls.push(e.inputType))
  const edits = textFieldEdits(doc, (msg) => reports.push(msg))
  edits.attach(el)
  const apply = (edit, field = 1, text = null) => edits.apply({ edit, field, text })
  return { el, doc, calls, reports, apply }
}

test('field edits are plain text and keep cut and paste as separate edits', () => {
  const { el, calls, reports, apply } = setup()
  assert.equal(el.autocorrect, 'off')
  assert.equal(el.autocomplete, 'off')
  assert.equal(el.autocapitalize, 'off')
  assert.equal(el.spellcheck, false)
  el.dispatchEvent(new Event('focus'))
  assert.deepEqual(reports, [{ t: 'fieldFocus', field: 1 }])
  assert.equal(apply('copy'), 'nam')
  apply('selectAll')
  assert.equal(apply('cut'), 'name')
  apply('paste', 1, '<text>')
  assert.equal(el.value, '<text>')
  apply('undo')
  assert.equal(el.value, '')
  apply('undo')
  assert.equal(el.value, 'name')
  assert.equal(apply('copy'), 'name')
  apply('redo')
  assert.equal(el.value, '')
  apply('redo')
  assert.equal(el.value, '<text>')
  assert.deepEqual(calls, ['deleteByCut', 'insertFromPaste', 'historyUndo', 'historyUndo', 'historyRedo', 'historyRedo'])
})

test('ignore stale focus, password fields, read-only fields and empty selections', () => {
  const { el, doc, calls, reports, apply } = setup()
  el.type = 'password'
  el.dispatchEvent(new Event('focus'))
  assert.deepEqual(reports, [])
  el.type = 'text'
  el.dispatchEvent(new Event('focus'))
  el.dispatchEvent(new Event('blur'))
  assert.equal(apply('copy'), null)
  el.dispatchEvent(new Event('focus'))
  assert.deepEqual(reports.map(m => m.field), [1, null, 2])
  assert.equal(apply('cut', 1), null)
  el.readOnly = true
  assert.equal(apply('copy', 2), null)
  el.readOnly = false
  el.selectionStart = el.selectionEnd
  assert.equal(apply('cut', 2), null)
  doc.activeElement = null
  apply('paste', 2, 'private')
  assert.deepEqual(calls, [])
})
