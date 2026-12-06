<script setup lang="ts">
const props = withDefaults(defineProps<{
  disabled?: boolean
  indeterminate?: boolean
  label?: string
}>(), { disabled: false, indeterminate: false, label: '' })

const model = defineModel<boolean>({ default: false })
const emit = defineEmits<{ change: [value: boolean] }>()

function toggle() {
  if (props.disabled) return
  model.value = !model.value
  emit('change', model.value)
}
</script>

<template>
  <button
    type="button"
    role="checkbox"
    class="ui-check"
    :class="{ 'is-checked': model, 'is-disabled': disabled, 'is-mixed': indeterminate && !model }"
    :aria-checked="indeterminate && !model ? 'mixed' : model"
    :aria-label="label || undefined"
    :disabled="disabled"
    @click="toggle"
    @keydown.space.prevent="toggle"
    @keydown.enter.prevent="toggle"
  >
    <span class="ui-check-box" aria-hidden="true">
      <svg v-if="model" viewBox="0 0 24 24"><use href="#i-check" /></svg>
      <span v-else-if="indeterminate" class="ui-check-dash" />
    </span>
    <span v-if="$slots.default || label" class="ui-check-label"><slot>{{ label }}</slot></span>
  </button>
</template>

<style scoped>
.ui-check {
  display: inline-flex;
  align-items: center;
  gap: 9px;
  min-height: 24px;
  min-width: 24px;
  padding: 0;
  border: 0;
  background: transparent;
  color: var(--text);
  font: inherit;
  font-size: var(--fs-12);
  text-align: left;
  cursor: pointer;
}
.ui-check.is-disabled { cursor: not-allowed; opacity: .55; }
.ui-check:focus-visible { outline: 2px solid var(--primary); outline-offset: 3px; border-radius: var(--r-sm); }
.ui-check-box {
  display: grid;
  place-items: center;
  flex: 0 0 auto;
  width: 18px;
  height: 18px;
  border: 1.5px solid var(--border-strong);
  border-radius: var(--r-sm);
  background: var(--surface);
  color: var(--on-primary);
  transition: background var(--dur-fast) var(--ease), border-color var(--dur-fast) var(--ease);
}
.ui-check:hover:not(.is-disabled) .ui-check-box { border-color: var(--primary); }
.ui-check.is-checked .ui-check-box { background: var(--primary); border-color: var(--primary); }
.ui-check.is-mixed .ui-check-box { border-color: var(--primary); }
.ui-check-box svg { width: 12px; height: 12px; stroke-width: 2.4; }
.ui-check-dash { width: 8px; height: 1.5px; border-radius: 2px; background: var(--primary); }
.ui-check-label { min-width: 0; line-height: 1.45; }
</style>
