<script setup lang="ts">
// 窗口与启动：关闭/最小化到托盘、托盘状态、开机启动。开关立即生效，同时写入设置。
import { onMounted, ref } from 'vue'
import { NButton, NCard, NSwitch, NTag, useMessage } from 'naive-ui'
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

async function loadTray() {
  try {
    const info = await call(() => bridge().system.trayInfo(), null as { enabled: boolean; tip: string } | null)
    if (!info) return
    trayReady.value = !!info.enabled
    trayTip.value = info.tip || ''
  } catch (e) {
    log.exception('settings.trayInfo', e)
  }
}

async function recreateTray() {
  trayBusy.value = true
  try {
    const info = await call(() => bridge().system.trayRecreate(), null as { enabled: boolean } | null)
    trayReady.value = !!info?.enabled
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
        <small class="set-hint">点关闭只隐藏窗口，从托盘菜单「退出」才结束进程</small>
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
