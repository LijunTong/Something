<script setup lang="ts">
import { nextTick, onBeforeUnmount, reactive, ref, watch } from 'vue'

const props = withDefaults(defineProps<{
  width?: number
  placement?: 'bottom-start' | 'bottom-end' | 'top-start' | 'top-end'
  offset?: number
  ariaLabel?: string
}>(), { width: 220, placement: 'bottom-start', offset: 6, ariaLabel: '' })

const emit = defineEmits<{ openChange: [open: boolean] }>()
const open = ref(false)
const trigger = ref<HTMLElement | null>(null)
const panel = ref<HTMLElement | null>(null)
const pos = reactive({ left: 0, top: 0 })

function place() {
  const el = trigger.value
  if (!el) return
  const rect = el.getBoundingClientRect()
  const width = props.width
  const height = panel.value?.offsetHeight ?? 120
  let left = props.placement.endsWith('end') ? rect.right - width : rect.left
  left = Math.min(Math.max(8, left), window.innerWidth - width - 8)
  let top = props.placement.startsWith('top') ? rect.top - height - props.offset : rect.bottom + props.offset
  if (top < 8) top = rect.bottom + props.offset
  if (top + height > window.innerHeight - 8) top = Math.max(8, rect.top - height - props.offset)
  pos.left = left
  pos.top = top
}

async function toggle() {
  open.value = !open.value
  if (open.value) {
    await nextTick()
    place()
  }
}

function close() {
  open.value = false
}

function onPointerDown(event: MouseEvent) {
  const target = event.target as Node
  if (panel.value?.contains(target) || trigger.value?.contains(target)) return
  close()
}

function onKeydown(event: KeyboardEvent) {
  if (event.key === 'Escape' && open.value) {
    event.preventDefault()
    close()
    trigger.value?.focus()
  }
}

function onViewport() {
  if (open.value) place()
}

watch(open, (value) => {
  emit('openChange', value)
  if (value) {
    document.addEventListener('mousedown', onPointerDown, true)
    window.addEventListener('resize', onViewport)
    window.addEventListener('scroll', onViewport, true)
  } else {
    document.removeEventListener('mousedown', onPointerDown, true)
    window.removeEventListener('resize', onViewport)
    window.removeEventListener('scroll', onViewport, true)
  }
})

onBeforeUnmount(() => {
  document.removeEventListener('mousedown', onPointerDown, true)
  window.removeEventListener('resize', onViewport)
  window.removeEventListener('scroll', onViewport, true)
})

defineExpose({ close, toggle })
</script>

<template>
  <div ref="trigger" class="ui-popover-trigger" @keydown="onKeydown">
    <slot name="trigger" :open="open" :toggle="toggle" />
  </div>
  <Teleport to="body">
    <Transition name="ui-popover">
      <div
        v-if="open"
        ref="panel"
        class="ui-popover"
        role="dialog"
        :aria-label="ariaLabel || undefined"
        :style="{ left: `${pos.left}px`, top: `${pos.top}px`, width: width ? `${width}px` : undefined }"
      >
        <slot :close="close" />
      </div>
    </Transition>
  </Teleport>
</template>

<style scoped>
.ui-popover-trigger { display: inline-flex; }
.ui-popover {
  position: fixed;
  z-index: var(--z-dropdown);
  padding: 12px;
  border: 1px solid var(--border);
  border-radius: var(--r-lg);
  background: var(--surface);
  color: var(--text);
  box-shadow: var(--shadow-pop);
}
.ui-popover-enter-active, .ui-popover-leave-active { transition: opacity var(--dur-fast) var(--ease), transform var(--dur-fast) var(--ease); }
.ui-popover-enter-from, .ui-popover-leave-to { opacity: 0; transform: translateY(-3px); }
</style>
