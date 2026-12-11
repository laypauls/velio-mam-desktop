import { useCallback, useEffect, useRef } from "react"
import type { MomentHit } from "@/lib/ipc-contract-moments"
import { useViewStore } from "@/stores/view"
import { useScenesStore } from "@/stores/scenes"

/** 방향키를 누르고 있을 때(반복 입력) 미리보기 이동을 모으는 지연(ms) */
export const PREVIEW_REPEAT_DEBOUNCE_MS = 80
/** 장면 시작보다 이만큼 앞에서 재생을 시작한다(맥락 확보) */
export const PREVIEW_LEAD_MS = 1000

/**
 * 장면 선택 → 큰 보기(플레이어)가 `max(0, start − 1s)` 로 이동하고 구간 표시(`previewMark`)를 게시한다.
 * 선택 표시는 즉시, 반복 입력(키 누르고 있기)의 미리보기 이동만 마지막 한 번으로 모은다.
 */
export function useSceneSelection() {
  const select = useScenesStore((s) => s.select)
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null)
  useEffect(
    () => () => {
      if (timer.current !== null) clearTimeout(timer.current)
    },
    []
  )
  return useCallback(
    (hit: MomentHit, repeat = false) => {
      const preview = () => {
        const view = useViewStore.getState()
        view.openPreview(hit.assetId, Math.max(0, hit.startMs - PREVIEW_LEAD_MS))
        view.setPreviewMark({ assetId: hit.assetId, startMs: hit.startMs, endMs: hit.endMs })
      }
      select({ assetId: hit.assetId, startMs: hit.startMs })
      if (timer.current !== null) clearTimeout(timer.current)
      if (repeat) timer.current = setTimeout(preview, PREVIEW_REPEAT_DEBOUNCE_MS)
      else {
        timer.current = null
        preview()
      }
    },
    [select]
  )
}
