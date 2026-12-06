<script setup lang="ts">
import { nextTick, onBeforeUnmount, ref, watch } from 'vue'
import { useFocusTrap } from './overlay'

const props = withDefaults(defineProps<{
  title?: string
  subtitle?: string
  size?: 'sm' | 'md' | 'lg'
  closeOnMask?: boolean
  closeOnEsc?: boolean
  hideClose?: boolean
  ariaLabel?: string
}>(), {
  title: '',
  subtitle: '',
  size: 'md',
  closeOnMask: true,
  closeOnEsc: true,
  hideClose: false,
  ariaLabel: ''
})

const show = defineModel<boolean>('show', { default: false })
const emit = defineEmits<{ close: [] }>()
const panel = ref<HTMLElement | null>(null)
const { activate, deactivate, onKeydown } = useFocusTrap(panel, requestClose)

function requestClose() {
  show.value = false
  emit('close')
}

function onKey(event: KeyboardEvent) {
  if (event.key === 'Escape' && !props.closeOnEsc) return
  onKeydown(event)
}

function onMask() {
  if (props.closeOnMask) requestClose()
}

watch(show, async (open) => {
  if (open) {
    await nextTick()
    activate()
    window.addEventListener('keydown', onKey)
  } else {
    window.removeEventListener('keydown', onKey)
    deactivate()
  }
}, { immediate: true })

onBeforeUnmount(() => window.removeEventListener('keydown', onKey))
</script>

<template>
  <Teleport to="body">
    <Transition name="ui-modal">
      <div v-if="show" class="ui-modal-mask" @mousedown.self="onMask">
        <div
          ref="panel"
          class="ui-modal"
          :class="`ui-modal-${size}`"
          role="dialog"
          aria-modal="true"
          :aria-label="ariaLabel || title || undefined"
          tabindex="-1"
        >
          <header v-if="title || $slots.header || !hideClose" class="ui-modal-head">
            <div class="ui-modal-heading">
              <slot name="header">
                <h2 v-if="title" class="ui-modal-title">{{ title }}</h2>
                <p v-if="subtitle" class="ui-modal-sub">{{ subtitle }}</p>
              </slot>
            </div>
            <button v-if="!hideClose" type="button" class="ui-modal-close" aria-label="关闭" @click="requestClose">
              <svg viewBox="0 0 24 24"><use href="#i-x" /></svg>
            </button>
          </header>
          <div class="ui-modal-body"><slot /></div>
          <footer v-if="$slots.footer" class="ui-modal-foot"><slot name="footer" /></footer>
        </div>
      </div>
    </Transition>
  </Teleport>
</template>

<style scoped>
.ui-modal-mask {
  position: fixed;
  inset: 0;
  z-index: var(--z-modal);
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 32px;
  background: var(--overlay);
  backdrop-filter: blur(2px);
}
.ui-modal {
  display: flex;
  flex-direction: column;
  width: 100%;
  max-height: calc(100vh - 64px);
  border: 1px solid var(--border);
  border-radius: var(--r-xl);
  background: var(--surface);
  color: var(--text);
  box-shadow: var(--shadow-3);
  outline: none;
}
.ui-modal-sm { max-width: 420px; }
.ui-modal-md { max-width: 560px; }
.ui-modal-lg { max-width: 720px; }
.ui-modal-head {
  display: flex;
  align-items: flex-start;
  gap: 12px;
  padding: 18px 20px 14px;
  border-bottom: 1px solid var(--border-soft);
}
.ui-modal-heading { flex: 1; min-width: 0; }
.ui-modal-title { margin: 0; font-size: var(--fs-14); font-weight: 650; line-height: 1.35; }
.ui-modal-sub { margin: 4px 0 0; color: var(--muted); font-size: var(--fs-11); }
.ui-modal-close {
  display: grid;
  place-items: center;
  flex: 0 0 auto;
  width: 28px;
  height: 28px;
  margin: -2px -4px 0 0;
  padding: 0;
  border: 0;
  border-radius: var(--r-full);
  background: transparent;
  color: var(--muted);
  cursor: pointer;
}
.ui-modal-close:hover { background: var(--primary-softer); color: var(--primary); }
.ui-modal-close:focus-visible { outline: 2px solid var(--primary); outline-offset: 2px; }
.ui-modal-close svg { width: 15px; height: 15px; }
.ui-modal-body { flex: 1; min-height: 0; padding: 18px 20px; overflow: auto; }
.ui-modal-foot {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  gap: 8px;
  padding: 13px 20px;
  border-top: 1px solid var(--border-soft);
}
.ui-modal-enter-active, .ui-modal-leave-active { transition: opacity var(--dur) var(--ease); }
.ui-modal-enter-active .ui-modal, .ui-modal-leave-active .ui-modal { transition: transform var(--dur) var(--ease), opacity var(--dur) var(--ease); }
.ui-modal-enter-from, .ui-modal-leave-to { opacity: 0; }
.ui-modal-enter-from .ui-modal, .ui-modal-leave-to .ui-modal { transform: translateY(6px) scale(.99); opacity: 0; }
@media (max-width: 640px) {
  .ui-modal-mask { align-items: flex-end; padding: 0; }
  .ui-modal { max-width: none; max-height: 92vh; border-radius: var(--r-xl) var(--r-xl) 0 0; }
}
@media (prefers-reduced-motion: reduce) {
  .ui-modal-enter-active, .ui-modal-leave-active,
  .ui-modal-enter-active .ui-modal, .ui-modal-leave-active .ui-modal { transition-duration: .01ms; }
}
</style>
