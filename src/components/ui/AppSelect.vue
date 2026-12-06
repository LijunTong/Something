<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, reactive, ref, watch } from 'vue'
import type { SelectOption } from './types'

const props = withDefaults(defineProps<{
  options: SelectOption[]
  placeholder?: string
  size?: 'sm' | 'md' | 'lg'
  disabled?: boolean
  clearable?: boolean
  filterable?: boolean
  ariaLabel?: string
}>(), {
  placeholder: '请选择',
  size: 'md',
  disabled: false,
  clearable: false,
  filterable: false,
  ariaLabel: ''
})

const model = defineModel<string | number | null>({ default: null })
const emit = defineEmits<{ change: [value: string | number | null] }>()
const open = ref(false)
const trigger = ref<HTMLElement | null>(null)
const panel = ref<HTMLElement | null>(null)
const filter = ref('')
const active = ref(-1)
const pos = reactive({ left: 0, top: 0, width: 0 })

const selected = computed(() => props.options.find((option) => option.value === model.value) ?? null)
const filtered = computed(() => {
  const keyword = filter.value.trim().toLowerCase()
  if (!keyword) return props.options
  return props.options.filter((option) => option.label.toLowerCase().includes(keyword))
})

function place() {
  const el = trigger.value
  if (!el) return
  const rect = el.getBoundingClientRect()
  const width = Math.max(rect.width, 180)
  let left = Math.min(rect.left, window.innerWidth - width - 8)
  left = Math.max(8, left)
  let top = rect.bottom + 6
  const height = panel.value?.offsetHeight ?? 240
  if (top + height > window.innerHeight - 8) top = Math.max(8, rect.top - height - 6)
  pos.left = left
  pos.top = top
  pos.width = width
}

async function toggle() {
  if (props.disabled) return
  open.value = !open.value
  if (open.value) {
    filter.value = ''
    await nextTick()
    place()
    const index = filtered.value.findIndex((option) => option.value === model.value)
    active.value = index >= 0 ? index : filtered.value.findIndex((option) => !option.disabled)
    await nextTick()
    panel.value?.querySelector<HTMLInputElement>('.ui-select-filter')?.focus()
    panel.value?.querySelector<HTMLElement>('.ui-select-option.is-active')?.scrollIntoView({ block: 'nearest' })
  }
}

function close() {
  open.value = false
  active.value = -1
}

function choose(option: SelectOption) {
  if (option.disabled) return
  model.value = option.value
  emit('change', option.value)
  close()
  trigger.value?.focus()
}

function clear() {
  model.value = null
  emit('change', null)
  trigger.value?.focus()
}

function onTriggerKeydown(event: KeyboardEvent) {
  if (props.disabled) return
  if (!open.value && (event.key === 'ArrowDown' || event.key === 'Enter' || event.key === ' ')) {
    event.preventDefault()
    void toggle()
  } else if (open.value && event.key === 'Escape') {
    event.preventDefault()
    close()
  }
}

function onPanelKeydown(event: KeyboardEvent) {
  if (!open.value) return
  if (event.key === 'Escape') {
    event.preventDefault()
    close()
    trigger.value?.focus()
    return
  }
  if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
    event.preventDefault()
    const list = filtered.value
    if (!list.length) return
    let next = active.value
    const dir = event.key === 'ArrowDown' ? 1 : -1
    for (let i = 0; i < list.length; i += 1) {
      next = (next + dir + list.length) % list.length
      if (!list[next].disabled) break
    }
    active.value = next
    void nextTick(() => panel.value?.querySelector<HTMLElement>('.ui-select-option.is-active')?.scrollIntoView({ block: 'nearest' }))
  } else if (event.key === 'Enter') {
    event.preventDefault()
    const option = filtered.value[active.value]
    if (option) choose(option)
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
</script>

<template>
  <div
    ref="trigger"
    class="ui-select"
    :class="[`ui-select-${size}`, { 'is-open': open, 'is-disabled': disabled, 'is-placeholder': !selected }]"
    role="combobox"
    :aria-expanded="open"
    :aria-label="ariaLabel || undefined"
    aria-haspopup="listbox"
    :tabindex="disabled ? -1 : 0"
    @click="toggle"
    @keydown="onTriggerKeydown"
  >
    <span class="ui-select-value">{{ selected?.label ?? placeholder }}</span>
    <button v-if="clearable && selected && !disabled" type="button" class="ui-select-clear" aria-label="清空" @click.stop="clear">
      <svg viewBox="0 0 24 24"><use href="#i-x" /></svg>
    </button>
    <svg class="ui-select-chevron" viewBox="0 0 24 24" aria-hidden="true"><use href="#i-chev-d" /></svg>
  </div>
  <Teleport to="body">
    <Transition name="ui-select">
      <div
        v-if="open"
        ref="panel"
        class="ui-select-panel"
        role="listbox"
        :aria-label="ariaLabel || undefined"
        :style="{ left: `${pos.left}px`, top: `${pos.top}px`, width: `${pos.width}px` }"
        @keydown="onPanelKeydown"
      >
        <div v-if="filterable" class="ui-select-search">
          <input v-model="filter" class="ui-select-filter" type="text" placeholder="搜索…" aria-label="搜索选项" @keydown.stop="onPanelKeydown">
        </div>
        <div class="ui-select-list">
          <button
            v-for="(option, index) in filtered"
            :key="String(option.value)"
            type="button"
            role="option"
            class="ui-select-option"
            :class="{ 'is-active': index === active, 'is-selected': option.value === model }"
            :aria-selected="option.value === model"
            :disabled="option.disabled"
            @click="choose(option)"
            @mouseenter="active = index"
          >
            <span>{{ option.label }}</span>
            <svg v-if="option.value === model" viewBox="0 0 24 24"><use href="#i-check" /></svg>
          </button>
          <div v-if="filtered.length === 0" class="ui-select-empty">没有匹配项</div>
        </div>
      </div>
    </Transition>
  </Teleport>
</template>

<style scoped>
.ui-select {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
  border: 1px solid var(--border);
  border-radius: var(--r-md);
  background: var(--surface);
  color: var(--text);
  cursor: pointer;
  transition: border-color var(--dur-fast) var(--ease), box-shadow var(--dur-fast) var(--ease);
}
.ui-select:hover:not(.is-disabled) { border-color: var(--border-strong); }
.ui-select.is-open, .ui-select:focus-visible { border-color: var(--primary); box-shadow: 0 0 0 3px var(--primary-softer); outline: none; }
.ui-select.is-disabled { cursor: not-allowed; opacity: .6; background: var(--surface-2); }
.ui-select-sm { min-height: var(--control-sm); padding: 0 9px; font-size: var(--fs-11); }
.ui-select-md { min-height: var(--control-md); padding: 0 10px; font-size: var(--fs-12); }
.ui-select-lg { min-height: var(--control-lg); padding: 0 12px; font-size: var(--fs-13); }
.ui-select-value { flex: 1; min-width: 0; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
.ui-select.is-placeholder .ui-select-value { color: var(--muted); }
.ui-select-chevron { width: 15px; height: 15px; color: var(--muted); transition: transform var(--dur-fast) var(--ease); }
.ui-select.is-open .ui-select-chevron { transform: rotate(180deg); }
.ui-select-clear { display: grid; place-items: center; width: 24px; height: 24px; margin: 0 -5px; padding: 0; border: 0; border-radius: 50%; background: transparent; color: var(--muted); cursor: pointer; }
.ui-select-clear:hover { background: var(--primary-softer); color: var(--primary); }
.ui-select-clear svg { width: 11px; height: 11px; }
.ui-select-panel {
  position: fixed;
  z-index: var(--z-dropdown);
  display: flex;
  flex-direction: column;
  max-height: 300px;
  padding: 5px;
  border: 1px solid var(--border);
  border-radius: var(--r-lg);
  background: var(--surface);
  box-shadow: var(--shadow-pop);
}
.ui-select-search { padding: 4px 4px 6px; }
.ui-select-filter {
  width: 100%;
  min-height: 30px;
  padding: 0 9px;
  border: 1px solid var(--border);
  border-radius: var(--r-sm);
  outline: none;
  background: var(--surface-2);
  color: var(--text);
  font: inherit;
  font-size: var(--fs-12);
}
.ui-select-filter:focus { border-color: var(--primary); }
.ui-select-list { min-height: 0; overflow: auto; }
.ui-select-option {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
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
.ui-select-option:hover:not(:disabled), .ui-select-option.is-active { background: var(--primary-softer); color: var(--primary); }
.ui-select-option.is-selected { color: var(--primary); font-weight: 600; }
.ui-select-option:disabled { cursor: not-allowed; opacity: .45; }
.ui-select-option svg { width: 14px; height: 14px; }
.ui-select-empty { padding: 14px 9px; color: var(--muted); font-size: var(--fs-11); text-align: center; }
.ui-select-enter-active, .ui-select-leave-active { transition: opacity var(--dur-fast) var(--ease), transform var(--dur-fast) var(--ease); }
.ui-select-enter-from, .ui-select-leave-to { opacity: 0; transform: translateY(-3px); }
</style>
