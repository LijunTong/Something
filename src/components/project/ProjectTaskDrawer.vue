<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import {
  NButton, NDrawer, NDrawerContent, NForm, NFormItem, NInput, NInputNumber, NSelect, NDatePicker, NModal, NEmpty,
  useMessage, useDialog
} from 'naive-ui'
import type { ProjectTagRow, ProjectTaskRow } from '@/types/api'

/** 项目任务的编辑抽屉：新建与编辑共用，字段与 project.createTask/updateTask 对齐 */
const props = defineProps<{
  show: boolean
  task: ProjectTaskRow | null
  projectId: string
  /** 新建任务时默认带出的截止时间（通常取项目目标日期当天 23:59） */
  defaultDueAt?: number | null
  /** 可切换的项目列表；dueDate 用来在换项目时同步默认截止 */
  projects?: Array<{ id: string; name: string; dueDate?: string | null }>
  /** 从项目明细打开详细新建时锁定项目，只允许查看 */
  projectLocked?: boolean
  tags: ProjectTagRow[]
  /** 父组件负责真正建标签，返回新标签 id 以便在这里直接选中 */
  createTag?: (name: string) => Promise<string>
}>()
const emit = defineEmits<{
  (e: 'update:show', v: boolean): void
  (e: 'save', payload: Record<string, unknown>, editing: ProjectTaskRow | null): void
  (e: 'projectChange', projectId: string): void
  (e: 'renameTag', tag: ProjectTagRow, name: string): void
  (e: 'removeTag', tag: ProjectTagRow): void
}>()
const message = useMessage()
const dialog = useDialog()

const TASK_STATUS = ['待办', '进行中', '已阻塞', '已完成', '已取消']
const PRIORITY = ['高', '中', '低', '无']

const form = ref({
  projectId: '',
  title: '',
  notes: '',
  status: '待办',
  priority: '中',
  dueAt: null as number | null,
  remindBefore: 0,
  estimateMin: null as number | null,
  blockedReason: '',
  tagIds: [] as string[]
})

const tagOptions = computed(() => props.tags.map((t) => ({ label: t.name, value: t.id })))
const projectOptions = computed(() => (props.projects || []).map((p) => ({ label: p.name, value: p.id })))

/** 项目目标日期 → 当天 23:59 的毫秒；新建任务换项目时据此同步截止 */
function dueOfProject(id: string): number | null {
  const p = (props.projects || []).find((x) => x.id === id)
  if (!p || !p.dueDate) return null
  const [y, m, d] = p.dueDate.split('-').map((x) => Number(x))
  if (!y || !m || !d) return null
  return new Date(y, m - 1, d, 23, 59, 0, 0).getTime()
}

/** 抽屉里换项目时通知父组件：新建任务要跟着换成新项目的默认截止 */
function onProjectChange(id: string) {
  form.value.projectId = id
  if (!props.task) form.value.dueAt = dueOfProject(id)
  emit('projectChange', id)
}

/**
 * 标签下拉同时支持「选已有」与「输入新建」：n-select 的 tag 模式把输入值当成字符串回传，
 * 这里把字符串解析成标签 id，不存在的先建再选，保证 form.tagIds 里永远只有 id。
 */
async function onTagValues(values: (string | number)[]) {
  const ids: string[] = []
  for (const v of values) {
    const value = String(v)
    if (props.tags.some((t) => t.id === value)) {
      ids.push(value)
      continue
    }
    const name = value.trim()
    if (!name || !props.createTag) continue
    const id = await props.createTag(name)
    if (id) ids.push(id)
  }
  form.value.tagIds = [...new Set(ids)]
}

/* 标签管理弹窗：新增 / 改名 / 删除，交互和待办的清单管理保持一致 */
const tagManageShow = ref(false)
const newTagName = ref('')
const editingTagId = ref('')
const tagNameDraft = ref('')

async function addManagedTag() {
  const name = newTagName.value.trim()
  if (!name || !props.createTag) return
  const id = await props.createTag(name)
  if (id) newTagName.value = ''
}

function startRenameTag(tag: ProjectTagRow) {
  editingTagId.value = tag.id
  tagNameDraft.value = tag.name
}

function saveTagName(tag: ProjectTagRow) {
  const name = tagNameDraft.value.trim()
  if (!name) {
    message.warning('标签名不能为空')
    return
  }
  emit('renameTag', tag, name)
  editingTagId.value = ''
}

function confirmRemoveTag(tag: ProjectTagRow) {
  dialog.warning({
    title: '删除标签',
    content: '确定删除「' + tag.name + '」？任务上的这个标签会被移除。',
    positiveText: '删除',
    negativeText: '取消',
    onPositiveClick: () => {
      emit('removeTag', tag)
      if (editingTagId.value === tag.id) editingTagId.value = ''
    }
  })
}

const editing = computed(() => props.task)

// 换项目后父组件会重算默认截止；编辑已有任务时不覆盖用户填的值
watch(
  () => props.defaultDueAt,
  (v) => {
    if (!props.task && props.show && v != null) form.value.dueAt = v
  }
)

watch(
  () => props.show,
  (v) => {
    if (!v) return
    const t = props.task
    form.value = {
      projectId: t?.projectId || props.projectId,
      title: t?.title || '',
      notes: t?.notes || '',
      status: t?.status || '待办',
      priority: t?.priority || '中',
      dueAt: t?.dueAt ?? props.defaultDueAt ?? null,
      remindBefore: t?.remindBefore || 0,
      estimateMin: t?.estimateMin ?? null,
      blockedReason: t?.blockedReason || '',
      tagIds: (t?.tags || []).map((x) => x.id)
    }
  }
)

/** 标签被删掉后，已选中的 id 要一起摘掉，避免保存出指向空标签的关联 */
watch(
  () => props.tags,
  (list) => {
    const alive = new Set(list.map((t) => t.id))
    form.value.tagIds = form.value.tagIds.filter((id) => alive.has(id))
  }
)

function submit() {
  const title = form.value.title.trim()
  if (!title) {
    message.warning('任务标题不能为空')
    return
  }
  const payload: Record<string, unknown> = {
    projectId: form.value.projectId || props.projectId,
    title,
    notes: form.value.notes,
    status: form.value.status,
    priority: form.value.priority,
    dueAt: form.value.dueAt,
    remindBefore: form.value.remindBefore || 0,
    estimateMin: form.value.estimateMin,
    blockedReason: form.value.status === '已阻塞' ? form.value.blockedReason : null,
    tagIds: form.value.tagIds
  }
  if (editing.value) payload.id = editing.value.id
  emit('save', payload, editing.value)
}
</script>

<template>
  <n-drawer :show="show" :width="460" @update:show="(v: boolean) => emit('update:show', v)">
    <n-drawer-content :title="editing ? '编辑项目任务' : '新建项目任务'" closable>
      <n-form label-placement="top" size="small">
        <n-form-item label="项目">
          <n-select
            :value="form.projectId"
            :options="projectOptions"
            :disabled="projectLocked"
            placeholder="选择项目"
            @update:value="onProjectChange"
          />
        </n-form-item>
        <n-form-item label="标题">
          <n-input v-model:value="form.title" placeholder="要做什么" />
        </n-form-item>
        <div class="proj-form-row">
          <n-form-item label="状态">
            <n-select v-model:value="form.status" :options="TASK_STATUS.map((s) => ({ label: s, value: s }))" />
          </n-form-item>
          <n-form-item label="优先级">
            <n-select v-model:value="form.priority" :options="PRIORITY.map((s) => ({ label: s, value: s }))" />
          </n-form-item>
        </div>
        <n-form-item v-if="form.status === '已阻塞'" label="阻塞原因">
          <n-input v-model:value="form.blockedReason" placeholder="卡在什么地方" />
        </n-form-item>
        <n-form-item label="截止时间">
          <n-date-picker v-model:value="form.dueAt" type="datetime" clearable placeholder="不设截止" class="proj-full" />
        </n-form-item>
        <n-form-item label="标签">
          <div class="proj-tag-pick">
            <n-select
              class="proj-tag-select"
              :value="form.tagIds"
              :options="tagOptions"
              multiple
              filterable
              tag
              clearable
              placeholder="选择或输入标签，回车新建"
              @update:value="onTagValues"
            />
            <n-button quaternary circle size="small" title="管理标签" @click="tagManageShow = true">
              <svg class="proj-ico" aria-hidden="true"><use href="#i-tag" /></svg>
            </n-button>
          </div>
        </n-form-item>
        <div class="proj-form-row">
          <n-form-item label="提前提醒（分钟）">
            <n-input-number v-model:value="form.remindBefore" :min="0" :step="5" class="proj-drawer-num" />
          </n-form-item>
          <n-form-item label="预计工时（分钟）">
            <n-input-number v-model:value="form.estimateMin" :min="0" :step="15" placeholder="可不填" class="proj-drawer-num" />
          </n-form-item>
        </div>
        <n-form-item label="备注" class="proj-notes-item">
          <n-input
            v-model:value="form.notes"
            type="textarea"
            class="proj-notes-input"
            placeholder="背景、验收标准等"
          />
        </n-form-item>
      </n-form>

      <template #footer>
        <div class="proj-drawer-foot">
          <n-button size="small" @click="emit('update:show', false)">取消</n-button>
          <n-button size="small" type="primary" @click="submit">{{ editing ? '保存' : '创建' }}</n-button>
        </div>
      </template>

      <n-modal v-model:show="tagManageShow" preset="card" title="标签管理" style="width:420px">
        <div class="proj-tagmanage-rows">
          <div v-for="t in tags" :key="t.id" class="proj-tagmanage-row">
            <template v-if="editingTagId === t.id">
              <n-input v-model:value="tagNameDraft" size="small" placeholder="标签名" @keyup.enter="saveTagName(t)" />
              <div class="proj-tagmanage-ops">
                <n-button size="tiny" type="primary" @click="saveTagName(t)">保存</n-button>
                <n-button size="tiny" @click="editingTagId = ''">取消</n-button>
              </div>
            </template>
            <template v-else>
              <span class="proj-tag-dot" :style="{ background: t.color || 'var(--muted-2)' }"></span>
              <span class="proj-tagmanage-name">{{ t.name }}</span>
              <div class="proj-tagmanage-ops">
                <n-button text size="tiny" @click="startRenameTag(t)">改名</n-button>
                <n-button text size="tiny" @click="confirmRemoveTag(t)">删除</n-button>
              </div>
            </template>
          </div>
          <n-empty v-if="!tags.length" size="small" :show-icon="false" description="还没有标签" />
        </div>
        <div class="proj-tagmanage-add">
          <n-input v-model:value="newTagName" size="small" placeholder="新标签名，回车新增" @keyup.enter="addManagedTag" />
          <n-button size="small" type="primary" :disabled="!newTagName.trim()" @click="addManagedTag">新增标签</n-button>
        </div>
      </n-modal>
    </n-drawer-content>
  </n-drawer>
</template>
