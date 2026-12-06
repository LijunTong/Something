<script setup lang="ts">
withDefaults(defineProps<{
  icon?: string
  title?: string
  description?: string
  compact?: boolean
}>(), { icon: 'i-box', title: '这里还没有内容', description: '', compact: false })
</script>

<template>
  <div class="ui-empty" :class="{ 'is-compact': compact }">
    <span class="ui-empty-icon" aria-hidden="true">
      <svg viewBox="0 0 24 24"><use :href="`#${icon}`" /></svg>
    </span>
    <p v-if="title" class="ui-empty-title">{{ title }}</p>
    <p v-if="description" class="ui-empty-desc">{{ description }}</p>
    <div v-if="$slots.default" class="ui-empty-actions"><slot /></div>
  </div>
</template>

<style scoped>
.ui-empty {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 6px;
  min-height: 148px;
  padding: 20px;
  text-align: center;
}
.ui-empty.is-compact { min-height: 96px; padding: 12px; }
.ui-empty-icon {
  display: grid;
  place-items: center;
  width: 42px;
  height: 42px;
  margin-bottom: 2px;
  border: 1px solid var(--border);
  border-radius: var(--r-lg);
  background: var(--surface-2);
  color: var(--muted-2);
}
.ui-empty-icon svg { width: 20px; height: 20px; }
.ui-empty-title { margin: 0; color: var(--text-2); font-size: var(--fs-12); font-weight: 600; }
.ui-empty-desc { max-width: 320px; margin: 0; color: var(--muted); font-size: var(--fs-11); line-height: 1.6; }
.ui-empty-actions { margin-top: 6px; }
</style>
