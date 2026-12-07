import type { GlobalThemeOverrides } from 'naive-ui'

/** 原型设计令牌 → Naive UI 全局主题变量。全站唯一的视觉映射出口。 */
export const lightOverrides: GlobalThemeOverrides = {
  common: {
    primaryColor: '#141414',
    primaryColorHover: '#2b2b28',
    primaryColorPressed: '#000000',
    primaryColorSuppl: '#2b2b28',
    infoColor: '#141414',
    // 组件内文字与浅底色的对比度按 WCAG AA 校准
    successColor: '#146c33',
    warningColor: '#9a3412',
    errorColor: '#b91c1c',
    borderRadius: '8px',
    borderRadiusSmall: '6px',
    // 与 CSS 令牌保持同一字体栈：Windows 上优先微软雅黑
    fontFamily: '"Noto Sans SC","Microsoft YaHei UI","Microsoft YaHei","PingFang SC",system-ui,sans-serif',
    fontSize: '14px',
    fontSizeSmall: '13px',
    fontSizeMedium: '14px',
    fontSizeLarge: '15px',
    fontWeightStrong: '600',
    textColorBase: '#141414',
    textColor1: '#141414',
    // 四档文字层级（审计 H 方案）：textColor1=标题 --text / textColor2=正文 --text-2 /
    // textColor3=元信息 --muted。此前 2 与 3 同值，导致列表正文与时间戳一个颜色。
    textColor2: '#3d3d3a',
    textColor3: '#6b6b66',
    borderColor: '#dedcd4',
    dividerColor: '#dedcd4',
    bodyColor: '#f2f1ec',
    cardColor: '#fbfaf7',
    modalColor: '#fbfaf7',
    popoverColor: '#fbfaf7',
    tableColor: '#fbfaf7',
    tableHeaderColor: '#ebe9e2',
    inputColor: '#ffffff',
    hoverColor: '#ebe9e2',
    boxShadow1: '0 1px 2px rgba(60,40,20,.05)',
    boxShadow2: '0 4px 16px rgba(60,40,20,.09)',
    boxShadow3: '0 24px 64px rgba(60,40,20,.16)'
  },
  // 卡片内边距比原型略宽 2px：设置页一行一个开关，这点余量就能让行与行之间透气
  Card: { borderRadius: '12px', paddingMedium: '18px', paddingLarge: '20px', titleFontSize: '15px', titleFontWeight: '600' },
  // 正文 14px 后按钮略增高度，避免字形贴边
  Button: { borderRadiusMedium: '8px', borderRadiusSmall: '6px', fontWeight: '500', heightTiny: '26px', heightSmall: '30px', heightMedium: '34px' },
  // placeholder 默认 #c2c2c2 不达 AA，改用令牌里的 muted 值
  Input: { borderRadius: '8px', placeholderColor: '#5f6b7a' },
  // 下拉/选择框的箭头图标：默认 #c2c2c2 在白底上只有 1.9:1，压到 muted 令牌
  InternalSelection: { borderRadius: '8px', iconColor: '#5f6b7a', iconColorDisabled: '#94a3b8' },
  DataTable: { borderRadius: '10px', thColor: '#f8fafb', tdColor: '#ffffff' },
  Modal: { borderRadius: '12px', padding: '18px' },
  Drawer: { borderRadius: '0' },
  Tag: { borderRadius: '999px' },
  // 订阅源首字头像：默认 #CCC 底 + 白字只有 1.6:1，压到 muted 灰并用小字号塞进 16px 方框
  Avatar: { color: '#5f6b7a', border: 'none', fontSize: '11px' },
  // 圆环轨道用边框色：番茄钟空闲态是 0%，轨道必须比卡片底色可见但克制。
  // Naive Progress 的 self 只有 fillColor / fillColorInfo / railColor，没有 circle* 键；
  // 组件不传 status 时取色 key 会拼成 fillColordefault 取不到值、回退默认蓝，
  // 所以环上显式传 status="info" 命中 fillColorInfo。
  // 环身颜色不写在这里：buildOverrides() 会按运行时强调色覆盖 fillColor/fillColorInfo，
  // 否则界面里的环不跟着「设置 → 外观 → 强调色」变。
  Progress: {
    railColor: '#e9ddcb'
  },
  Tabs: { tabFontWeightActive: '600' },
  Form: { labelFontSizeTopMedium: '12px' },
  Empty: { iconSize: '36px', textColor: '#5f6b7a', iconColor: '#5f6b7a' },
  // 日期面板：非当月日期默认 #C2C2C2 不达 AA，这里改用令牌里的 muted 值
  DatePicker: {
    // 面板压到侧栏宽度：缩格子尺寸与内边距，避免第 7 列被裁
    itemSize: '28px',
    calendarTitleFontSize: '13px',
    calendarTitlePadding: '0 2px',
    calendarDaysHeight: '22px',
    panelHeaderPadding: '12px 2px 6px',
    calendarLeftPaddingDate: '4px',
    calendarRightPaddingDate: '4px',
    itemColorActive: '#141414',
    itemTextColorActive: '#ffffff',
    itemTextColorCurrent: '#141414',
    calendarDaysTextColor: '#6f6458',
    panelTextColor: '#1b1610',
    calendarTitleTextColor: '#1b1610',
    itemTextColorDisabled: '#6f6458'
  },
  // 迷你日历：压缩标题字号与行高，适配 240px 侧栏宽度
  Calendar: {
    fontSize: '13px',
    lineHeight: '22px',
    titleFontSize: '14px',
    titleFontWeight: '600',
    borderRadius: '6px',
    dayTextColor: '#6f6458',
    // 选中日期：默认 dateColorCurrent = primaryColor 是整块实心色，
    // 会盖住日期数字。改成浅主色底 + 主色字，保证可读。
    dateColorCurrent: '#e6e4dd',
    dateTextColorCurrent: '#141414'
  }
}

/** 深色：保持同一套蓝绿语义，只换画布与文字层。 */
export const darkOverrides: GlobalThemeOverrides = {
  ...lightOverrides,
  // 深色下轨道用深一点的分隔色，避免白圈抢视线；
  // 环身同样交给 buildOverrides() 按强调色提亮派生（#0f766e 在 #1e293b 上偏暗）
  Progress: {
    ...lightOverrides.Progress,
    railColor: '#2a2722'
  },
  common: {
    ...lightOverrides.common,
    textColorBase: '#f1f0ea',
    textColor1: '#f1f0ea',
    // 深色同样两档分开：正文更亮、元信息更暗（对应 App.vue 的 --text-2 / --muted）
    textColor2: '#c9c8c2',
    textColor3: '#9a9a93',
    borderColor: '#26282b',
    dividerColor: '#26282b',
    // 深色下的语义色必须提亮：沿用浅色的 #146c33 等深色值，标签/提示条在深底上读不出来
    successColor: '#4ade80',
    warningColor: '#fdba74',
    errorColor: '#f87171',
    bodyColor: '#0b0c0d',
    cardColor: '#141517',
    modalColor: '#141517',
    popoverColor: '#141517',
    tableColor: '#141517',
    tableHeaderColor: '#1a1c1f',
    inputColor: '#191b1e',
    hoverColor: '#1a1c1f',
    boxShadow1: '0 1px 2px rgba(0,0,0,.35)',
    boxShadow2: '0 4px 16px rgba(0,0,0,.4)',
    boxShadow3: '0 24px 64px rgba(0,0,0,.55)'
  },
  DataTable: { ...lightOverrides.DataTable, thColor: '#1d1914', tdColor: '#171410' },
  InternalSelection: { ...lightOverrides.InternalSelection, iconColor: '#a0968a', iconColorDisabled: '#736a5e' },
  Empty: { ...lightOverrides.Empty, iconColor: '#a0968a' },
  Avatar: { ...lightOverrides.Avatar, color: '#6b6255' },
  // 日期面板：浅色主题变量里是浅底深字，直接沿用到深色弹层上会出现「浅底深字贴在深色面板里」，
  // 日期几乎读不出来。这里把面板底、标题、星期行与日期文字全部换成深色层级取值。
  DatePicker: {
    ...lightOverrides.DatePicker,
    panelColor: '#171410',
    panelTextColor: '#ece7dd',
    calendarTitleTextColor: '#ece7dd',
    calendarDaysTextColor: '#a0968a',
    itemTextColorCurrent: '#f1f0ea',
    itemTextColorActive: '#171008',
    itemTextColorDisabled: '#736a5e'
  },
  Calendar: {
    ...lightOverrides.Calendar,
    dateColorCurrent: '#2a2c2f',
    dateTextColorCurrent: '#f1f0ea',
    dayTextColor: '#a0968a'
  }
}

/** 字号三档：由设置页驱动，改 common.fontSize 即全站生效。中档正文 15px。 */
export const fontSizes = { 小: '13px', 中: '14px', 大: '15px' } as const
export type FontKey = keyof typeof fontSizes

/* ---------- 强调色：设置页可换，主色派生 hover/pressed 保证深浅一致 ---------- */

function parseHex(hex: string): [number, number, number] {
  const h = String(hex || '').replace('#', '')
  const full = h.length === 3 ? h.split('').map((c) => c + c).join('') : h
  const n = Number.parseInt(full.slice(0, 6) || '0f766e', 16)
  if (Number.isNaN(n)) return [15, 118, 110]
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255]
}

function toHex(rgb: [number, number, number]): string {
  return '#' + rgb.map((v) => Math.max(0, Math.min(255, Math.round(v))).toString(16).padStart(2, '0')).join('')
}

/** 把颜色朝白（ratio>0）或黑（ratio<0）混合，用于派生 hover/pressed。 */
export function blendColor(hex: string, ratio: number): string {
  const rgb = parseHex(hex)
  const target = ratio >= 0 ? 255 : 0
  const k = Math.abs(ratio)
  return toHex([rgb[0] + (target - rgb[0]) * k, rgb[1] + (target - rgb[1]) * k, rgb[2] + (target - rgb[2]) * k])
}

/** 两个颜色按比例混合：用于在深色画布上生成主色底纹 */
export function mixColor(base: string, overlay: string, ratio: number): string {
  const a = parseHex(base)
  const b = parseHex(overlay)
  return toHex([a[0] + (b[0] - a[0]) * ratio, a[1] + (b[1] - a[1]) * ratio, a[2] + (b[2] - a[2]) * ratio])
}

export function accentPalette(accent: string) {
  const color = /^#[0-9a-fA-F]{6}$/.test(accent || '') ? accent : '#141414'
  return {
    primaryColor: color,
    primaryColorHover: blendColor(color, 0.18),
    primaryColorPressed: blendColor(color, -0.2),
    primaryColorSuppl: blendColor(color, 0.12),
    infoColor: color
  }
}

export function buildOverrides(theme: '浅色' | '深色' | '跟随系统', font: FontKey, dark: boolean, accent = '#141414'): GlobalThemeOverrides {
  const base = dark || theme === '深色' ? darkOverrides : lightOverrides
  // 深色下把强调色提亮，否则深底上的主色文字/描边对比度不足
  const tunedAccent = dark ? blendColor(accent, 0.42) : accent
  const fs = fontSizes[font] ?? '14px'
  const fsNum = Number.parseFloat(fs) || 15
  const fsSmall = Math.max(12, fsNum - 1) + 'px'
  const fsLarge = (fsNum + 1) + 'px'
  return {
    ...base,
    // 进度条/环不读 common.primaryColor（Progress 的取色只看自己那几个键），
    // 必须在这里显式派生一次，换强调色时环才会和按钮同步。
    Progress: {
      ...(base.Progress as NonNullable<GlobalThemeOverrides['Progress']>),
      fillColor: tunedAccent,
      fillColorInfo: tunedAccent
    },
    common: {
      ...base.common,
      fontSize: fs,
      fontSizeSmall: fsSmall,
      fontSizeMedium: fs,
      fontSizeLarge: fsLarge,
      ...accentPalette(tunedAccent)
    },
    // 深色下主色被提亮成暖橙，白字压在浅橙上对比度不够，主色按钮统一改深墨字
    Button: {
      ...(base.Button as NonNullable<GlobalThemeOverrides['Button']>),
      textColorPrimary: dark ? '#171008' : '#fffaf4',
      textColorHoverPrimary: dark ? '#171008' : '#fffaf4',
      textColorPressedPrimary: dark ? '#171008' : '#fffaf4',
      textColorFocusPrimary: dark ? '#171008' : '#fffaf4'
    },
    // 单选按钮组（设置里的主题 / 字号、通知的 全部 / 未读）统一改成实心填充：
    // 默认只有一圈描边，落在白卡片上几乎看不出哪个是选中项。
    // 选中项用主色底 + 反色文字，与报告页周期切换、天气 °C / °F 保持同一形态。
    // 未勾选框描边：深色下默认太淡几乎看不见（实机反馈），按主题加强
    Checkbox: {
      ...(base.Checkbox ?? {}),
      borderColor: dark ? 'rgba(255,255,255,.32)' : '#a9aeb8',
      borderHover: dark ? 'rgba(255,255,255,.55)' : '#7f8492',
      borderActive: dark ? 'rgba(255,255,255,.55)' : '#7f8492',
      borderFocus: dark ? 'rgba(255,255,255,.55)' : '#7f8492'
    },
    Radio: {
      ...(base.Radio ?? {}),
      buttonColor: dark ? '#241c12' : '#ffffff',
      buttonColorActive: tunedAccent,
      buttonBorderColor: dark ? '#3a352d' : '#e5e7eb',
      buttonBorderColorActive: tunedAccent,
      buttonBorderColorHover: dark ? '#4a4036' : '#cbd5e1',
      buttonTextColor: dark ? '#cfc6b8' : '#4a4036',
      buttonTextColorActive: dark ? '#171008' : '#ffffff',
      buttonTextColorHover: tunedAccent,
      buttonBorderRadius: '6px',
      // 默认这三个键会再叠一圈 inset 描边，实心填充后会和底色打架，压成透明
      buttonBoxShadow: 'inset 0 0 0 1px transparent',
      buttonBoxShadowHover: 'inset 0 0 0 1px transparent',
      buttonBoxShadowFocus: `inset 0 0 0 1px ${tunedAccent}`
    }
  }
}

/** 统一层级：弹层与抽屉的 z-index 契约，避免 Naive UI 与自有浮层打架。 */
export const Z = { drawer: 1000, modal: 1100, popover: 1200, message: 3000 } as const