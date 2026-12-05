import { createRouter, createWebHashHistory } from 'vue-router'

// 路由改成按需加载：启动时只取「外壳 + 当前页」。
// 之前 10 个视图全部静态 import，dev 下要先把所有视图（连同它们各自引用的 naive 组件）逐个转译下发，
// 首屏就得等整张模块图；懒加载后首屏只等 Home，其余视图点进去再取（生产构建也会自动分包）。
const routes = [
  { path: '/', name: 'home', component: () => import('@/views/Home.vue'), meta: { title: '首页', bare: true } },
  { path: '/weather', name: 'weather', component: () => import('@/views/Weather.vue'), meta: { title: '天气', bare: true } },
  { path: '/schedule', name: 'schedule', component: () => import('@/views/Schedule.vue'), meta: { title: '日程', bare: true } },
  { path: '/todo', name: 'todo', component: () => import('@/views/Todo.vue'), meta: { title: '待办', bare: true } },
  { path: '/projects', name: 'projects', component: () => import('@/views/Projects.vue'), meta: { title: '项目', bare: true } },
  { path: '/pomodoro', name: 'pomodoro', component: () => import('@/views/Pomodoro.vue'), meta: { title: '番茄钟', bare: true } },
  { path: '/reports', name: 'reports', component: () => import('@/views/Reports.vue'), meta: { title: '报告', bare: true } },
  { path: '/feed', name: 'feed', component: () => import('@/views/Feed.vue'), meta: { title: '信息流', bare: true } },
  { path: '/mail', name: 'mail', component: () => import('@/views/Mail.vue'), meta: { title: '邮件', bare: true } },
  { path: '/notice', name: 'notice', component: () => import('@/views/Notice.vue'), meta: { title: '通知', bare: true } },
  { path: '/settings', name: 'settings', component: () => import('@/views/Settings.vue'), meta: { title: '设置', bare: true } },
  // 桌面挂件窗口：独立 WebView 窗口载入同一个 dist，靠 hash 进这条路由（见 src-tauri/src/domains/widget.rs）
  { path: '/widget/:card', name: 'widget', component: () => import('@/views/Widget.vue'), meta: { title: '桌面挂件' } }
]

export default createRouter({ history: createWebHashHistory(), routes })


