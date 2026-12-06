import { reactive } from 'vue'

export type ToastKind = 'success' | 'error' | 'info' | 'warning'

export interface ToastItem {
  id: number
  kind: ToastKind
  title: string
  description?: string
  duration: number
}

export interface ToastInput {
  kind?: ToastKind
  title: string
  description?: string
  duration?: number
}

const items = reactive<ToastItem[]>([])
const timers = new Map<number, ReturnType<typeof setTimeout>>()
let seq = 0

function dismiss(id: number) {
  const index = items.findIndex((item) => item.id === id)
  if (index >= 0) items.splice(index, 1)
  const timer = timers.get(id)
  if (timer) clearTimeout(timer)
  timers.delete(id)
}

function push(input: ToastInput): number {
  const id = ++seq
  const item: ToastItem = {
    id,
    kind: input.kind ?? 'info',
    title: input.title,
    description: input.description,
    duration: input.duration ?? 3200
  }
  items.push(item)
  if (item.duration > 0) {
    timers.set(id, setTimeout(() => dismiss(id), item.duration))
  }
  return id
}

export function useToast() {
  return {
    items,
    push,
    dismiss,
    success: (title: string, description?: string) => push({ kind: 'success', title, description }),
    error: (title: string, description?: string) => push({ kind: 'error', title, description }),
    info: (title: string, description?: string) => push({ kind: 'info', title, description }),
    warning: (title: string, description?: string) => push({ kind: 'warning', title, description })
  }
}
