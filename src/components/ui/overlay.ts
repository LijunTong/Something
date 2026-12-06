import { onBeforeUnmount, type Ref } from 'vue'

let lockCount = 0
let previousOverflow = ''

function lockBody() {
  if (lockCount === 0) {
    previousOverflow = document.body.style.overflow
    document.body.style.overflow = 'hidden'
  }
  lockCount += 1
}

function unlockBody() {
  lockCount = Math.max(0, lockCount - 1)
  if (lockCount === 0) document.body.style.overflow = previousOverflow
}

const FOCUSABLE = [
  'a[href]',
  'button:not([disabled])',
  'input:not([disabled])',
  'select:not([disabled])',
  'textarea:not([disabled])',
  '[tabindex]:not([tabindex="-1"])'
].join(',')

/**
 * 弹层共用的焦点与滚动管理：
 * 打开时记住触发元素、锁 body 滚动、把焦点送进面板；
 * 关闭时恢复滚动并把焦点还给触发元素；Tab 在面板内循环，Esc 关闭。
 */
export function useFocusTrap(panel: Ref<HTMLElement | null>, onClose: () => void) {
  let previous: HTMLElement | null = null
  let active = false

  function activate() {
    if (active) return
    active = true
    previous = document.activeElement instanceof HTMLElement ? document.activeElement : null
    lockBody()
    requestAnimationFrame(() => {
      const el = panel.value
      if (!el) return
      const target = el.querySelector<HTMLElement>('[autofocus]') || el
      target.focus()
    })
  }

  function deactivate() {
    if (!active) return
    active = false
    unlockBody()
    previous?.focus?.()
    previous = null
  }

  function onKeydown(event: KeyboardEvent) {
    if (!active) return
    if (event.key === 'Escape') {
      event.preventDefault()
      onClose()
      return
    }
    if (event.key !== 'Tab') return
    const el = panel.value
    if (!el) return
    const nodes = Array.from(el.querySelectorAll<HTMLElement>(FOCUSABLE)).filter(
      (node) => node.offsetParent !== null || node === document.activeElement
    )
    if (nodes.length === 0) {
      event.preventDefault()
      el.focus()
      return
    }
    const first = nodes[0]
    const last = nodes[nodes.length - 1]
    const current = document.activeElement
    if (event.shiftKey && (current === first || !el.contains(current))) {
      event.preventDefault()
      last.focus()
    } else if (!event.shiftKey && (current === last || !el.contains(current))) {
      event.preventDefault()
      first.focus()
    }
  }

  onBeforeUnmount(deactivate)

  return { activate, deactivate, onKeydown }
}
