<script setup lang="ts">
/**
 * 启动骨架：本地数据没读完之前的占位界面。
 * 直接复用 Shell 的布局类（app-shell / sidebar / workspace / topbar / content / card），
 * 只把内容换成 Naive 的 n-skeleton，所以骨架与真界面同一套栅格，切换时不跳位。
 */
import { NScrollbar, NSkeleton } from 'naive-ui'
import BrandMark from './BrandMark.vue'
</script>

<template>
  <div class="app-shell" aria-busy="true" aria-label="正在准备本地数据">
    <aside class="sidebar">
      <div class="brand">
        <span class="brand-mark"><BrandMark /></span>
        <span class="brand-text">几件事</span>
      </div>
      <nav class="nav">
        <n-scrollbar style="height: 100%">
          <div class="nav-inner">
            <div v-for="i in 8" :key="i" class="nav-item">
              <n-skeleton height="17px" width="17px" />
              <n-skeleton height="11px" :width="i % 3 === 1 ? '54%' : i % 3 === 2 ? '44%' : '62%'" />
            </div>
          </div>
        </n-scrollbar>
      </nav>
      <div class="sidebar-footer">
        <n-skeleton height="11px" width="88px" />
        <div class="sidebar-footnote sidebar-meta">
          <n-skeleton height="9px" width="58px" />
        </div>
      </div>
    </aside>
    <div class="workspace">
      <header class="topbar">
        <div class="top-actions">
          <n-skeleton v-for="i in 4" :key="i" height="22px" width="22px" />
        </div>
      </header>
      <main class="content">
        <n-scrollbar style="height: 100%">
          <div class="content-inner">
            <div class="page-head">
              <div>
                <n-skeleton height="22px" width="152px" />
                <n-skeleton height="11px" width="236px" style="margin-top: 9px" />
              </div>
            </div>
            <div class="boot-grid">
              <div v-for="i in 6" :key="i" class="card">
                <n-skeleton height="13px" width="44%" />
                <n-skeleton height="10px" :width="i % 2 ? '78%' : '64%'" style="margin-top: 14px" />
                <n-skeleton height="10px" :width="i % 2 ? '58%' : '72%'" style="margin-top: 9px" />
                <n-skeleton height="10px" :width="i % 2 ? '68%' : '46%'" style="margin-top: 9px" />
              </div>
            </div>
          </div>
        </n-scrollbar>
      </main>
    </div>
  </div>
</template>

<style scoped>
/* 只写布局：骨架块的外观由 n-skeleton 走主题，卡片边框底色由 app.css 的 .card 提供 */
.boot-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(300px, 1fr)); gap: 16px; }
</style>
