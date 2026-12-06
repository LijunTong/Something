<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import PageHead from '@/components/PageHead.vue'
import AppearancePanel from '@/components/settings/AppearancePanel.vue'
import NotifyPanel from '@/components/settings/NotifyPanel.vue'
import WindowPanel from '@/components/settings/WindowPanel.vue'
import NetworkPanel from '@/components/settings/NetworkPanel.vue'
import WidgetPanel from '@/components/settings/WidgetPanel.vue'
import DataPanel from '@/components/settings/DataPanel.vue'
import ShortcutPanel from '@/components/settings/ShortcutPanel.vue'
import AboutPanel from '@/components/settings/AboutPanel.vue'
import McpPanel from '@/components/settings/McpPanel.vue'
import { useSettings } from '@/composables/useSettings'
import '@/styles/settings.css'

/**
 * 设置页只承载「应用级」配置。
 * 模块自身的配置（天气数据源、邮箱账户、订阅源）放在各自页面的右侧抽屉里；
 * 首页卡片显隐在首页「卡片设置」与卡片右上角菜单里。
 */
const PANELS: Record<string, { label: string; comp: unknown }> = {
  appearance: { label: '外观', comp: AppearancePanel },
  notify: { label: '通知', comp: NotifyPanel },
  window: { label: '窗口与挂件', comp: WindowPanel },
  network: { label: '网络与同步', comp: NetworkPanel },
  data: { label: '数据与备份', comp: DataPanel },
  shortcut: { label: '快捷键', comp: ShortcutPanel },
  mcp: { label: 'Agent 接入', comp: McpPanel },
  about: { label: '关于', comp: AboutPanel }
}

/** 旧深链（?panel=weather / mod:todo 等）跳到对应模块页 */
const LEGACY_ROUTES: Record<string, string> = {
  weather: '/weather',
  weatherSource: '/weather',
  mail: '/mail',
  feed: '/feed'
}
const MODULE_ROUTES: Record<string, string> = {
  todo: '/todo',
  schedule: '/schedule',
  pomodoro: '/pomodoro',
  feed: '/feed',
  mail: '/mail',
  notice: '/'
}

const route = useRoute()
const router = useRouter()
const { load, settings } = useSettings()
// 默认落在「外观」：设置页最常改的是主题与侧边栏
const active = ref<string>('appearance')



const currentLabel = computed(() => PANELS[active.value]?.label || '设置')

/** 右栏「当前配置」：只读摘要，帮助用户确认主题/强调色/字号是否已生效。 */
const appearance = computed(() => settings.value?.appearance)
const themeLabel = computed(() => appearance.value?.theme || '跟随系统')
const fontLabel = computed(() => appearance.value?.font || '中')
const accentLabel = computed(() => appearance.value?.accent || '#141414')

function applyQuery() {
  const p = String(route.query.panel || '')
  if (!p) return
  if (p === 'widgets') { active.value = 'window'; return }
  if (PANELS[p]) { active.value = p; return }
  if (LEGACY_ROUTES[p]) { void router.replace(LEGACY_ROUTES[p]); return }
  if (p.startsWith('mod:')) {
    const target = MODULE_ROUTES[p.slice(4)]
    if (target) void router.replace(target)
  }
}

watch(() => route.query.panel, applyQuery)
onMounted(async () => {
  applyQuery()
  await load(true)
})
</script>

<template>
  <PageHead back large>
    <template #crumb><RouterLink to="/">首页</RouterLink><span class="sl">/</span><span>{{ $route.meta.title }}</span></template>
    <template #subtitle>
      {{ currentLabel }} · 配置只保存在本机
    </template>

    <!-- 横向面板切换：n-tabs 在无侧栏页头下标签渲染为空，这里用同等的文本导航（保留全部面板） -->
    <nav class="set-nav" role="tablist" aria-label="设置面板">
      <button
        v-for="(p, key) in PANELS"
        :key="key"
        type="button"
        role="tab"
        :aria-selected="active === key"
        :class="{ on: active === key }"
        @click="active = String(key)"
      >{{ p.label }}</button>
    </nav>

    <div class="set-layout">
      <section class="set-content">
        <AppearancePanel v-if="active === 'appearance'" />
        <NotifyPanel v-else-if="active === 'notify'" />
        <template v-else-if="active === 'window'">
          <WindowPanel />
          <div class="set-merge"><WidgetPanel /></div>
        </template>
        <NetworkPanel v-else-if="active === 'network'" />
        <DataPanel v-else-if="active === 'data'" />
        <ShortcutPanel v-else-if="active === 'shortcut'" />
        <McpPanel v-else-if="active === 'mcp'" />
        <AboutPanel v-else-if="active === 'about'" />
        <n-card v-else size="small" title="未选择面板">
          <span class="set-muted">从左侧选择一个设置面板。</span>
        </n-card>
        <!-- 页脚提示放在内容列里：跟着卡片同宽同左沿，不再自带宽窄（原先是第三条右轨） -->
        <div class="set-footbar">
          <svg viewBox="0 0 24 24"><use href="#i-warn" /></svg>
          <span>本应用不提供账户体系与云同步，所有数据仅保存在本机。请定期备份，卸载或清除浏览器数据可能导致数据丢失。</span>
        </div>
      </section>

      <aside class="set-side">
        <section class="set-side-block">
          <h3>当前配置</h3>
          <dl class="set-side-list">
            <div><dt>主题</dt><dd>{{ themeLabel }}</dd></div>
            <div><dt>强调色</dt><dd class="set-side-accent"><i :style="{ background: accentLabel }"></i>{{ accentLabel }}</dd></div>
            <div><dt>字号</dt><dd>{{ fontLabel }}</dd></div>
          </dl>
        </section>
        <section class="set-side-block">
          <h3>数据</h3>
          <p class="set-side-note">配置与业务数据都保存在本机 SQLite，不经过云端。修改会即时写入，无需手动保存。</p>
        </section>
        <p class="set-side-foot">设置只影响当前设备。</p>
      </aside>
    </div>
  </PageHead>
</template>





