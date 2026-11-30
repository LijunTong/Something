<script setup lang="ts">
// 窗口与启动：关闭/最小化到托盘、托盘状态、开机启动。开关立即生效，同时写入设置。
import { onMounted, ref } from 'vue'
import { NButton, NCard, NSwitch, NTag, NText, useMessage } from 'naive-ui'
import SectionTitle from '@/components/settings/SectionTitle.vue'
import { call, bridge, hasBridge } from '@/lib/ipc'
import { log } from '@/lib/logger'
import { useSettings } from '@/composables/useSettings'
import type { WindowSetting } from '@/types/api'

const { settings, save, load } = useSettings()
const message = useMessage()

// 托盘图标是否真的注册成功：Windows 允许创建「无图标」的托盘项，只是任务栏上看不见，
// 所以这里把主进程的快照读出来给用户看，并提供一键重建。
const trayReady = ref(false)
const trayTip = ref('')
const trayBusy = ref(false)
// 托盘项建出来了但图标注册失败（典型：进程完整性级别低于 explorer，Windows 直接拒绝）
const trayHealthy = ref(true)
const trayError = ref('')

async function loadTray() {
  try {
    const info = await call(
      () => bridge().system.trayInfo(),
      null as { enabled: boolean; tip: string; healthy?: boolean; error?: string | null } | null,
    )
    if (!info) return
    trayReady.value = !!info.enabled
    trayTip.value = info.tip || ''
    trayHealthy.value = info.healthy !== false
    trayError.value = info.error || ''
  } catch (e) {
    log.exception('settings.trayInfo', e)
  }
}

async function recreateTray() {
  trayBusy.value = true
  try {
    const info = await call(
      () => bridge().system.trayRecreate(),
      null as { enabled: boolean; healthy?: boolean; error?: string | null } | null,
    )
    trayReady.value = !!info?.enabled
    trayHealthy.value = info?.healthy !== false
    trayError.value = info?.error || ''
    await loadTray()
    message[trayReady.value ? 'success' : 'warning'](trayReady.value ? '托盘图标已重新注册' : '重建后仍没有图标，请重启应用')
  } catch (e) {
    log.exception('settings.trayRecreate', e)
    message.error('重建托盘失败：' + ((e as Error).message || '未知错误'))
  } finally {
    trayBusy.value = false
  }
}

async function patch(p: Partial<WindowSetting>) {
  try {
    await save('window', { ...settings.value.window, ...p })
  } catch (e) {
    log.exception('settings.window', e)
    message.error('保存失败：' + ((e as Error).message || '未知错误'))
  }
}

async function toggleLaunch(enabled: boolean) {
  try {
    const applied = await call(() => bridge().system.setLaunchAtLogin({ enabled }), false)
    await patch({ launchAtLogin: !!applied })
    message[applied ? 'success' : 'warning'](applied ? '已' + (enabled ? '开启' : '关闭') + '开机启动' : '系统未接受开机启动设置，已保留选项')
  } catch (e) {
    log.exception('settings.launchAtLogin', e)
    message.error('设置开机启动失败：' + ((e as Error).message || '未知错误'))
  }
}

onMounted(async () => {
  await load(true)
  if (!hasBridge()) return
  void loadTray()
  try {
    // 以系统登录项为准回填，避免设置与实际状态不一致
    const enabled = await call(() => bridge().system.loginItemEnabled(), false)
    if (enabled !== settings.value.window.launchAtLogin) {
      await save('window', { ...settings.value.window, launchAtLogin: enabled })
    }
  } catch (e) {
    log.exception('settings.window.sync', e)
  }
})
</script>

<template>
  <n-card size="small" title="窗口与启动">
    <template #header-extra><n-tag size="small">立即生效</n-tag></template>

    <SectionTitle title="托盘行为" />
    <div class="set-field">
      <span class="set-field-key">
        关闭窗口时最小化到托盘
        <small class="set-hint">{{
          settings.window.closeToTray
            ? '点关闭只隐藏窗口，从托盘菜单「退出」才结束进程'
            : '点关闭直接退出应用，托盘图标一并消失'
        }}</small>
      </span>
      <n-switch :value="settings.window.closeToTray" @update:value="(v: boolean) => patch({ closeToTray: v })" />
    </div>
    <div class="set-field">
      <span class="set-field-key">最小化时隐藏到托盘</span>
      <n-switch :value="settings.window.minimizeToTray" @update:value="(v: boolean) => patch({ minimizeToTray: v })" />
    </div>

    <div class="set-field">
      <span class="set-field-key">
        托盘图标
        <small class="set-hint">
          {{ trayReady ? (trayTip || '已注册到任务栏通知区域') : '未注册' }}；Windows 11 默认把新图标收进任务栏右侧的「隐藏的图标」溢出区，
          可在「设置 → 个性化 → 任务栏 → 其他系统托盘图标」里把它固定到任务栏
        <small v-if="trayReady && !trayHealthy" class="set-hint">
          <n-text type="warning">图标注册被系统拒绝：{{ trayError || '拒绝访问' }}。常见原因是本应用运行在「低完整性级别」（例如从沙箱或受限终端启动），Windows 不允许它往任务栏通知区域注册图标。请从普通终端重新启动，或直接运行安装后的正式版本。</n-text>
        </small>
        </small>
      </span>
      <n-button size="small" :loading="trayBusy" @click="recreateTray">重新注册图标</n-button>
    </div>

    <SectionTitle title="启动" />
    <div class="set-field">
      <span class="set-field-key">开机自动启动</span>
      <n-switch :value="settings.window.launchAtLogin" @update:value="(v: boolean) => toggleLaunch(v)" />
    </div>
    <p class="set-muted">写入系统登录项（注册当前应用自身的可执行文件）；开发态注册的是调试构建的路径。</p>
  </n-card>
</template>
