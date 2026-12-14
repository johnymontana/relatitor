// Only registered plain text fields participate in host shortcuts. A focus
// interval identifies the target across the asynchronous bridge. The page
// never asks the host for the clipboard.
const eligible = (el) => (el.type === 'text' || el.type === 'textarea') && !el.disabled && !el.readOnly
const snapshot = (el) => ({
  value: el.value, start: el.selectionStart, end: el.selectionEnd, direction: el.selectionDirection,
})

// WebKit can combine a deletion and an insertion into one undo step. Keep
// field-local history so that Cut and Paste are always separate. A single
// composition is one edit, irrespective of its intermediate replacements.
function history(el, Input) {
  const undo = []
  const redo = []
  let before = null
  let composing = false
  let replay = false
  function remember(stack, state) {
    stack.push(state)
    let size = 0
    for (let i = stack.length - 1; i >= 0; i--) {
      size += stack[i].value.length
      if (size > 1024 * 1024 || stack.length - i > 100) {
        stack.splice(0, i + 1)
        break
      }
    }
  }
  const capture = () => {
    if (eligible(el) && !replay && !composing) before = snapshot(el)
  }
  const commit = () => {
    if (composing || replay) return
    if (before && before.value !== el.value) {
      remember(undo, before)
      redo.length = 0
    }
    before = null
  }
  el.addEventListener('beforeinput', capture)
  el.addEventListener('input', commit)
  el.addEventListener('compositionstart', () => { capture(); composing = true })
  el.addEventListener('compositionend', () => { composing = false; commit() })

  function change(inputType, data, apply) {
    const options = { inputType, data, bubbles: true }
    if (composing || !el.dispatchEvent(new Input('beforeinput', { ...options, cancelable: true }))) return false
    apply()
    el.dispatchEvent(new Input('input', options))
    return true
  }
  function replace(text, inputType) {
    return change(inputType, text, () => el.setRangeText(text, el.selectionStart, el.selectionEnd, 'end'))
  }
  function restore(backwards) {
    const [from, to] = backwards ? [undo, redo] : [redo, undo]
    if (!from.length) return
    replay = true
    try {
      change(backwards ? 'historyUndo' : 'historyRedo', null, () => {
        remember(to, snapshot(el))
        const old = from.pop()
        el.value = old.value
        el.setSelectionRange(old.start, old.end, old.direction)
      })
    } finally {
      replay = false
    }
  }
  return { replace, restore, get composing() { return composing } }
}

// WebKitGTK handles typing, composition and clipboard edits, but its X11
// child ignored native Undo/Redo shortcuts (#69). The focused input receives
// the key itself even when the child reports document.hasFocus() as false.
// No field value or clipboard data crosses the bridge for these shortcuts.
export function attachLocalHistory(el) {
  const doc = el.ownerDocument
  const edits = history(el, doc.defaultView.InputEvent)
  el.addEventListener('keydown', (event) => {
    if (event.target !== el || doc.activeElement !== el || !eligible(el)) return
    if (event.defaultPrevented || event.isComposing || event.keyCode === 229 || edits.composing) return
    if (!event.ctrlKey || event.altKey || event.metaKey || event.key.toLowerCase() !== 'z') return
    event.preventDefault()
    edits.restore(!event.shiftKey)
  })
}

export function textFieldEdits(doc, post) {
  let next = 0
  let active = null

  function attach(el) {
    el.setAttribute('autocomplete', 'off')
    el.setAttribute('autocorrect', 'off')
    el.setAttribute('autocapitalize', 'off')
    el.spellcheck = false
    const edits = history(el, doc.defaultView.InputEvent)
    el.addEventListener('focus', () => {
      if (!eligible(el)) return
      active = { el, edits, field: ++next }
      post({ t: 'fieldFocus', field: active.field })
    })
    el.addEventListener('blur', () => {
      if (active?.el !== el) return
      active = null
      post({ t: 'fieldFocus', field: null })
    })
  }

  function apply({ field, edit, text }) {
    if (active?.field !== field) return null
    const { el, edits } = active
    if (doc.activeElement !== el || !doc.hasFocus() || !eligible(el)) return null
    switch (edit) {
      case 'copy':
      case 'cut': {
        const selected = el.value.slice(el.selectionStart, el.selectionEnd)
        if (!selected) return null
        if (edit === 'cut' && !edits.replace('', 'deleteByCut')) return null
        return selected
      }
      case 'paste':
        if (text) edits.replace(text, 'insertFromPaste')
        break
      case 'selectAll':
        el.select()
        break
      case 'undo':
      case 'redo':
        edits.restore(edit === 'undo')
        break
    }
    return null
  }
  return { attach, apply }
}
