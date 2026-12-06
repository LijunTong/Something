import { onBeforeUnmount, onMounted, ref, type Ref } from 'vue'

interface AutoRowsOptions {
  /** 单行高度（px），按卡片列表的实际行高给 */
  rowPx: number
  /** 区块头 + 页脚等固定占用（px） */
  chromePx: number
  /** 首帧/无尺寸时的兜底条数 */
  fallback: number
  min?: number
  max?: number
}

/**
 * 按卡片当前高度计算能完整显示的列表条数。
 * 卡片可以被拖拽缩放，固定 slice 条数会在放大时留白、缩小时滚动；
 * 这里用 ResizeObserver 跟着容器高度走，列表始终刚好占满内容区。
 */
export function useAutoRows(el: Ref<HTMLElement | null>, opts: AutoRowsOptions) {
  const count = ref(opts.fallback)
  let ro: ResizeObserver | null = null

  function update() {
    const h = el.value?.clientHeight ?? 0
    if (!h) return
    const n = Math.floor((h - opts.chromePx) / opts.rowPx)
    count.value = Math.max(opts.min ?? 1, Math.min(opts.max ?? 50, n))
  }

  onMounted(() => {
    if (!el.value) return
    ro = new ResizeObserver(update)
    ro.observe(el.value)
    update()
  })
  onBeforeUnmount(() => {
    ro?.disconnect()
    ro = null
  })

  return count
}
