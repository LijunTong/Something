<script setup lang="ts">
withDefaults(defineProps<{
  label?: string
  hint?: string
  error?: string
  required?: boolean
  forId?: string
}>(), { label: '', hint: '', error: '', required: false, forId: '' })
</script>

<template>
  <div class="ui-field" :class="{ 'has-error': error }">
    <label v-if="label" class="ui-field-label" :for="forId || undefined">
      {{ label }}<span v-if="required" class="ui-field-required" aria-hidden="true">*</span>
    </label>
    <div class="ui-field-control"><slot /></div>
    <p v-if="error" class="ui-field-error" role="alert">{{ error }}</p>
    <p v-else-if="hint" class="ui-field-hint">{{ hint }}</p>
  </div>
</template>

<style scoped>
.ui-field { display: flex; flex-direction: column; gap: 5px; min-width: 0; }
.ui-field-label { color: var(--text-2); font-size: var(--fs-11); font-weight: 600; line-height: 1.45; }
.ui-field-required { margin-left: 3px; color: var(--danger); }
.ui-field-control { min-width: 0; }
.ui-field-hint, .ui-field-error { margin: 0; font-size: var(--fs-11); line-height: 1.5; }
.ui-field-hint { color: var(--muted); }
.ui-field-error { color: var(--danger); }
</style>
