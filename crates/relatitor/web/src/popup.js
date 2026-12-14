// One graph popup at a time (#69). Only Rust can choose the target, the
// available actions and the field order. Graph text is always plain text.
export function graphPopups(container, theme, send, attachField = null) {
  let current = null

  function close(action = null, notify = true) {
    if (!current) return
    const { description, panel, values, previous } = current
    current = null
    const restore = panel.contains(document.activeElement)
    if (restore && attachField) document.activeElement.blur()
    panel.remove()
    if (restore && previous?.isConnected) previous.focus({ preventScroll: true })
    if (notify && description.kind !== 'tooltip') {
      send({
        t: 'popupResult', id: description.id, action,
        values: action === null ? [] : values.map((field) => field.value),
      })
    }
  }

  const dismiss = () => close()
  const outside = (event) => {
    if (!current || current.panel.contains(event.target)) return
    if (current.description.kind === 'tooltip') return dismiss()
    event.preventDefault()
    event.stopImmediatePropagation()
    // Retain the shield through mouseup so this press cannot also pick a node.
    if (event.type === 'click' || event.type === 'contextmenu') dismiss()
  }
  for (const type of ['pointerdown', 'mousedown', 'mouseup', 'contextmenu', 'click']) {
    window.addEventListener(type, outside, true)
  }
  window.addEventListener('wheel', (event) => {
    if (current && !current.panel.contains(event.target)) dismiss()
  }, true)
  for (const type of ['blur', 'resize']) window.addEventListener(type, dismiss)

  function show(popup) {
    close(null, false)
    if (!popup) return
    const tip = popup.kind === 'tooltip'
    const menu = popup.kind === 'menu'
    const panel = document.createElement('div')
    const rect = container.getBoundingClientRect()
    const colors = theme()
    panel.id = 'graph-popup'
    panel.setAttribute('role', tip ? 'tooltip' : menu ? 'menu' : 'dialog')
    panel.setAttribute('aria-label', popup.title || 'Graph')
    panel.tabIndex = -1
    Object.assign(panel.style, {
      position: 'fixed', zIndex: 20, display: 'grid', gap: menu ? '2px' : '8px',
      font: '13px system-ui', color: colors.text, background: colors.canvas,
      border: '1px solid ' + colors.muted, borderRadius: '7px', padding: menu ? '4px' : '10px',
      width: 'max-content', boxSizing: 'border-box', overflow: 'auto', overflowWrap: 'anywhere',
      maxWidth: Math.min(350, rect.width) + 'px', maxHeight: rect.height + 'px',
      pointerEvents: tip ? 'none' : 'auto', whiteSpace: 'pre-wrap',
    })
    const values = []
    current = { description: popup, panel, values, previous: document.activeElement }
    if (popup.title) {
      const title = document.createElement('div')
      title.textContent = popup.title
      if (!tip) Object.assign(title.style, { fontWeight: '600', padding: '4px 8px' })
      panel.append(title)
    }
    for (const field of popup.fields) {
      const label = document.createElement('label')
      label.textContent = field.label
      const input = document.createElement('input')
      input.value = field.value
      input.setAttribute('autocorrect', 'off')
      input.autocapitalize = 'none'
      input.autocomplete = 'off'
      input.spellcheck = false
      attachField?.(input)
      Object.assign(input.style, {
        display: 'block', color: colors.text, background: colors.canvas,
        border: '1px solid ' + colors.muted, borderRadius: '4px', padding: '6px',
        width: '100%', boxSizing: 'border-box', marginTop: '4px',
      })
      label.append(input)
      panel.append(label)
      values.push(input)
    }
    const buttons = []
    for (const item of popup.items) {
      const button = document.createElement('button')
      button.type = 'button'
      if (menu) button.setAttribute('role', 'menuitem')
      button.textContent = item.label
      button.disabled = !item.enabled
      Object.assign(button.style, {
        color: item.enabled ? colors.text : colors.muted, font: 'inherit',
        background: colors.canvas, textAlign: 'left', padding: '6px 10px',
        cursor: item.enabled ? 'pointer' : 'default', border: 'none', borderRadius: '4px',
        outlineColor: colors.select,
      })
      if (item.enabled) {
        buttons.push(button)
        button.addEventListener('click', () => close(item.action))
        button.addEventListener('pointerenter', () => { if (menu) button.focus() })
        button.addEventListener('focus', () => { button.style.background = colors.selectHalo })
        button.addEventListener('blur', () => { button.style.background = colors.canvas })
      }
      panel.append(button)
    }
    panel.addEventListener('keydown', (event) => {
      event.stopPropagation()
      if (event.isComposing || event.keyCode === 229) return
      const index = buttons.indexOf(event.target)
      if (event.key === 'Escape') dismiss()
      else if (menu && ['ArrowUp', 'ArrowDown', 'Home', 'End'].includes(event.key)) {
        const n = buttons.length
        const next = event.key === 'Home' ? 0 : event.key === 'End' ? n - 1 :
          (index + (event.key === 'ArrowDown' ? 1 : -1) + n) % n
        buttons[next]?.focus()
      } else if (event.key === 'Enter' && values.includes(event.target)) buttons[0]?.click()
      else if (event.key === 'Tab') {
        const fields = [...values, ...buttons]
        const i = fields.indexOf(event.target)
        fields[(i + fields.length + (event.shiftKey ? -1 : 1)) % fields.length]?.focus()
      } else return // Leave native editing and button activation alone.
      event.preventDefault()
    })
    document.body.append(panel)
    const dx = tip ? 12 : 0
    panel.style.left = Math.max(rect.left, Math.min(rect.left + popup.at.x + dx, rect.right - panel.offsetWidth)) + 'px'
    panel.style.top = Math.max(rect.top, Math.min(rect.top + popup.at.y + dx, rect.bottom - panel.offsetHeight)) + 'px'
    if (!tip) (values[0] ?? buttons[0] ?? panel).focus({ preventScroll: true })
  }
  return { show, dismiss }
}
