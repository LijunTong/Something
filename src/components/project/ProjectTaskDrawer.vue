<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import {
  NButton, NDrawer, NDrawerContent, NForm, NFormItem, NInput, NInputNumber, NSelect, NDatePicker, useMessage
} from 'naive-ui'
import type { ProjectTagRow, ProjectTaskRow } from '@/types/api'

/** 项目任务的编辑抽屉：新建与编辑共用，字段与 project.createTask/updateTask 对齐 */
const props = defineProps<{
  show: boolean
  task: ProjectTaskRow | null
  projectId: string
  /** 新建任务时默认带出的截止时间（通常取项目目标日期当天 23:59） */
  defaultDueAt?: number | null
  tags: ProjectTagRow[]
  /** 父组件负责真正建标签，返回新标签 id 以便在这里直接选中 */
  createTag?: (name: string) => Promise<string>
}>()
const emit = defineEmits<{
  (e: 'update:show', v: boolean): void
  (e: 'save', payload: Record<string, unknown>, editing: ProjectTaskRow | null): void
}>()
const message = useMessage()

const TASK_STATUS = ['待办', '进行中', '已阻塞', '已完成', '已取消']
const PRIORITY = ['高', '中', '低', '无']

const form = ref({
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
const newTag = ref('')

async function addTag() {
  const name = newTag.value.trim()
  if (!name || !props.createTag) return
  const id = await props.createTag(name)
  if (id) form.value.tagIds = [...form.value.tagIds, id]
  newTag.value = ''
}

const editing = computed(() => props.task)

watch(
  () => props.show,
  (v) => {
    if (!v) return
    const t = props.task
    form.value = {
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

function submit() {
  const title = form.value.title.trim()
  if (!title) {
    message.warning('任务标题不能为空')
    return
  }
  const payload: Record<string, unknown> = {
    projectId: props.projectId,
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
  <n-drawer :show="show" :width="420" @update:show="(v: boolean) => emit('update:show', v)">
    <n-drawer-content :title="editing ? '编辑项目任务' : '新建项目任务'" closable>
      <n-form label-placement="top" size="small">
        <n-form-item label="标题">
          <n-input v-model:value="form.title" placeholder="要做什么" />
        </n-form-item>
        <n-form-item label="备注">
          <n-input v-model:value="form.notes" type="textarea" :autosize="{ minRows: 2, maxRows: 5 }" placeholder="背景、验收标准等" />
        </n-form-item>
        <n-form-item label="状态">
          <n-select v-model:value="form.status" :options="TASK_STATUS.map((s) => ({ label: s, value: s }))" />
        </n-form-item>
        <n-form-item label="优先级">
          <n-select v-model:value="form.priority" :options="PRIORITY.map((s) => ({ label: s, value: s }))" />
        </n-form-item>
        <n-form-item v-if="form.status === '已阻塞'" label="阻塞原因">
          <n-input v-model:value="form.blockedReason" placeholder="卡在什么地方" />
        </n-form-item>
        <n-form-item label="截止时间">
          <n-date-picker v-model:value="form.dueAt" type="datetime" clearable placeholder="不设截止" />
        </n-form-item>
        <n-form-item label="标签">
          <n-select
            v-model:value="form.tagIds"
            :options="tagOptions"
            multiple
            filterable
            clearable
            placeholder="选择已有标签，或在下面新建"
          />
          <div class="proj-tag-new">
            <n-input v-model:value="newTag" size="small" placeholder="新标签名" @keydown.enter="addTag" />
            <n-button size="small" @click="addTag">新建标签</n-button>
          </div>
        </n-form-item>
        <n-form-item label="提前提醒（分钟）">
          <n-input-number v-model:value="form.remindBefore" :min="0" :step="5" class="proj-drawer-num" />
        </n-form-item>
        <n-form-item label="预计工时（分钟）">
          <n-input-number v-model:value="form.estimateMin" :min="0" :step="15" placeholder="可不填" class="proj-drawer-num" />
        </n-form-item>
      </n-form>

      <template #footer>
        <div class="proj-drawer-foot">
          <n-button size="small" @click="emit('update:show', false)">取消</n-button>
          <n-button size="small" type="primary" @click="submit">{{ editing ? '保存' : '创建' }}</n-button>
        </div>
      </template>
    </n-drawer-content>
  </n-drawer>
</template>
