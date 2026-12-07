<script setup lang="ts">
import { useRouter } from 'vue-router'

// 卡片标题 = 跳转模块页的链接（原「更多 →」的职责移到这里）：
// 指针手 + 悬停链接样式；挂件窗口里 router.push 由 Widget 的路由守卫转给主窗口。
const props = defineProps<{ icon: string; label: string; count?: number; route: string }>()
const router = useRouter()
function open() {
  void router.push(props.route)
}
</script>

<template>
  <h2 class="hc-title" :title="'打开' + label + '页'" @click="open">
    <svg class="i" viewBox="0 0 24 24"><use :href="icon" /></svg>{{ label }}
    <span v-if="count !== undefined">{{ count }}</span>
  </h2>
</template>
