import type { GlobalThemeOverrides } from 'naive-ui'
import { blendColor, mixColor } from './naive'

/**
 * 石墨控制台皮肤：深色为主、纸白为辅，主色一律由设置里的强调色派生
 * （此前两套皮肤写死琥珀色值，设置里换强调色不生效；现在只保留中性结构与语义色）。
 * accent 传默认琥珀 #d2a24c 时，深色观感与旧版一致。
 */

const A = '#d2a24c'

/** #RRGGBB → rgba() 字符串 */
function rgbaOf(hex: string, a: number): string {
  const h = hex.replace('#', '')
  const r = parseInt(h.slice(0, 2), 16)
  const g = parseInt(h.slice(2, 4), 16)
  const b = parseInt(h.slice(4, 6), 16)
  return `rgba(${r},${g},${b},${a})`
}

function validAccent(accent: string): string {
  return /^#[0-9a-fA-F]{6}$/.test(accent || '') ? accent : A
}

/** 浅色（纸白）皮肤：主色压暗到纸面上够对比 */
function lightSkin(accent: string): GlobalThemeOverrides {
  const p = blendColor(accent, -0.42)
  const activeBg = mixColor('#faf9f4', p, 0.05)
  return {
    common: {
      primaryColor: p,
      primaryColorHover: blendColor(p, 0.18),
      primaryColorPressed: blendColor(p, -0.25),
      primaryColorSuppl: p,
      bodyColor: '#f3f1ea',
      cardColor: '#faf9f4',
      modalColor: '#faf9f4',
      popoverColor: '#faf9f4',
      tableColor: '#faf9f4',
      inputColor: '#faf9f4',
      actionColor: '#efede5',
      borderColor: '#dedbd2',
      dividerColor: '#e8e5dd',
      textColorBase: '#1a1a17',
      textColor1: '#1a1a17',
      textColor2: '#4a4a44',
      textColor3: '#6d6d66',
      placeholderColor: '#93938a',
      hoverColor: 'rgba(0,0,0,.04)'
    },
    Input: {
      color: '#faf9f4',
      colorFocus: '#faf9f4',
      border: '1px solid #dedbd2',
      borderHover: '1px solid #bdb9ad',
      borderFocus: `1px solid ${p}`,
      boxShadowFocus: '0 0 0 0 transparent'
    },
    Menu: {
      itemColorActive: activeBg,
      itemColorActiveHover: activeBg,
      itemColorActiveCollapsed: activeBg,
      itemTextColorActive: p,
      itemTextColorActiveHover: p,
      itemTextColorActiveHoverHorizontal: p,
      itemIconColorActive: p,
      itemIconColorActiveHover: p,
      itemIconColorActiveHoverHorizontal: p,
      arrowColorActive: p
    },
    Progress: {
      railColor: '#e6e3da',
      fillColorInfo: p,
      fillColorSuccess: '#3f6b52',
      fillColorWarning: '#a86100',
      fillColorError: '#a8342a'
    },
    Radio: {
      buttonColor: '#ffffff',
      buttonColorActive: activeBg,
      buttonTextColor: '#4a4a44',
      buttonTextColorActive: p,
      buttonBorderColor: '#dedbd2',
      buttonBorderColorActive: p,
      buttonBoxShadowFocus: `inset 0 0 0 1px ${rgbaOf(p, 0.45)}`,
      buttonBoxShadowActive: `inset 0 0 0 1px ${p}`
    }
  }
}

/** 深色（石墨）皮肤：主色直接用强调色（琥珀即默认观感） */
function darkSkin(accent: string): GlobalThemeOverrides {
  const p = accent
  const activeBg = mixColor('#1c2026', p, 0.08)
  return {
    common: {
      primaryColor: p,
      primaryColorHover: blendColor(p, 0.18),
      primaryColorPressed: blendColor(p, -0.2),
      primaryColorSuppl: p,
      bodyColor: '#111317',
      cardColor: '#171a1f',
      modalColor: '#171a1f',
      popoverColor: '#1c2026',
      tableColor: '#171a1f',
      inputColor: '#1c2026',
      actionColor: '#1c2026',
      borderColor: '#22262c',
      dividerColor: '#22262c',
      textColorBase: '#e6e3dc',
      textColor1: '#e6e3dc',
      textColor2: '#c9c6bf',
      textColor3: '#7f827d',
      placeholderColor: '#6d706b',
      hoverColor: 'rgba(255,255,255,.05)'
    },
    Input: {
      color: '#1c2026',
      colorFocus: '#1c2026',
      border: '1px solid #22262c',
      borderHover: '1px solid #363b43',
      borderFocus: `1px solid ${p}`,
      boxShadowFocus: '0 0 0 0 transparent'
    },
    Menu: {
      itemColorActive: activeBg,
      itemColorActiveHover: activeBg,
      itemColorActiveCollapsed: activeBg,
      itemTextColorActive: p,
      itemTextColorActiveHover: p,
      itemTextColorActiveHoverHorizontal: p,
      itemIconColorActive: p,
      itemIconColorActiveHover: p,
      itemIconColorActiveHoverHorizontal: p,
      arrowColorActive: p
    },
    Progress: {
      railColor: '#22262c',
      fillColorInfo: p,
      fillColorSuccess: '#7fa98b',
      fillColorWarning: p,
      fillColorError: '#d47a6b'
    },
    Radio: {
      buttonColor: '#1c2026',
      buttonColorActive: activeBg,
      buttonTextColor: '#9a9b95',
      buttonTextColorActive: p,
      buttonBorderColor: '#22262c',
      buttonBorderColorActive: p,
      buttonBoxShadowFocus: `inset 0 0 0 1px ${rgbaOf(p, 0.55)}`,
      buttonBoxShadowActive: `inset 0 0 0 1px ${p}`
    }
  }
}

/** 按当前强调色取两套石墨皮肤（App.vue 按 isDark 选择）。 */
export function graphiteSkins(accent: string): { light: GlobalThemeOverrides; dark: GlobalThemeOverrides } {
  const a = validAccent(accent)
  return { light: lightSkin(a), dark: darkSkin(a) }
}
