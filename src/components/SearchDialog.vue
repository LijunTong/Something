<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue'
import { useRouter } from 'vue-router'
import { NModal, NInput, NEmpty, NSpin, NTag } from 'naive-ui'
import { call, bridge, hasBridge } from '@/lib/ipc'
import { log } from '@/lib/logger'
import type { SearchGroup, SearchItem } from '@/types/api'
import '@/styles/search.css'

const props = defineProps<{ show: boolean }>()
const emit = defineEmits<{ 'update:show': [boolean] }>()
const router = useRouter()

const keyword = ref('')
const loading = ref(false)
const groups = ref<SearchGroup[]>([])
const total = ref(0)
const activeIndex = ref(0)
const inputRef = ref<{ focus?: () => void } | null>(null)
let timer: ReturnType<typeof setTimeout> | null = null
let lastQuery = ''

/**
 * 命令面板：不带关键词时给出动作与跳转，带关键词时先匹配命令再做全文搜索。
 * 命令只做「跳转 / 打开某处」，真正的写操作仍在各页面里，避免在这里出现半成品的表单。
 */
const COMMANDS = [
  { id: 'go-home', title: '跳到仪表盘', meta: '首页卡片与今日概览', target: '/' },
  { id: 'go-projects', title: '跳到项目看板', meta: '四列看板 · 拖拽换状态', target: '/projects' },
  { id: 'go-projects-list', title: '跳到项目列表', meta: '项目卡片与详情面板', target: '/projects?tab=projects' },
  { id: 'new-project', title: '新建项目', meta: '打开项目页并弹出新建表单', target: '/projects?new=1' },
  { id: 'go-todo', title: '跳到待办', meta: '今日 / 逾期 / 已完结', target: '/todo' },
  { id: 'go-schedule', title: '跳到日程', meta: '周视图与日程列表', target: '/schedule' },
  { id: 'go-pomodoro', title: '跳到番茄钟', meta: '专注计时与统计', target: '/pomodoro' },
  { id: 'go-reports', title: '打开报告', meta: '日报 / 周报 / 月报', target: '/reports' },
  { id: 'go-notice', title: '打开通知中心', meta: '事件通知与派生提醒', target: '/notice' },
  { id: 'go-settings', title: '打开设置', meta: '外观 / 模块 / 数据', target: '/settings' }
]

const cmdHits = computed(() => {
  const q = keyword.value.trim().toLowerCase()
  if (!q) return COMMANDS
  return COMMANDS.filter((c) => (c.title + c.meta).toLowerCase().includes(q))
})

/** 展平后的键盘导航列表，保持与分组渲染顺序一致（命令组在最前） */
const flat = computed(() => [
  ...cmdHits.value.map((c) => ({ id: c.id, title: c.title, meta: c.meta, target: c.target, module: 'cmd' })),
  ...groups.value.flatMap((g) => g.items.map((it) => ({ ...it, module: g.module })))
])

/**
 * 把文本按当前关键词切成「命中 / 未命中」片段，用于高亮。
 * 用 indexOf 循环而不是正则：关键词可能含 . * ( ) 等字符，构造 RegExp 会误伤或抛错。
 */
function segs(text: string): { text: string; hit: boolean }[] {
  const q = keyword.value.trim()
  if (!q || !text) return [{ text, hit: false }]
  const low = text.toLowerCase()
  const ql = q.toLowerCase()
  const out: { text: string; hit: boolean }[] = []
  let i = 0
  while (i < text.length) {
    const at = low.indexOf(ql, i)
    if (at < 0) { out.push({ text: text.slice(i), hit: false }); break }
    if (at > i) out.push({ text: text.slice(i, at), hit: false })
    out.push({ text: text.slice(at, at + q.length), hit: true })
    i = at + q.length
  }
  return out.length ? out : [{ text, hit: false }]
}

function activeOf(moduleName: string, id: string): boolean {
  const item = flat.value[activeIndex.value]
  return !!item && item.module === moduleName && item.id === id
}

function isActiveCmd(id: string): boolean {
  return activeOf('cmd', id)
}

watch(() => props.show, (v) => {
  if (!v) {
    if (timer) { clearTimeout(timer); timer = null }
    return
  }
  keyword.value = ''
  groups.value = []
  total.value = 0
  activeIndex.value = 0
  lastQuery = ''
  void nextTick(() => inputRef.value?.focus?.())
})

watch(keyword, () => {
  if (timer) clearTimeout(timer)
  const q = keyword.value.trim()
  if (!q) { groups.value = []; total.value = 0; return }
  // 250ms 防抖：连续输入只在停顿后发起一次 IPC
  timer = setTimeout(() => { void run(q) }, 250)
})

async function run(q: string) {
  if (!hasBridge()) return
  if (q === lastQuery) return
  lastQuery = q
  loading.value = true
  try {
    const r = await call(() => bridge().search.query({ keyword: q }), { keyword: q, total: 0, groups: [] as SearchGroup[] })
    // 输入已变化时丢弃旧结果，避免竞态导致列表跳动
    if (q !== keyword.value.trim()) return
    groups.value = r.groups
    total.value = r.total
    activeIndex.value = 0
  } catch (e) {
    log.exception('search.query', e)
    groups.value = []
    total.value = 0
  } finally {
    loading.value = false
  }
}

function move(step: number) {
  if (!flat.value.length) return
  activeIndex.value = (activeIndex.value + step + flat.value.length) % flat.value.length
  void nextTick(() => {
    const el = document.querySelector('.search-modal .sr-item-active')
    if (el && typeof (el as HTMLElement).scrollIntoView === 'function') {
      ;(el as HTMLElement).scrollIntoView({ block: 'nearest' })
    }
  })
}

function open(item?: { target: string }) {
  const hit = item || flat.value[activeIndex.value]
  if (!hit) return
  emit('update:show', false)
  void router.push(hit.target)
}

function onKeydown(e: KeyboardEvent) {
  if (e.key === 'ArrowDown') { e.preventDefault(); move(1) }
  else if (e.key === 'ArrowUp') { e.preventDefault(); move(-1) }
  else if (e.key === 'Enter') { e.preventDefault(); open() }
  else if (e.key === 'Escape') { e.preventDefault(); emit('update:show', false) }
}
</script>

<template>
  <n-modal
    :show="props.show"
    preset="card"
    class="search-modal"
    :bordered="false"
    @update:show="(v: boolean) => emit('update:show', v)"
  >
    <div class="sr-head">
      <n-input
        ref="inputRef"
        v-model:value="keyword"
        size="large"
        clearable
        :placeholder="'搜索任务、项目、日程…或输入命令'"
        @keydown="onKeydown"
      />
      <n-tag v-if="total" size="small">{{ total }} 条结果</n-tag>
    </div>

    <n-spin :show="loading">
      <div class="sr-group">
        <div class="sr-group-label">
          命令
          <span class="sr-group-count">{{ cmdHits.length }}</span>
        </div>
        <div
          v-for="c in cmdHits"
          :key="c.id"
          role="button"
          tabindex="0"
          class="sr-item"
          :class="{ 'sr-item-active': isActiveCmd(c.id) }"
          :style="isActiveCmd(c.id) ? { background: 'var(--primary-softer)' } : undefined"
          @click="open(c)"
          @keydown.enter.prevent="open(c)"
        >
          <span class="sr-item-main">
            <strong><span v-for="(s, i) in segs(c.title)" :key="i" :class="{ 'sr-hit': s.hit }">{{ s.text }}</span></strong>
            <small><span v-for="(s, i) in segs(c.meta)" :key="i" :class="{ 'sr-hit': s.hit }">{{ s.text }}</span></small>
          </span>
          <span class="sr-item-open">执行</span>
        </div>
      </div>
      <div v-if="!keyword.trim()" class="sr-hint">
        输入关键词可继续搜任务、项目、日程、邮件、文章与城市。
      </div>
      <n-empty v-else-if="!loading && !cmdHits.length && !flat.length" description="没有匹配结果" />
      <div v-else-if="flat.length > cmdHits.length" class="sr-groups">
        <div v-for="g in groups" :key="g.module" class="sr-group">
          <div class="sr-group-label">
            {{ g.label }}
            <span class="sr-group-count">{{ g.items.length }}</span>
          </div>
          <div
            v-for="it in g.items"
            :key="g.module + it.id"
            role="button"
            tabindex="0"
            class="sr-item"
            :class="{ 'sr-item-active': activeOf(g.module, it.id) }"
            :style="activeOf(g.module, it.id) ? { background: 'var(--primary-softer)' } : undefined"
            @click="open(it)"
            @keydown.enter.prevent="open(it)"
          >
            <span class="sr-item-main">
              <strong><span v-for="(s, i) in segs(it.title)" :key="i" :class="{ 'sr-hit': s.hit }">{{ s.text }}</span></strong>
              <small><span v-for="(s, i) in segs(it.meta)" :key="i" :class="{ 'sr-hit': s.hit }">{{ s.text }}</span></small>
              <small v-if="it.snippet" class="sr-snippet"><span v-for="(s, i) in segs(it.snippet)" :key="i" :class="{ 'sr-hit': s.hit }">{{ s.text }}</span></small>
            </span>
            <span class="sr-item-open">打开</span>
          </div>
        </div>
      </div>
    </n-spin>

    <template #footer>
      <div class="sr-foot">↑↓ 选择 · Enter 打开 · Esc 关闭 · Ctrl K 随时唤起</div>
    </template>
  </n-modal>
</template>
