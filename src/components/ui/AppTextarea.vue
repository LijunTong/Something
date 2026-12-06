<script setup lang="ts">
import { ref } from 'vue'

withDefaults(defineProps<{
  placeholder?: string
  rows?: number
  invalid?: boolean
  disabled?: boolean
  readonly?: boolean
  maxlength?: number
  resize?: 'none' | 'vertical'
  ariaLabel?: string
}>(), {
  placeholder: '',
  rows: 3,
  invalid: false,
  disabled: false,
  readonly: false,
  maxlength: undefined,
  resize: 'vertical',
  ariaLabel: ''
})

const model = defineModel<string>({ default: '' })
const area = ref<HTMLTextAreaElement | null>(null)

function onInput(event: Event) {
  model.value = (event.target as HTMLTextAreaElement).value
}
defineExpose({ focus: () => area.value?.focus() })
</script>

<template>
  <textarea
    ref="area"
    class="ui-textarea"
    :class="{ 'is-invalid': invalid, 'is-disabled': disabled }"
    :value="model"
    :rows="rows"
    :placeholder="placeholder"
    :disabled="disabled"
    :readonly="readonly"
    :maxlength="maxlength"
    :aria-label="ariaLabel || undefined"
    :aria-invalid="invalid || undefined"
    :style="{ resize }"
    @input="onInput"
  />
</template>

<style scoped>
.ui-textarea {
  display: block;
  width: 100%;
  min-height: 72px;
  padding: 9px 11px;
  border: 1px solid var(--border);
  border-radius: var(--r-md);
  outline: 0;
  background: var(--surface);
  color: var(--text);
  font: inherit;
  font-size: var(--fs-12);
  line-height: 1.65;
  transition: border-color var(--dur-fast) var(--ease), box-shadow var(--dur-fast) var(--ease);
}
.ui-textarea::placeholder { color: var(--muted); }
.ui-textarea:hover:not(:disabled) { border-color: var(--border-strong); }
.ui-textarea:focus { border-color: var(--primary); box-shadow: 0 0 0 3px var(--primary-softer); }
.ui-textarea.is-invalid { border-color: var(--danger); }
.ui-textarea.is-disabled { background: var(--surface-2); opacity: .7; cursor: not-allowed; }
</style>
