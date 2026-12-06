export interface TabItem {
  key: string
  label: string
  count?: number
  disabled?: boolean
}

export interface MenuItem {
  key: string
  label?: string
  icon?: string
  danger?: boolean
  disabled?: boolean
  divider?: boolean
}

export interface SelectOption {
  label: string
  value: string | number
  disabled?: boolean
}
