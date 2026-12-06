<script setup lang="ts">
withDefaults(defineProps<{
  label: string
  size?: 'sm' | 'md' | 'lg'
  variant?: 'plain' | 'solid'
  disabled?: boolean
}>(), { size: 'md', variant: 'plain', disabled: false })

const emit = defineEmits<{ click: [event: MouseEvent] }>()
</script>

<template>
  <button
    type="button"
    class="ui-icon-btn"
    :class="[`ui-icon-btn-${size}`, `is-${variant}`]"
    :aria-label="label"
    :title="label"
    :disabled="disabled"
    @click="emit('click', $event)"
  >
    <slot />
  </button>
</template>

<style scoped>
.ui-icon-btn {
  display: inline-grid;
  place-items: center;
  padding: 0;
  border: 1px solid var(--border);
  border-radius: var(--r-md);
  background: var(--surface);
  color: var(--text-2);
  cursor: pointer;
  transition: background var(--dur-fast) var(--ease), border-color var(--dur-fast) var(--ease), color var(--dur-fast) var(--ease);
}
.ui-icon-btn:hover:not(:disabled) { background: var(--primary-softer); border-color: var(--primary-soft); color: var(--primary); }
.ui-icon-btn:disabled { cursor: not-allowed; opacity: .5; }
.ui-icon-btn:focus-visible { outline: 2px solid var(--primary); outline-offset: 2px; }
.ui-icon-btn-sm { width: var(--control-sm); height: var(--control-sm); }
.ui-icon-btn-md { width: var(--control-md); height: var(--control-md); }
.ui-icon-btn-lg { width: var(--control-lg); height: var(--control-lg); }
.ui-icon-btn.is-solid { background: var(--primary); border-color: var(--primary); color: var(--on-primary); }
.ui-icon-btn.is-solid:hover:not(:disabled) { background: var(--primary-hover); border-color: var(--primary-hover); color: var(--on-primary); }
.ui-icon-btn svg { width: 16px; height: 16px; }
.ui-icon-btn-sm svg { width: 14px; height: 14px; }
.ui-icon-btn-lg svg { width: 18px; height: 18px; }
</style>
