<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, watch } from 'vue'
import { useFocusTrap } from './overlay'

const props = withDefaults(defineProps<{
  title?: string
  subtitle?: string
  width?: number | string
  closeOnMask?: boolean
  closeOnEsc?: boolean
  hideClose?: boolean
  ariaLabel?: string
}>(), {
  title: '',
  subtitle: '',
  width: 424,
  closeOnMask: true,
  closeOnEsc: true,
  hideClose: false,
  ariaLabel: ''
})

const show = defineModel<boolean>('show', { default: false })
const emit = defineEmits<{ close: [] }>()
const panel = ref<HTMLElement | null>(null)
const { activate, deactivate, onKeydown } = useFocusTrap(panel, requestClose)

const panelWidth = computed(() => (typeof props.width === 'number' ? `${props.width}px` : props.width))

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
    <Transition name="ui-drawer">
      <div v-if="show" class="ui-drawer-mask" @mousedown.self="onMask">
        <aside
          ref="panel"
          class="ui-drawer"
          role="dialog"
          aria-modal="true"
          :aria-label="ariaLabel || title || undefined"
          tabindex="-1"
          :style="{ width: panelWidth }"
        >
          <header v-if="title || $slots.header || !hideClose" class="ui-drawer-head">
            <div class="ui-drawer-heading">
              <slot name="header">
                <h2 v-if="title" class="ui-drawer-title">{{ title }}</h2>
                <p v-if="subtitle" class="ui-drawer-sub">{{ subtitle }}</p>
              </slot>
            </div>
            <button v-if="!hideClose" type="button" class="ui-drawer-close" aria-label="关闭" @click="requestClose">
              <svg viewBox="0 0 24 24"><use href="#i-x" /></svg>
            </button>
          </header>
          <div class="ui-drawer-body"><slot /></div>
          <footer v-if="$slots.footer" class="ui-drawer-foot"><slot name="footer" /></footer>
        </aside>
      </div>
    </Transition>
  </Teleport>
</template>

<style scoped>
.ui-drawer-mask {
  position: fixed;
  inset: 0;
  z-index: var(--z-drawer);
  display: flex;
  justify-content: flex-end;
  background: var(--overlay);
}
.ui-drawer {
  display: flex;
  flex-direction: column;
  max-width: 100vw;
  height: 100%;
  border-left: 1px solid var(--border);
  background: var(--surface);
  color: var(--text);
  box-shadow: var(--shadow-3);
  outline: none;
}
.ui-drawer-head {
  display: flex;
  align-items: flex-start;
  gap: 12px;
  padding: 18px 20px 14px;
  border-bottom: 1px solid var(--border-soft);
}
.ui-drawer-heading { flex: 1; min-width: 0; }
.ui-drawer-title { margin: 0; font-size: var(--fs-14); font-weight: 650; line-height: 1.35; }
.ui-drawer-sub { margin: 4px 0 0; color: var(--muted); font-size: var(--fs-11); }
.ui-drawer-close {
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
.ui-drawer-close:hover { background: var(--primary-softer); color: var(--primary); }
.ui-drawer-close:focus-visible { outline: 2px solid var(--primary); outline-offset: 2px; }
.ui-drawer-close svg { width: 15px; height: 15px; }
.ui-drawer-body { flex: 1; min-height: 0; padding: 18px 20px; overflow: auto; }
.ui-drawer-foot {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  gap: 8px;
  padding: 13px 20px;
  border-top: 1px solid var(--border-soft);
}
.ui-drawer-enter-active, .ui-drawer-leave-active { transition: opacity var(--dur) var(--ease); }
.ui-drawer-enter-active .ui-drawer, .ui-drawer-leave-active .ui-drawer { transition: transform var(--dur) var(--ease); }
.ui-drawer-enter-from, .ui-drawer-leave-to { opacity: 0; }
.ui-drawer-enter-from .ui-drawer, .ui-drawer-leave-to .ui-drawer { transform: translateX(18px); }
@media (max-width: 640px) {
  .ui-drawer { width: 100vw !important; }
}
@media (prefers-reduced-motion: reduce) {
  .ui-drawer-enter-active, .ui-drawer-leave-active,
  .ui-drawer-enter-active .ui-drawer, .ui-drawer-leave-active .ui-drawer { transition-duration: .01ms; }
}
</style>
