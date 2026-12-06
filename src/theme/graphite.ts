import type { GlobalThemeOverrides } from 'naive-ui'

/**
 * 石墨控制台：深色固定皮肤。
 * 目前用于日程、待办等“工具型”页面，让内容与顶栏一体，不跟随纸白主题。
 */
export const graphiteLightTheme: GlobalThemeOverrides = {
  common: {
    primaryColor: '#4d6b00',
    primaryColorHover: '#65850a',
    primaryColorPressed: '#3f5900',
    primaryColorSuppl: '#4d6b00',
    bodyColor: '#f2f1ec',
    cardColor: '#fbfaf7',
    modalColor: '#fbfaf7',
    popoverColor: '#fbfaf7',
    tableColor: '#fbfaf7',
    inputColor: '#ffffff',
    actionColor: '#eae8e1',
    borderColor: '#d9d6cc',
    dividerColor: '#e6e3da',
    textColorBase: '#17181a',
    textColor1: '#17181a',
    textColor2: '#4a4c4f',
    textColor3: '#6e7176',
    placeholderColor: '#94969a',
    hoverColor: 'rgba(0,0,0,.04)'
  },
  Input: {
    color: '#ffffff',
    colorFocus: '#ffffff',
    border: '1px solid #d9d6cc',
    borderHover: '1px solid #b9b4a6',
    borderFocus: '1px solid #4d6b00',
    boxShadowFocus: '0 0 0 0 transparent'
  },
  Menu: {
    itemColorActive: '#eef3df',
    itemColorActiveHover: '#eef3df',
    itemColorActiveCollapsed: '#eef3df',
    itemTextColorActive: '#4d6b00',
    itemTextColorActiveHover: '#4d6b00',
    itemTextColorActiveHoverHorizontal: '#4d6b00',
    itemIconColorActive: '#4d6b00',
    itemIconColorActiveHover: '#4d6b00',
    itemIconColorActiveHoverHorizontal: '#4d6b00',
    arrowColorActive: '#4d6b00'
  },
  Progress: {
    railColor: '#dedbd2',
    fillColorInfo: '#4d6b00',
    fillColorSuccess: '#2f7a2f',
    fillColorWarning: '#a35f00',
    fillColorError: '#b42318'
  },
  Radio: {
    buttonColor: '#ffffff',
    buttonColorActive: '#eef3df',
    buttonTextColor: '#4a4c4f',
    buttonTextColorActive: '#4d6b00',
    buttonBorderColor: '#d9d6cc',
    buttonBorderColorActive: '#4d6b00',
    buttonBoxShadowFocus: 'inset 0 0 0 1px rgba(77,107,0,.45)',
    buttonBoxShadowActive: 'inset 0 0 0 1px #4d6b00'
  }
}

export const graphiteTheme: GlobalThemeOverrides = {
  common: {
    primaryColor: '#c9f75a',
    primaryColorHover: '#d8ff7a',
    primaryColorPressed: '#b6e34a',
    primaryColorSuppl: '#c9f75a',
    bodyColor: '#0a0b0d',
    cardColor: '#121417',
    modalColor: '#121417',
    popoverColor: '#171a1f',
    tableColor: '#121417',
    inputColor: '#171a1f',
    actionColor: '#171a1f',
    borderColor: '#23272d',
    dividerColor: '#23272d',
    textColorBase: '#e9ebee',
    textColor1: '#e9ebee',
    textColor2: '#c2c8d0',
    textColor3: '#828a95',
    placeholderColor: '#828a95',
    hoverColor: 'rgba(255,255,255,.06)'
  },
  Input: {
    color: '#171a1f',
    colorFocus: '#171a1f',
    border: '1px solid #23272d',
    borderHover: '1px solid #3a3f47',
    borderFocus: '1px solid #c9f75a',
    boxShadowFocus: '0 0 0 0 transparent'
  },
  Menu: {
    itemColorActive: '#1a2012',
    itemColorActiveHover: '#1a2012',
    itemColorActiveCollapsed: '#1a2012',
    itemTextColorActive: '#c9f75a',
    itemTextColorActiveHover: '#c9f75a',
    itemTextColorActiveHoverHorizontal: '#c9f75a',
    itemIconColorActive: '#c9f75a',
    itemIconColorActiveHover: '#c9f75a',
    itemIconColorActiveHoverHorizontal: '#c9f75a',
    arrowColorActive: '#c9f75a'
  },
  Progress: {
    railColor: '#23272d',
    fillColorInfo: '#c9f75a',
    fillColorSuccess: '#c9f75a',
    fillColorWarning: '#f5b544',
    fillColorError: '#ff7a6b'
  },
  Radio: {
    buttonColor: '#171a1f',
    buttonColorActive: '#1a2012',
    buttonTextColor: '#a2a9b3',
    buttonTextColorActive: '#c9f75a',
    buttonBorderColor: '#23272d',
    buttonBorderColorActive: '#c9f75a',
    buttonBoxShadowFocus: 'inset 0 0 0 1px rgba(201, 247, 90, .55)',
    buttonBoxShadowActive: 'inset 0 0 0 1px #c9f75a'
  }
}
