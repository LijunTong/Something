<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, reactive, ref, watch } from 'vue'
import type { MenuItem } from './types'

const props = withDefaults(defineProps<{
  items: MenuItem[]
  width?: number
  align?: 'start' | 'end'
  ariaLabel?: string
}>(), { width: 180, align: 'start', ariaLabel: '更多操作' })

const emit = defineEmits<{ select: [key: string] }>()
const open = ref(false)
const trigger = ref<HTMLElement | null>(null)
const panel = ref<HTMLElement | null>(null)
const active = ref(-1)
const pos = reactive({ left: 0, top: 0, width: 180 })

const actionable = computed(() => props.items.filter((item) => !item.divider && !item.disabled))

function place() {
  const el = trigger.value
  const menu = panel.value
  if (!el) return
  const rect = el.getBoundingClientRect()
  const width = props.width
  const height = menu?.offsetHeight ?? 44 * props.items.length
  let left = props.align === 'end' ? rect.right - width : rect.left
  left = Math.min(Math.max(8, left), window.innerWidth - width - 8)
  let top = rect.bottom + 6
  if (top + height > window.innerHeight - 8) top = Math.max(8, rect.top - height - 6)
  pos.left = left
  pos.top = top
  pos.width = width
}

async function toggle() {
  open.value = !open.value
  if (open.value) {
    await nextTick()
    place()
    active.value = actionable.value.length ? 0 : -1
    panel.value?.querySelector<HTMLButtonElement>('.ui-menu-item')?.focus()
  }
}

function close() {
  open.value = false
  active.value = -1
}

function choose(item: MenuItem) {
  if (item.disabled || item.divider) return
  close()
  emit('select', item.key)
}

function onKeydown(event: KeyboardEvent) {
  if (!open.value) return
  const list = actionable.value
  if (event.key === 'Escape') {
    event.preventDefault()
    close()
    trigger.value?.querySelector<HTMLElement>('button, [tabindex]')?.focus()
    return
  }
  if (!list.length) return
  if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
    event.preventDefault()
    const dir = event.key === 'ArrowDown' ? 1 : -1
    active.value = (active.value + dir + list.length) % list.length
    const buttons = panel.value?.querySelectorAll<HTMLButtonElement>('.ui-menu-item')
    const target = Array.from(buttons ?? []).find((btn) => btn.dataset.key === list[active.value].key)
    target?.focus()
  } else if (event.key === 'Home' || event.key === 'End') {
    event.preventDefault()
    active.value = event.key === 'Home' ? 0 : list.length - 1
    const buttons = panel.value?.querySelectorAll<HTMLButtonElement>('.ui-menu-item')
    const target = Array.from(buttons ?? []).find((btn) => btn.dataset.key === list[active.value].key)
    target?.focus()
  }
}

function onPointerDown(event: MouseEvent) {
  const target = event.target as Node
  if (panel.value?.contains(target) || trigger.value?.contains(target)) return
  close()
}

function onViewport() {
  if (open.value) place()
}

watch(open, (value) => {
  if (value) {
    document.addEventListener('mousedown', onPointerDown, true)
    document.addEventListener('keydown', onKeydown, true)
    window.addEventListener('resize', onViewport)
    window.addEventListener('scroll', onViewport, true)
  } else {
    document.removeEventListener('mousedown', onPointerDown, true)
    document.removeEventListener('keydown', onKeydown, true)
    window.removeEventListener('resize', onViewport)
    window.removeEventListener('scroll', onViewport, true)
  }
})

onBeforeUnmount(() => {
  document.removeEventListener('mousedown', onPointerDown, true)
  document.removeEventListener('keydown', onKeydown, true)
  window.removeEventListener('resize', onViewport)
  window.removeEventListener('scroll', onViewport, true)
})
</script>

<template>
  <div ref="trigger" class="ui-menu-trigger">
    <slot name="trigger" :open="open" :toggle="toggle" />
  </div>
  <Teleport to="body">
    <Transition name="ui-menu">
      <div
        v-if="open"
        ref="panel"
        class="ui-menu"
        role="menu"
        :aria-label="ariaLabel"
        :style="{ left: `${pos.left}px`, top: `${pos.top}px`, width: `${pos.width}px` }"
      >
        <template v-for="item in items" :key="item.key">
          <div v-if="item.divider" class="ui-menu-sep" role="separator" />
          <button
            v-else
            type="button"
            role="menuitem"
            class="ui-menu-item"
            :class="{ 'is-danger': item.danger }"
            :data-key="item.key"
            :disabled="item.disabled"
            @click="choose(item)"
          >
            <svg v-if="item.icon" viewBox="0 0 24 24"><use :href="`#${item.icon}`" /></svg>
            <span>{{ item.label }}</span>
          </button>
        </template>
      </div>
    </Transition>
  </Teleport>
</template>

<style scoped>
.ui-menu-trigger { display: inline-flex; }
.ui-menu {
  position: fixed;
  z-index: var(--z-dropdown);
  display: flex;
  flex-direction: column;
  gap: 1px;
  padding: 5px;
  border: 1px solid var(--border);
  border-radius: var(--r-lg);
  background: var(--surface);
  box-shadow: var(--shadow-pop);
}
.ui-menu-item {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  min-height: 32px;
  padding: 0 9px;
  border: 0;
  border-radius: var(--r-sm);
  background: transparent;
  color: var(--text-2);
  font: inherit;
  font-size: var(--fs-12);
  text-align: left;
  cursor: pointer;
}
.ui-menu-item:hover:not(:disabled), .ui-menu-item:focus-visible { background: var(--primary-softer); color: var(--primary); outline: none; }
.ui-menu-item:disabled { cursor: not-allowed; opacity: .45; }
.ui-menu-item.is-danger { color: var(--danger); }
.ui-menu-item.is-danger:hover:not(:disabled), .ui-menu-item.is-danger:focus-visible { background: var(--danger-soft); color: var(--danger); }
.ui-menu-item svg { width: 15px; height: 15px; }
.ui-menu-sep { height: 1px; margin: 4px 6px; background: var(--border-soft); }
.ui-menu-enter-active, .ui-menu-leave-active { transition: opacity var(--dur-fast) var(--ease), transform var(--dur-fast) var(--ease); }
.ui-menu-enter-from, .ui-menu-leave-to { opacity: 0; transform: translateY(-3px); }
</style>
