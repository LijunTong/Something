<script setup lang="ts">
import { useHomeCardRefresh } from '@/composables/useHomeRefresh'
import HomeCardMenu from '@/components/home/HomeCardMenu.vue'
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useRouter } from 'vue-router'
import { NCard, NButton, NEmpty, NModal, NForm, NFormItem, NInput, NProgress, NSpin, useMessage } from 'naive-ui'
import { bridge, call, hasBridge } from '@/lib/ipc'
import { log } from '@/lib/logger'
import type { ProjectRow } from '@/types/api'

const router = useRouter()
const message = useMessage()
const rows = ref<ProjectRow[]>([])
const loading = ref(false)

/** 已归档的不参与首页展示；按「未完成 → 进度高的优先」排，最多显示 3 条 */
const ongoing = computed(() =>
  rows.value
    .filter((p) => p.status !== '已完成')
    .slice()
    .sort((a, b) => b.progress - a.progress)
)
const list = computed(() => ongoing.value.slice(0, 3))
const focus = computed(() => 0)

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
  <n-card size="small" class="hc-card hc-card-project">
    <template #header>
      <div class="hc-head">
        <n-button text size="small" @click="router.push('/projects')">项目进度</n-button>
        <span class="hc-status">
          <i class="hc-dot" :class="ongoing.length ? 'is-info' : 'is-ok'" />
          {{ ongoing.length ? '在建 ' + ongoing.length + ' 个' : '暂无在建项目' }}
        </span>
      </div>
    </template>
    <template #header-extra>
      <div class="hc-head-actions">
        <HomeCardMenu module="project" :actions="[{ label: '新建项目', key: 'create' }]" @action="onMenu" />
      </div>
    </template>

    <n-spin :show="loading">
      <n-empty :show-icon="false" v-if="!list.length" size="small" description="还没有项目，点右上角新建" />
      <div
        v-for="p in list"
        :key="p.id"
        class="hc-project-row hc-row-link"
        role="button"
        tabindex="0"
        @click="router.push({ path: '/projects', query: { project: p.id } })"
        @keydown.enter="router.push({ path: '/projects', query: { project: p.id } })"
      >
        <div class="hc-project-line">
          <span class="hc-project-name">{{ p.name }}</span>
          <span class="hc-project-pct">{{ p.progress }}%</span>
        </div>
        <n-progress
          type="line"
          :percentage="p.progress"
          :show-indicator="false"
          :height="5"
          :color="p.color || undefined"
        />
        <small class="hc-muted">{{ p.doneCount }}/{{ p.taskCount - p.canceledCount }} 已完成 · {{ p.doingCount }} 个进行中</small>
      </div>
    </n-spin>

    <template #footer>
      <span class="hc-muted">
        共 {{ rows.length }} 个项目 · 在建 {{ ongoing.length }} 个
        <template v-if="focus"> · 本周专注 {{ focus }} 分钟</template>
      </span>
    </template>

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
  </n-card>
</template>

