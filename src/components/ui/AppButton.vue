<script setup lang="ts">
import { computed } from 'vue'

const props = withDefaults(defineProps<{
  variant?: 'primary' | 'secondary' | 'ghost' | 'quiet' | 'danger'
  size?: 'sm' | 'md' | 'lg'
  type?: 'button' | 'submit' | 'reset'
  loading?: boolean
  disabled?: boolean
  block?: boolean
  iconOnly?: boolean
  ariaLabel?: string
}>(), {
  variant: 'secondary',
  size: 'md',
  type: 'button',
  loading: false,
  disabled: false,
  block: false,
  iconOnly: false,
  ariaLabel: ''
})

const emit = defineEmits<{ click: [event: MouseEvent] }>()
const blocked = computed(() => props.disabled || props.loading)

function onClick(event: MouseEvent) {
  if (blocked.value) {
    event.preventDefault()
    event.stopPropagation()
    return
  }
  emit('click', event)
}
</script>

<template>
  <button
    :type="type"
    class="ui-btn"
    :class="[`ui-btn-${variant}`, `ui-btn-${size}`, { 'is-block': block, 'is-icon': iconOnly, 'is-loading': loading }]"
    :disabled="blocked"
    :aria-busy="loading || undefined"
    :aria-label="ariaLabel || undefined"
    @click="onClick"
  >
    <span v-if="loading" class="ui-btn-spinner" aria-hidden="true" />
    <slot v-else name="icon" />
    <span v-if="$slots.default" class="ui-btn-label"><slot /></span>
  </button>
</template>

<style scoped>
.ui-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 6px;
  min-width: 0;
  border: 1px solid transparent;
  border-radius: var(--r-md);
  font-family: inherit;
  font-size: var(--fs-12);
  font-weight: 600;
  line-height: 1;
  white-space: nowrap;
  cursor: pointer;
  transition: background var(--dur-fast) var(--ease), border-color var(--dur-fast) var(--ease), color var(--dur-fast) var(--ease), box-shadow var(--dur-fast) var(--ease);
}
.ui-btn:disabled { cursor: not-allowed; opacity: .52; }
.ui-btn.is-loading:disabled { cursor: progress; opacity: .78; }
.ui-btn:focus-visible { outline: 2px solid var(--primary); outline-offset: 2px; }
.ui-btn-sm { min-height: var(--control-sm); padding: 0 10px; font-size: var(--fs-11); border-radius: var(--r-sm); }
.ui-btn-md { min-height: var(--control-md); padding: 0 13px; }
.ui-btn-lg { min-height: var(--control-lg); padding: 0 16px; font-size: var(--fs-13); }
.ui-btn.is-icon { width: var(--control-md); padding: 0; }
.ui-btn-sm.is-icon { width: var(--control-sm); }
.ui-btn-lg.is-icon { width: var(--control-lg); }
.ui-btn.is-block { display: flex; width: 100%; }
.ui-btn svg { width: 16px; height: 16px; }
.ui-btn-sm svg { width: 14px; height: 14px; }
.ui-btn-label { overflow: hidden; text-overflow: ellipsis; }

.ui-btn-primary { background: var(--primary); border-color: var(--primary); color: var(--on-primary); }
.ui-btn-primary:hover:not(:disabled) { background: var(--primary-hover); border-color: var(--primary-hover); }
.ui-btn-secondary { background: var(--surface); border-color: var(--border); color: var(--text); }
.ui-btn-secondary:hover:not(:disabled) { background: var(--primary-softer); border-color: var(--primary-soft); color: var(--primary); }
.ui-btn-ghost { background: transparent; border-color: transparent; color: var(--text-2); }
.ui-btn-ghost:hover:not(:disabled) { background: var(--primary-softer); color: var(--primary); }
.ui-btn-quiet { background: transparent; border-color: transparent; color: var(--primary); }
.ui-btn-quiet:hover:not(:disabled) { background: var(--primary-softer); }
.ui-btn-danger { background: var(--danger); border-color: var(--danger); color: var(--on-primary); }
.ui-btn-danger:hover:not(:disabled) { filter: brightness(.94); }
.ui-btn-spinner {
  width: 14px;
  height: 14px;
  border: 2px solid currentColor;
  border-right-color: transparent;
  border-radius: 50%;
  animation: ui-spin .7s linear infinite;
}
@keyframes ui-spin { to { transform: rotate(360deg); } }
@media (prefers-reduced-motion: reduce) {
  .ui-btn, .ui-btn-spinner { transition-duration: .01ms; animation-duration: .01ms; }
}
</style>
