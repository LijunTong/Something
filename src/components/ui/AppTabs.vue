<script setup lang="ts">
import type { TabItem } from './types'

const props = withDefaults(defineProps<{
  items: TabItem[]
  variant?: 'line' | 'pill'
  ariaLabel?: string
}>(), { variant: 'line', ariaLabel: '选项卡' })

const model = defineModel<string>({ default: '' })
const emit = defineEmits<{ change: [key: string] }>()

function select(item: TabItem) {
  if (item.disabled) return
  model.value = item.key
  emit('change', item.key)
}

function onKeydown(event: KeyboardEvent, index: number) {
  const list = props.items.map((item, i) => ({ item, i })).filter(({ item }) => !item.disabled)
  if (list.length === 0) return
  const pos = list.findIndex(({ i }) => i === index)
  let next = pos
  if (event.key === 'ArrowRight' || event.key === 'ArrowDown') next = (pos + 1) % list.length
  else if (event.key === 'ArrowLeft' || event.key === 'ArrowUp') next = (pos - 1 + list.length) % list.length
  else if (event.key === 'Home') next = 0
  else if (event.key === 'End') next = list.length - 1
  else return
  event.preventDefault()
  const target = event.currentTarget as HTMLElement
  const buttons = target.parentElement?.querySelectorAll<HTMLButtonElement>('[role="tab"]')
  buttons?.[list[next].i]?.focus()
  select(list[next].item)
}
</script>

<template>
  <div class="ui-tabs" :class="`is-${variant}`" role="tablist" :aria-label="ariaLabel">
    <button
      v-for="(item, index) in items"
      :key="item.key"
      type="button"
      role="tab"
      class="ui-tab"
      :class="{ 'is-active': model === item.key }"
      :aria-selected="model === item.key"
      :tabindex="model === item.key ? 0 : -1"
      :disabled="item.disabled"
      @click="select(item)"
      @keydown="onKeydown($event, index)"
    >
      <span class="ui-tab-label">{{ item.label }}</span>
      <span v-if="item.count !== undefined" class="ui-tab-count">{{ item.count }}</span>
    </button>
  </div>
</template>

<style scoped>
.ui-tabs {
  display: flex;
  align-items: center;
  gap: 2px;
  min-width: 0;
  overflow-x: auto;
  scrollbar-width: none;
}
.ui-tabs::-webkit-scrollbar { display: none; }
.ui-tab {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  flex: 0 0 auto;
  min-height: 34px;
  padding: 0 12px;
  border: 0;
  border-bottom: 2px solid transparent;
  border-radius: 0;
  background: transparent;
  color: var(--muted);
  font: inherit;
  font-size: var(--fs-control, 14px);
  font-weight: 500;
  cursor: pointer;
  transition: color var(--dur-fast) var(--ease), border-color var(--dur-fast) var(--ease), background var(--dur-fast) var(--ease);
}
.ui-tab:hover:not(:disabled) { color: var(--text); }
.ui-tab.is-active { color: var(--primary); border-bottom-color: var(--primary); font-weight: 600; }
.ui-tab:disabled { cursor: not-allowed; opacity: .45; }
.ui-tab:focus-visible { outline: 2px solid var(--primary); outline-offset: -2px; border-radius: 2px; }
.ui-tab-count {
  display: inline-grid;
  place-items: center;
  min-width: 18px;
  height: 18px;
  padding: 0 4px;
  border-radius: 2px;
  background: var(--surface-2);
  color: var(--muted);
  font-family: var(--font-mono);
  font-size: var(--fs-11, 13px);
  line-height: 18px;
}
.ui-tab.is-active .ui-tab-count { background: var(--primary-soft); color: var(--primary); }

/* 状态 / 筛选：紧凑方角，选中用主色浅底，不抢视图 tab 的主次 */
.ui-tabs.is-pill { gap: 2px; padding: 0; border: 0; background: transparent; }
.ui-tabs.is-pill .ui-tab {
  min-height: 30px;
  padding: 0 10px;
  border: 0;
  border-radius: 2px;
  font-size: var(--fs-11, 13px);
}
.ui-tabs.is-pill .ui-tab:hover:not(:disabled) { background: var(--surface-2); }
.ui-tabs.is-pill .ui-tab.is-active { background: var(--primary-soft); color: var(--primary); box-shadow: none; }
.ui-tabs.is-pill .ui-tab-count { background: transparent; }
.ui-tabs.is-pill .ui-tab.is-active .ui-tab-count { background: transparent; color: var(--primary); }
</style>
