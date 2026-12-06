<script setup lang="ts">
import { ref } from 'vue'

withDefaults(defineProps<{
  placeholder?: string
  size?: 'sm' | 'md' | 'lg'
  type?: string
  invalid?: boolean
  disabled?: boolean
  readonly?: boolean
  clearable?: boolean
  maxlength?: number
  autofocus?: boolean
  ariaLabel?: string
}>(), {
  placeholder: '',
  size: 'md',
  type: 'text',
  invalid: false,
  disabled: false,
  readonly: false,
  clearable: false,
  maxlength: undefined,
  autofocus: false,
  ariaLabel: ''
})

const model = defineModel<string>({ default: '' })
const input = ref<HTMLInputElement | null>(null)
const emit = defineEmits<{ clear: []; enter: [event: KeyboardEvent]; focus: [event: FocusEvent]; blur: [event: FocusEvent] }>()

function onInput(event: Event) {
  model.value = (event.target as HTMLInputElement).value
}
function clear() {
  model.value = ''
  emit('clear')
  input.value?.focus()
}
function focus() {
  input.value?.focus()
}
defineExpose({ focus })
</script>

<template>
  <div class="ui-input" :class="[`ui-input-${size}`, { 'is-invalid': invalid, 'is-disabled': disabled, 'is-readonly': readonly }]">
    <span v-if="$slots.prefix" class="ui-input-affix"><slot name="prefix" /></span>
    <input
      ref="input"
      :type="type"
      :value="model"
      :placeholder="placeholder"
      :disabled="disabled"
      :readonly="readonly"
      :maxlength="maxlength"
      :autofocus="autofocus"
      :aria-label="ariaLabel || undefined"
      :aria-invalid="invalid || undefined"
      @input="onInput"
      @keydown.enter="emit('enter', $event)"
      @focus="emit('focus', $event)"
      @blur="emit('blur', $event)"
    >
    <button v-if="clearable && model && !disabled && !readonly" type="button" class="ui-input-clear" aria-label="清空" @click="clear">
      <svg viewBox="0 0 24 24"><use href="#i-x" /></svg>
    </button>
    <span v-if="$slots.suffix" class="ui-input-affix"><slot name="suffix" /></span>
  </div>
</template>

<style scoped>
.ui-input {
  display: flex;
  align-items: center;
  gap: 7px;
  min-width: 0;
  border: 1px solid var(--border);
  border-radius: var(--r-md);
  background: var(--surface);
  color: var(--text);
  transition: border-color var(--dur-fast) var(--ease), box-shadow var(--dur-fast) var(--ease), background var(--dur-fast) var(--ease);
}
.ui-input:hover:not(.is-disabled) { border-color: var(--border-strong); }
.ui-input:focus-within { border-color: var(--primary); box-shadow: 0 0 0 3px var(--primary-softer); }
.ui-input.is-invalid { border-color: var(--danger); }
.ui-input.is-invalid:focus-within { box-shadow: 0 0 0 3px var(--danger-soft); }
.ui-input.is-disabled { background: var(--surface-2); opacity: .7; }
.ui-input-sm { min-height: var(--control-sm); padding: 0 8px; }
.ui-input-md { min-height: var(--control-md); padding: 0 10px; }
.ui-input-lg { min-height: var(--control-lg); padding: 0 12px; }
.ui-input input {
  flex: 1;
  min-width: 0;
  height: calc(var(--control-md) - 2px);
  min-height: 24px;
  padding: 0;
  border: 0;
  outline: 0;
  background: transparent;
  color: inherit;
  font: inherit;
  font-size: var(--fs-12);
}
.ui-input-sm input { height: calc(var(--control-sm) - 2px); font-size: var(--fs-11); }
.ui-input-lg input { height: calc(var(--control-lg) - 2px); font-size: var(--fs-13); }
.ui-input input::placeholder { color: var(--muted); }
.ui-input input:disabled { cursor: not-allowed; }
.ui-input-affix { display: inline-flex; flex: 0 0 auto; align-items: center; color: var(--muted); }
.ui-input-affix svg { width: 15px; height: 15px; }
.ui-input-clear {
  display: inline-grid;
  place-items: center;
  flex: 0 0 auto;
  width: 20px;
  height: 20px;
  padding: 0;
  border: 0;
  border-radius: var(--r-full);
  background: transparent;
  color: var(--muted);
  cursor: pointer;
}
.ui-input-clear:hover { background: var(--primary-softer); color: var(--primary); }
.ui-input-clear svg { width: 12px; height: 12px; }
</style>
