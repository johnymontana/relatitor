import { test } from 'node:test'
import assert from 'node:assert/strict'
import { attachLocalHistory, textFieldEdits } from '../src/text_field.js'

function setup({ local = false } = {}) {
  const calls = []
  const reports = []
  const el = Object.assign(new EventTarget(), {
    type: 'text', value: 'name', selectionStart: 0, selectionEnd: 3,
    select() { this.setSelectionRange(0, this.value.length) },
    setRangeText(s, start, end) {
      this.value = this.value.slice(0, start) + s + this.value.slice(end)
      this.setSelectionRange(start + s.length, start + s.length)
    },
    setSelectionRange(start, end, direction = 'forward') {
      this.selectionStart = start
      this.selectionEnd = end
      this.selectionDirection = direction
    },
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
  el.ownerDocument = doc
  if (local) attachLocalHistory(el)
  else edits.attach(el)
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

function localField() {
  const field = setup({ local: true })
  const { el, doc } = field
  // A WebKitGTK foreign X11 child can receive the keystroke in the active
  // input while document.hasFocus() is false.
  doc.hasFocus = () => false
  const key = (options = {}) => {
    const event = Object.assign(new Event('keydown', { cancelable: true }), {
      ctrlKey: true, key: 'z', ...options,
    })
    el.dispatchEvent(event)
    return event.defaultPrevented
  }
  const input = (text, inputType) => {
    const send = type => el.dispatchEvent(new doc.defaultView.InputEvent(type, { inputType }))
    send('beforeinput')
    el.setRangeText(text, el.selectionStart, el.selectionEnd)
    send('input')
  }
  const undo = () => assert.equal(key(), true)
  const redo = () => assert.equal(key({ shiftKey: true, key: 'Z' }), true)
  return { ...field, input, key, undo, redo }
}

test('Linux graph fields undo typed and pasted text separately with the original selection', () => {
  const { el, input, undo, redo, calls, reports } = localField()
  el.setSelectionRange(0, 3, 'backward')
  input('A', 'insertText')
  input('é', 'insertFromPaste')
  assert.equal(el.value, 'Aée')
  undo()
  assert.equal(el.value, 'Ae')
  assert.deepEqual([el.selectionStart, el.selectionEnd], [1, 1])
  undo()
  assert.equal(el.value, 'name')
  assert.deepEqual([el.selectionStart, el.selectionEnd, el.selectionDirection], [0, 3, 'backward'])
  redo()
  redo()
  assert.equal(el.value, 'Aée')
  assert.deepEqual(calls, ['insertText', 'insertFromPaste', 'historyUndo', 'historyUndo', 'historyRedo', 'historyRedo'])
  assert.deepEqual(reports, [])
  undo()
  input('B', 'insertText')
  redo()
  assert.equal(el.value, 'ABe')
})

test('Linux graph fields leave composition alone and restore the whole edit in one step', () => {
  const { el, input, key, undo, redo } = localField()
  el.select()
  el.dispatchEvent(new Event('compositionstart'))
  input('e', 'insertCompositionText')
  assert.equal(key(), false)
  el.select()
  input('é', 'insertCompositionText')
  el.dispatchEvent(new Event('compositionend'))
  undo()
  assert.equal(el.value, 'name')
  redo()
  assert.equal(el.value, 'é')
})

test('Linux history only consumes undo and redo in the active editable field', () => {
  const { el, doc, input, key, undo } = localField()
  input('A', 'insertText')
  for (const options of [
    { ctrlKey: false }, { altKey: true }, { metaKey: true },
    { key: 'k' }, { key: 'v' }, { key: 'Backspace' },
    { isComposing: true }, { keyCode: 229 },
  ]) assert.equal(key(options), false)
  el.disabled = true
  assert.equal(key(), false)
  el.disabled = false
  el.readOnly = true
  assert.equal(key(), false)
  el.readOnly = false
  doc.activeElement = null
  assert.equal(key(), false)
  doc.activeElement = el
  assert.equal(el.value, 'Ae')
  undo()
  assert.equal(el.value, 'name')
})
