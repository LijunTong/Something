<script setup lang="ts">
import { useToast } from './useToast'

const { items, dismiss } = useToast()
const icons: Record<string, string> = {
  success: 'i-check',
  error: 'i-x',
  warning: 'i-bell',
  info: 'i-bell'
}
</script>

<template>
  <Teleport to="body">
    <div class="ui-toast-host" aria-live="polite" aria-atomic="false">
      <TransitionGroup name="ui-toast">
        <div v-for="item in items" :key="item.id" class="ui-toast" :class="`is-${item.kind}`" role="status">
          <span class="ui-toast-icon" aria-hidden="true">
            <svg viewBox="0 0 24 24"><use :href="`#${icons[item.kind] ?? 'i-bell'}`" /></svg>
          </span>
          <div class="ui-toast-copy">
            <p class="ui-toast-title">{{ item.title }}</p>
            <p v-if="item.description" class="ui-toast-desc">{{ item.description }}</p>
          </div>
          <button type="button" class="ui-toast-close" aria-label="关闭提示" @click="dismiss(item.id)">
            <svg viewBox="0 0 24 24"><use href="#i-x" /></svg>
          </button>
        </div>
      </TransitionGroup>
    </div>
  </Teleport>
</template>

<style scoped>
.ui-toast-host {
  position: fixed;
  right: 20px;
  bottom: 20px;
  z-index: var(--z-toast);
  display: flex;
  flex-direction: column;
  align-items: flex-end;
  gap: 8px;
  pointer-events: none;
}
.ui-toast {
  display: flex;
  align-items: flex-start;
  gap: 10px;
  width: 340px;
  max-width: calc(100vw - 40px);
  padding: 11px 12px;
  border: 1px solid var(--border);
  border-radius: var(--r-lg);
  background: var(--surface);
  color: var(--text);
  box-shadow: var(--shadow-2);
  pointer-events: auto;
}
.ui-toast-icon {
  display: grid;
  place-items: center;
  flex: 0 0 auto;
  width: 22px;
  height: 22px;
  margin-top: 1px;
  border-radius: 50%;
  background: var(--primary-softer);
  color: var(--primary);
}
.ui-toast-icon svg { width: 13px; height: 13px; }
.ui-toast.is-success .ui-toast-icon { background: var(--ok-soft); color: var(--ok); }
.ui-toast.is-error .ui-toast-icon { background: var(--danger-soft); color: var(--danger); }
.ui-toast.is-warning .ui-toast-icon { background: var(--accent-soft); color: var(--accent); }
.ui-toast-copy { flex: 1; min-width: 0; }
.ui-toast-title { margin: 0; font-size: var(--fs-12); font-weight: 600; line-height: 1.5; }
.ui-toast-desc { margin: 2px 0 0; color: var(--muted); font-size: var(--fs-11); line-height: 1.55; }
.ui-toast-close {
  display: grid;
  place-items: center;
  flex: 0 0 auto;
  width: 20px;
  height: 20px;
  padding: 0;
  border: 0;
  border-radius: 50%;
  background: transparent;
  color: var(--muted);
  cursor: pointer;
}
.ui-toast-close:hover { background: var(--primary-softer); color: var(--primary); }
.ui-toast-close svg { width: 11px; height: 11px; }
.ui-toast-enter-active, .ui-toast-leave-active { transition: opacity var(--dur) var(--ease), transform var(--dur) var(--ease); }
.ui-toast-enter-from, .ui-toast-leave-to { opacity: 0; transform: translateY(6px); }
@media (max-width: 640px) {
  .ui-toast-host { right: 12px; bottom: 12px; }
  .ui-toast { width: 100%; }
}
</style>
