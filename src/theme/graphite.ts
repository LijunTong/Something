import type { GlobalThemeOverrides } from 'naive-ui'

/**
 * 石墨控制台：深色固定皮肤。
 * 目前用于日程、待办等“工具型”页面，让内容与顶栏一体，不跟随纸白主题。
 */
export const graphiteLightTheme: GlobalThemeOverrides = {
  common: {
    primaryColor: '#8a5a12',
    primaryColorHover: '#a06a18',
    primaryColorPressed: '#6f490e',
    primaryColorSuppl: '#8a5a12',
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
    borderFocus: '1px solid #8a5a12',
    boxShadowFocus: '0 0 0 0 transparent'
  },
  Menu: {
    itemColorActive: '#f5efe3',
    itemColorActiveHover: '#f5efe3',
    itemColorActiveCollapsed: '#f5efe3',
    itemTextColorActive: '#8a5a12',
    itemTextColorActiveHover: '#8a5a12',
    itemTextColorActiveHoverHorizontal: '#8a5a12',
    itemIconColorActive: '#8a5a12',
    itemIconColorActiveHover: '#8a5a12',
    itemIconColorActiveHoverHorizontal: '#8a5a12',
    arrowColorActive: '#8a5a12'
  },
  Progress: {
    railColor: '#e6e3da',
    fillColorInfo: '#8a5a12',
    fillColorSuccess: '#3f6b52',
    fillColorWarning: '#a86100',
    fillColorError: '#a8342a'
  },
  Radio: {
    buttonColor: '#ffffff',
    buttonColorActive: '#f5efe3',
    buttonTextColor: '#4a4a44',
    buttonTextColorActive: '#8a5a12',
    buttonBorderColor: '#dedbd2',
    buttonBorderColorActive: '#8a5a12',
    buttonBoxShadowFocus: 'inset 0 0 0 1px rgba(138,90,18,.45)',
    buttonBoxShadowActive: 'inset 0 0 0 1px #8a5a12'
  }
}

export const graphiteTheme: GlobalThemeOverrides = {
  common: {
    primaryColor: '#d2a24c',
    primaryColorHover: '#e0b45f',
    primaryColorPressed: '#b8873b',
    primaryColorSuppl: '#d2a24c',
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
    borderFocus: '1px solid #d2a24c',
    boxShadowFocus: '0 0 0 0 transparent'
  },
  Menu: {
    itemColorActive: '#2a2317',
    itemColorActiveHover: '#2a2317',
    itemColorActiveCollapsed: '#2a2317',
    itemTextColorActive: '#d2a24c',
    itemTextColorActiveHover: '#d2a24c',
    itemTextColorActiveHoverHorizontal: '#d2a24c',
    itemIconColorActive: '#d2a24c',
    itemIconColorActiveHover: '#d2a24c',
    itemIconColorActiveHoverHorizontal: '#d2a24c',
    arrowColorActive: '#d2a24c'
  },
  Progress: {
    railColor: '#22262c',
    fillColorInfo: '#d2a24c',
    fillColorSuccess: '#7fa98b',
    fillColorWarning: '#d2a24c',
    fillColorError: '#d47a6b'
  },
  Radio: {
    buttonColor: '#1c2026',
    buttonColorActive: '#2a2317',
    buttonTextColor: '#9a9b95',
    buttonTextColorActive: '#d2a24c',
    buttonBorderColor: '#22262c',
    buttonBorderColorActive: '#d2a24c',
    buttonBoxShadowFocus: 'inset 0 0 0 1px rgba(210, 162, 76, .55)',
    buttonBoxShadowActive: 'inset 0 0 0 1px #d2a24c'
  }
}
