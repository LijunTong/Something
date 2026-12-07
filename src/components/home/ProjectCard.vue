<script setup lang="ts">
import { useHomeCardRefresh } from '@/composables/useHomeRefresh'
import HomeCardMenu from '@/components/home/HomeCardMenu.vue'
import ProgressSegments from '@/components/ProgressSegments.vue'
import HomeCardTitle from '@/components/home/HomeCardTitle.vue'
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useRouter } from 'vue-router'
import { NEmpty, NModal, NForm, NFormItem, NInput, NSpin, useMessage } from 'naive-ui'
import { bridge, call, hasBridge } from '@/lib/ipc'
import { log } from '@/lib/logger'
import { useAutoRows } from '@/composables/useAutoRows'
import type { ProjectRow } from '@/types/api'

const router = useRouter()
const message = useMessage()
const rows = ref<ProjectRow[]>([])
const loading = ref(false)

const root = ref<HTMLElement | null>(null)

/** 已归档的不参与首页展示；按「未完成 → 进度高的优先」排 */
const ongoing = computed(() =>
  rows.value
    .filter((p) => p.status !== '已完成')
    .slice()
    .sort((a, b) => b.progress - a.progress)
)
const visibleRows = useAutoRows(root, { rowPx: 52, chromePx: 54, fallback: 3 })
const list = computed(() => ongoing.value.slice(0, visibleRows.value))

async function load() {
  if (!hasBridge()) return
  loading.value = true
  try {
    const r = await call(() => bridge().project.list({}), { items: [] } as { items: ProjectRow[] })
    rows.value = r.items
  } catch (e) {
    log.exception('home.project', e)
  } finally {
    loading.value = false
  }
}

/* ---------- 新建项目：入口在卡片菜单，弹窗就地填，不跳项目页 ---------- */
const showCreate = ref(false)
const saving = ref(false)
const form = ref({ name: '', description: '' })

function openCreate() {
  form.value = { name: '', description: '' }
  showCreate.value = true
}

async function submit() {
  const name = form.value.name.trim()
  if (!name) {
    message.warning('项目名不能为空')
    return
  }
  saving.value = true
  try {
    await call(() => bridge().project.create({ name, description: form.value.description.trim() }))
    message.success('项目已创建')
    showCreate.value = false
    await load()
  } catch (e) {
    log.exception('home.project.create', e)
    message.error('创建失败：' + ((e as Error).message || '未知错误'))
  } finally {
    saving.value = false
  }
}

function onMenu(key: string) {
  if (key === 'create') openCreate()
}

let off: (() => void) | null = null
onMounted(() => {
  void load()
  if (!hasBridge()) return
  off = bridge().onDataChanged((p) => {
    if (p.domain === 'project') void load()
  })
})
onBeforeUnmount(() => {
  if (off) {
    off()
    off = null
  }
})
const refreshTick = useHomeCardRefresh('project')
watch(refreshTick, () => {
  void load()
})
</script>

<template>
  <section ref="root" class="sec hc-card-project">
    <header class="sec-h">
      <HomeCardTitle icon="#i-project" label="项目" :count="ongoing.length" route="/projects" />
      <div class="sec-actions">
        <HomeCardMenu module="project" :actions="[{ label: '新建项目', key: 'create' }]" @action="onMenu" />
      </div>
    </header>

    <n-spin :show="loading">
      <n-empty :show-icon="false" v-if="!list.length" size="small" description="还没有项目，点右上角新建" />
      <div v-else class="b-proj">
        <div
          v-for="p in list"
          :key="p.id"
          class="hc-row-link"
          role="button"
          tabindex="0"
          @click="router.push({ path: '/projects', query: { project: p.id } })"
          @keydown.enter="router.push({ path: '/projects', query: { project: p.id } })"
        >
          <div class="row">
            <h3>{{ p.name }}</h3>
            <span class="pct">{{ p.progress }}%</span>
          </div>
          <ProgressSegments :done="p.doneCount" :total="p.taskCount - p.canceledCount" :color="p.color" />
          <p>{{ p.doneCount }}/{{ p.taskCount - p.canceledCount }} 已完成 · {{ p.doingCount }} 个进行中</p>
        </div>
      </div>
    </n-spin>

    <div class="b-foot">
      <span>本周完成 <b>{{ list.reduce((s, p) => s + p.doneCount, 0) }}</b> 个任务</span>
      <span>{{ ongoing.length }} 个进行中</span>
    </div>

    <n-modal v-model:show="showCreate" preset="dialog" title="新建项目" positive-text="创建" negative-text="取消" :loading="saving" @positive-click="submit">
      <n-form label-placement="top">
        <n-form-item label="项目名">
          <n-input v-model:value="form.name" placeholder="例如：桌面端 v2 收尾" />
        </n-form-item>
        <n-form-item label="说明（可选）">
          <n-input v-model:value="form.description" type="textarea" :autosize="{ minRows: 2, maxRows: 4 }" placeholder="一句话描述这个项目要交付什么" />
        </n-form-item>
      </n-form>
    </n-modal>
  </section>
</template>


