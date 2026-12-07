<script setup lang="ts">
// 报告页：日报 / 周报 / 月报。
// 自动汇总由主进程按库里的实际记录生成（完成的任务、专注时长、逾期项），
// 人工补充单独存一列，重新汇总不会冲掉；导出时两者拼成一份 Markdown 落到数据目录 exports/。
import { computed, onMounted, ref, watch } from 'vue'
import {
  NButton, NCard, NEmpty, NH2, NH3, NInput, NModal, NTag, NText, useMessage
} from 'naive-ui'
import PageHead from '@/components/PageHead.vue'
import EmptyArt from '@/components/EmptyArt.vue'
import AppTabs from '@/components/ui/AppTabs.vue'
import type { TabItem } from '@/components/ui/types'
import { call, hasBridge } from '@/lib/ipc'
import { useRefreshOnActivate } from '@/composables/usePageCache'
import { log } from '@/lib/logger'
import type { ReportRow } from '@/types/api'
import '@/styles/reports.css'

type Kind = 'daily' | 'weekly' | 'monthly'

const message = useMessage()
const KIND_LABEL: Record<Kind, string> = { daily: '日报', weekly: '周报', monthly: '月报' }

const kind = ref<Kind>('daily')
const KIND_TABS: TabItem[] = [
  { key: 'daily', label: '日报' },
  { key: 'weekly', label: '周报' },
  { key: 'monthly', label: '月报' }
]
const kindTab = computed({
  get: () => kind.value,
  set: (v: string) => { kind.value = v === 'weekly' ? 'weekly' : v === 'monthly' ? 'monthly' : 'daily' }
})
const current = ref<ReportRow | null>(null)
const history = ref<ReportRow[]>([])
const manual = ref('')
const busy = ref('')
const exporting = ref('')
/** 导出成功后弹窗展示的文件信息：文件名 + 路径 + 目录，供「打开目录 / 打开文档」直接用 */
const exported = ref<{ name: string; path: string; dir: string } | null>(null)
const exportOpen = ref(false)

const autoText = computed(() => current.value?.autoMarkdown || '')

/**
 * 自动汇总是 Markdown。这里不引 markdown 库，只把标题 / 列表 / 段落拆成块，
 * 用 Naive UI 的排版组件渲染——字号与行高仍由主题控制，页面只负责布局。
 */
type Block = { type: 'h1' | 'h2' | 'h3' | 'li' | 'p'; text: string }

function toBlocks(text: string): Block[] {
  const out: Block[] = []
  for (const raw of text.split('\n')) {
    const line = raw.trimEnd()
    if (!line) continue
    if (line.startsWith('### ')) out.push({ type: 'h3', text: line.slice(4) })
    else if (line.startsWith('## ')) out.push({ type: 'h2', text: line.slice(3) })
    else if (line.startsWith('# ')) out.push({ type: 'h1', text: line.slice(2) })
    else if (line.startsWith('- ')) out.push({ type: 'li', text: line.slice(2) })
    else if (line.startsWith('  - ')) out.push({ type: 'li', text: line.slice(4) })
    else out.push({ type: 'p', text: line })
  }
  return out
}

const blocks = computed<Block[]>(() => toBlocks(autoText.value))

/**
 * 左侧预览 = 自动汇总 + 人工补充。
 * 直接取输入框里的草稿（不是已保存值），所以边写边看、保存后也立刻在同一处显示；
 * 自动汇总重新生成时它跟着换，但补充内容仍保留在右侧输入框里。
 * 补充内容按纯文本原样呈现（一个 pre-wrap 段落），换行与空行跟右侧输入框完全一致。
 */
const previewBlocks = computed<Block[]>(() => {
  const draft = manual.value.trim()
  if (!draft) return blocks.value
  return [...blocks.value, { type: 'h2', text: '补充' }, { type: 'p', text: draft }]
})
const periodText = computed(() => {
  const row = current.value
  if (!row) return ''
  return row.kind === 'monthly' ? row.periodStart.slice(0, 7) : row.periodStart
})

async function loadHistory() {
  const res = await call(() => window.api.report.list({ kind: kind.value, limit: 30 }), { items: [] as ReportRow[] })
  history.value = res.items || []
}

async function openReport(id: string) {
  const row = await call(() => window.api.report.get({ id }), null as ReportRow | null)
  if (!row) return
  current.value = row
  manual.value = row.manualText || ''
}

/** 生成 / 重新汇总：同类型同周期复用同一条，人工补充保留 */
async function generate() {
  if (!hasBridge()) {
    message.warning('浏览器预览没有主进程，报告需要桌面端运行')
    return
  }
  busy.value = 'generate'
  try {
    const row = await call(() => window.api.report.generate({ kind: kind.value }), null as ReportRow | null)
    if (!row) {
      message.error('生成失败')
      return
    }
    current.value = row
    manual.value = row.manualText || ''
    await loadHistory()
    message.success(`${KIND_LABEL[kind.value]}已更新`)
  } catch (err) {
    log.exception('report.generate', err)
    message.error('生成失败：' + String(err))
  } finally {
    busy.value = ''
  }
}

async function saveManual() {
  const row = current.value
  if (!row) return
  busy.value = 'save'
  try {
    const next = await call(
      () => window.api.report.update({ id: row.id, manualText: manual.value }),
      row
    )
    current.value = next
    await loadHistory()
    message.success('补充已保存')
  } catch (err) {
    log.exception('report.save', err)
    message.error('保存失败：' + String(err))
  } finally {
    busy.value = ''
  }
}

async function exportMarkdown() {
  const row = current.value
  if (!row) return
  exporting.value = 'md'
  try {
    const res = await call(() => window.api.report.export({ id: row.id }), null)
    if (!res) {
      message.error('导出失败')
      return
    }
    const sep = Math.max(res.path.lastIndexOf('/'), res.path.lastIndexOf('\\'))
    const dir = res.dir || res.path.slice(0, sep)
    const name = res.name || res.path.slice(sep + 1)
    exported.value = { name, path: res.path, dir }
    exportOpen.value = true
    const withFinal = await call(() => window.api.report.get({ id: row.id }), row)
    current.value = withFinal
  } catch (err) {
    log.exception('report.export', err)
    message.error('导出失败：' + String(err))
  } finally {
    exporting.value = ''
  }
}

async function openTarget(path: string, label: string) {
  const ok = await call(() => window.api.system.openPath({ path }), false)
  if (!ok) {
    message.warning(`没能打开${label}，可以到导出目录手动查看`)
  }
}

async function copyMarkdown() {
  const row = current.value
  if (!row) return
  const parts = [row.autoMarkdown || '']
  if (manual.value.trim()) {
    parts.push('## 补充\n\n' + manual.value.trim() + '\n')
  }
  try {
    await navigator.clipboard.writeText(parts.join(''))
    message.success('Markdown 已复制')
  } catch (err) {
    log.exception('report.copy', err)
    message.error('复制失败，可手动选择正文复制')
  }
}

watch(kind, async () => {
  current.value = null
  manual.value = ''
  await loadHistory()
  const latest = history.value[0]
  if (latest) await openReport(latest.id)
})
// 缓存回来时只重拉历史列表，当前选中的报告保持不动
useRefreshOnActivate(() => loadHistory())

onMounted(async () => {
  await loadHistory()
  const latest = history.value[0]
  if (latest) await openReport(latest.id)
})
</script>

<template>
  <PageHead back large>
    <template #crumb><RouterLink to="/">首页</RouterLink><span class="sl">/</span><span>{{ $route.meta.title }}</span></template>
    <template #subtitle>按时间周期把完成情况、专注与逾期项汇总成一份可交付的记录</template>
    <template #actions>
      <n-button size="medium" :loading="busy === 'generate'" @click="generate">
        {{ current ? '重新汇总' : '生成' + KIND_LABEL[kind] }}
      </n-button>
      <n-button size="medium" :disabled="!current" :loading="exporting === 'md'" @click="exportMarkdown">
        导出 Markdown
      </n-button>
    </template>

    <div class="rp-toolbar ui-toolbar">
      <AppTabs v-model="kindTab" variant="line" :items="KIND_TABS" aria-label="报告类型" />
      <n-text v-if="current" depth="3" class="rp-period">{{ periodText }}</n-text>
      <div class="rp-toolbar-right">
        <n-button size="small" :disabled="!current" @click="copyMarkdown">复制</n-button>
      </div>
    </div>

    <div v-if="!current" class="rp-empty">
      <n-empty :description="`还没有${KIND_LABEL[kind]}，点右上角生成一份。先在待办、项目与番茄钟里积累数据，日报会自动汇总。`"><template #icon><EmptyArt kind="report" /></template></n-empty>
    </div>

    <div v-else class="rp-split">
      <section class="rp-main">
        <div class="rp-pane-head">
          <span>自动汇总</span>
          <n-tag size="small" :bordered="false" round>{{ periodText }}</n-tag>
        </div>
        <div class="rp-doc">
          <template v-for="(b, i) in previewBlocks" :key="i">
            <n-h2 v-if="b.type === 'h1'" class="rp-h1">{{ b.text }}</n-h2>
            <n-h3 v-else-if="b.type === 'h2'" class="rp-sub">{{ b.text }}</n-h3>
            <strong v-else-if="b.type === 'h3'">{{ b.text }}</strong>
            <div v-else-if="b.type === 'li'" class="rp-li">
              <span class="rp-dot" />
              <n-text>{{ b.text }}</n-text>
            </div>
            <n-text v-else depth="2" class="rp-line">{{ b.text }}</n-text>
          </template>
        </div>
      </section>

      <aside class="rp-side">
        <section class="rp-manual">
          <div class="rp-pane-head">
            <span>人工补充</span>
            <n-button size="tiny" :loading="busy === 'save'" @click="saveManual">保存</n-button>
          </div>
          <n-input
            v-model:value="manual"
            type="textarea"
            placeholder="写点自动汇总看不到的东西：卡点、决策、下周打算…（重新汇总不会覆盖这里）"
            :rows="10"
          />
        </section>

        <section v-if="history.length" class="rp-history-block">
          <div class="rp-pane-head"><span>历史报告</span><span class="rp-hint">{{ history.length }} 份</span></div>
          <div class="rp-history">
            <n-button
              v-for="row in history"
              :key="row.id"
              size="tiny"
              secondary
              :type="current && current.id === row.id ? 'primary' : 'default'"
              @click="openReport(row.id)"
            >
              {{ row.kind === 'monthly' ? row.periodStart.slice(0, 7) : row.periodStart }}
            </n-button>
          </div>
        </section>
      </aside>
    </div>

    <n-modal
      v-model:show="exportOpen"
      preset="card"
      title="导出成功"
      class="rp-export-modal"
      :bordered="false"
      :style="{ width: '420px' }"
    >
      <div class="rp-export">
        <n-text type="primary" class="rp-export-icon">
          <svg aria-hidden="true"><use href="#i-file-md" /></svg>
        </n-text>
        <div class="rp-export-meta">
          <strong class="rp-export-name">{{ exported?.name }}</strong>
          <n-text depth="3" class="rp-export-path">{{ exported?.path }}</n-text>
        </div>
      </div>
      <template #footer>
        <div class="rp-export-actions">
          <n-button @click="exported && openTarget(exported.dir, '导出目录')">打开导出目录</n-button>
          <n-button type="primary" @click="exported && openTarget(exported.path, '文档')">打开文档</n-button>
        </div>
      </template>
    </n-modal>
  </PageHead>
</template>


