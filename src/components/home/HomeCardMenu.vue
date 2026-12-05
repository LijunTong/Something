<script setup lang="ts">
import { computed } from 'vue'
import { useRouter } from 'vue-router'
import { NDropdown, NButton, NTag, NTooltip, useMessage } from 'naive-ui'
import { useHomeCards, CARD_META, type CardKey } from '@/composables/useHomeCards'
import { triggerHomeRefresh } from '@/composables/useHomeRefresh'
import { useWidgets } from '@/composables/useWidgets'
import { useWidgetContext } from '@/lib/widgetContext'

// actions：卡片自己的操作项（新增待办、新增单号、时长设置……），点击后在卡片所在页弹窗完成，不跳模块页
const props = defineProps<{ module: CardKey; actions?: Array<{ label: string; key: string }> }>()
const emit = defineEmits<{ (e: 'action', key: string): void }>()
const { setVisible } = useHomeCards()
const widgets = useWidgets()
const message = useMessage()
const router = useRouter()

const MODULE_ROUTE: Record<CardKey, string> = {
  weather: '/weather',
  schedule: '/schedule',
  todo: '/todo',
  project: '/projects',
  pomodoro: '/pomodoro',
  feed: '/feed',
  mail: '/mail',
  notice: '/notice'
}

function openModule() {
  void router.push(MODULE_ROUTE[props.module])
}

// 挂件窗口里这张卡已经在桌面上了，钉/藏都没有意义；
// 窗口级操作（置顶/锁定/改尺寸/收回）也收进这个菜单，挂件窗口不再单独挂钩右键菜单
const wctx = useWidgetContext()
const isWidget = computed(() => wctx !== null)
const pinned = computed(() => widgets.isPinned(props.module))

const options = computed(() => {
  const items: any[] = []
  if (props.actions && props.actions.length) {
    items.push(...props.actions)
    items.push({ type: 'divider', key: 'd-card-actions' })
  }
  items.push({ label: '刷新', key: 'refresh' })
  if (wctx) {
    // 挂件窗口只有 340px 高，窗口级操作平铺会撑出滚动条；
    // 把三项窗口开关收进「窗口」子菜单，一级菜单压到 6 行以内。
    items.push({ type: 'divider', key: 'd-win' })
    items.push({
      label: '窗口',
      key: 'win',
      children: [
        { label: wctx.alwaysOnTop ? '取消总在最前' : '总在最前', key: 'top' },
        { label: wctx.locked ? '解锁位置与大小' : '锁定位置与大小', key: 'lock' },
        { label: '恢复默认大小', key: 'size' }
      ]
    })
    items.push({ type: 'divider', key: 'd-open' })
    items.push({ label: '在仪表盘打开', key: 'open' })
    items.push({ type: 'divider', key: 'd-close' })
    items.push({ label: '收回桌面卡片', key: 'close' })
    return items
  }
  items.push({
    label: pinned.value ? '收回桌面卡片' : '钉到桌面',
    key: pinned.value ? 'unpin' : 'pin'
  })
  items.push({ label: '隐藏此卡片', key: 'hide' })
  return items
})

function handle(key: string) {
  // 只重载本卡：走单卡令牌，不牵动其他卡片，也不改首页「数据更新于」时间
  if (key === 'refresh') { triggerHomeRefresh(props.module); return }
  if (wctx) {
    if (key === 'top') { wctx.toggleAlwaysOnTop(); return }
    if (key === 'lock') { wctx.toggleLock(); return }
    if (key === 'size') { wctx.resetSize(); return }
    if (key === 'open') { wctx.openCardInApp(props.module); return }
    if (key === 'close') { wctx.close(); return }
  }
  if (key === 'pin') {
    // create 返回的是对象（永远 truthy）：必须按 created/reason 判断，否则「已经在桌面」也会被报成成功
    void widgets.pin(props.module).then((res) => {
      const label = CARD_META[props.module].label
      if (!res) { message.error('钉到桌面失败：没有拿到主进程响应'); return }
      if (res.reason === 'exists' || widgets.isPinned(props.module)) {
        message.info(label + '已经在桌面上了')
        return
      }
      if (res.created) message.success(label + '已钉到桌面：可以直接拖动它，右键可置顶或收回')
      else message.error('钉到桌面失败：' + res.reason)
    })
    return
  }
  if (key === 'unpin') {
    void widgets.unpin(props.module).then((ok) => {
      if (ok) message.info('已收回「' + CARD_META[props.module].label + '」桌面卡片')
    })
    return
  }
  if (key === 'hide') {
    void setVisible(props.module, false).then(() => {
      message.info('已隐藏「' + CARD_META[props.module].label + '」卡片，可在「卡片设置」里恢复')
    })
    return
  }
  emit('action', key)
}
</script>

<template>
  <!-- 首页与挂件窗口共用同一个入口：挂件里不显示「桌面」标记（它本来就在桌面上），
       菜单项换成窗口级操作 + 收回 -->
  <span class="hc-menu-wrap" @click.stop>
    <n-button v-if="!isWidget" text size="tiny" class="hc-more" @click.stop="openModule">更多 →</n-button>
    <!-- 已钉到桌面：常驻标记，点一下收回 -->
    <n-tooltip v-if="pinned && !isWidget" trigger="hover">
      <template #trigger>
        <n-tag class="hc-pin-tag" size="tiny" type="success" :bordered="false" @click="handle('unpin')">桌面</n-tag>
      </template>
      这张卡已在桌面常驻，点击收回
    </n-tooltip>
    <n-dropdown
      trigger="click"
      placement="bottom-end"
      :options="options"
      @select="handle"
    >
      <n-button size="tiny" quaternary circle :title="'卡片设置：' + CARD_META[module].label" aria-label="卡片菜单">
        <template #icon>
          <svg viewBox="0 0 24 24"><use href="#i-more" /></svg>
        </template>
      </n-button>
    </n-dropdown>
  </span>
</template>

