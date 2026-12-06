<script setup lang="ts">
import AppButton from './AppButton.vue'
import AppModal from './AppModal.vue'

const props = withDefaults(defineProps<{
  title?: string
  content?: string
  confirmText?: string
  cancelText?: string
  danger?: boolean
  loading?: boolean
  hideCancel?: boolean
  closeOnConfirm?: boolean
}>(), {
  title: '确认操作',
  content: '',
  confirmText: '确认',
  cancelText: '取消',
  danger: false,
  loading: false,
  hideCancel: false,
  closeOnConfirm: true
})

const show = defineModel<boolean>('show', { default: false })
const emit = defineEmits<{ confirm: []; cancel: [] }>()

function cancel() {
  show.value = false
  emit('cancel')
}

function confirm() {
  emit('confirm')
  if (props.closeOnConfirm) show.value = false
}
</script>

<template>
  <AppModal v-model:show="show" size="sm" :title="title" :close-on-mask="!loading" :close-on-esc="!loading" @close="cancel">
    <slot>
      <p v-if="content" class="ui-confirm-text">{{ content }}</p>
    </slot>
    <template #footer>
      <AppButton v-if="!hideCancel" variant="ghost" :disabled="loading" @click="cancel">{{ cancelText }}</AppButton>
      <AppButton :variant="danger ? 'danger' : 'primary'" :loading="loading" @click="confirm">{{ confirmText }}</AppButton>
    </template>
  </AppModal>
</template>

<style scoped>
.ui-confirm-text { margin: 0; color: var(--text-2); font-size: var(--fs-12); line-height: 1.75; }
</style>
