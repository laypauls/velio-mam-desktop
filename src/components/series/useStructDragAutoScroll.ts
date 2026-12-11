import { useEffect } from "react"
import { AUTO_SCROLL_EDGE, AUTO_SCROLL_MAX } from "@/components/gallery/useReorderDrag"
import { clearStructDrag, draggingStructNode, structDragActivity } from "@/components/struct/useStructNodeDrag"

/** dragover 가 이 시간(ms) 동안 없으면 드래그가 끝난 것으로 본다 — 원본 카드가 가상화로 사라지면 dragend 가 오지 않는다 */
const IDLE_MS = 600

/**
 * 시리즈 그리드(오프셋 스크롤러)에서 구성 노드를 끄는 동안 위·아래 가장자리 근처에서 자동 스크롤한다.
 * 네이티브 스크롤이 없어 Chromium 기본 드래그 자동 스크롤이 동작하지 않는다 — 방식은 갤러리 재배치(`useReorderDrag`)와 같다.
 */
export function useStructDragAutoScroll(viewport: HTMLElement | null, scrollBy: (dy: number) => void) {
  useEffect(() => {
    if (!viewport) return
    let raf: number | null = null
    let y = 0
    const stop = () => {
      if (raf !== null) cancelAnimationFrame(raf)
      raf = null
    }
    const tick = () => {
      if (draggingStructNode() === null) return stop()
      if (Date.now() - structDragActivity() > IDLE_MS) {
        clearStructDrag()
        return stop()
      }
      const rect = viewport.getBoundingClientRect()
      const fromTop = y - rect.top
      const fromBottom = rect.bottom - y
      if (fromTop < AUTO_SCROLL_EDGE) scrollBy(-Math.ceil((AUTO_SCROLL_MAX * (AUTO_SCROLL_EDGE - Math.max(0, fromTop))) / AUTO_SCROLL_EDGE))
      else if (fromBottom < AUTO_SCROLL_EDGE) scrollBy(Math.ceil((AUTO_SCROLL_MAX * (AUTO_SCROLL_EDGE - Math.max(0, fromBottom))) / AUTO_SCROLL_EDGE))
      raf = requestAnimationFrame(tick)
    }
    const onOver = (e: DragEvent) => {
      if (draggingStructNode() === null) return
      y = e.clientY
      if (raf === null) raf = requestAnimationFrame(tick)
    }
    viewport.addEventListener("dragover", onOver)
    return () => {
      viewport.removeEventListener("dragover", onOver)
      stop()
    }
  }, [viewport, scrollBy])
}
