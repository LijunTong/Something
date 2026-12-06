<script setup lang="ts">
const props = withDefaults(defineProps<{ disabled?: boolean; label?: string }>(), { disabled: false, label: '' })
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
    role="switch"
    class="ui-switch"
    :class="{ 'is-on': model, 'is-disabled': disabled }"
    :aria-checked="model"
    :aria-label="label || undefined"
    :disabled="disabled"
    @click="toggle"
    @keydown.space.prevent="toggle"
    @keydown.enter.prevent="toggle"
  >
    <span class="ui-switch-knob" aria-hidden="true" />
  </button>
</template>

<style scoped>
.ui-switch {
  position: relative;
  display: inline-flex;
  align-items: center;
  flex: 0 0 auto;
  width: 40px;
  height: 24px;
  padding: 3px;
  border: 1px solid var(--border-strong);
  border-radius: var(--r-full);
  background: var(--surface-2);
  cursor: pointer;
  transition: background var(--dur) var(--ease), border-color var(--dur) var(--ease);
}
.ui-switch:hover:not(:disabled) { border-color: var(--primary); }
.ui-switch:focus-visible { outline: 2px solid var(--primary); outline-offset: 3px; }
.ui-switch.is-on { background: var(--primary); border-color: var(--primary); }
.ui-switch.is-disabled { cursor: not-allowed; opacity: .5; }
.ui-switch-knob {
  width: 18px;
  height: 18px;
  border-radius: 50%;
  background: var(--surface);
  box-shadow: 0 1px 2px rgba(0, 0, 0, .18);
  transform: translateX(0);
  transition: transform var(--dur) var(--ease);
}
.ui-switch.is-on .ui-switch-knob { transform: translateX(16px); background: var(--on-primary); }
</style>
