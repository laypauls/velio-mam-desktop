import { useEffect } from "react"
import { usePlayerClockStore } from "@/stores/playerClock"

/** html(`<video>`/`<audio>`) 플레이어가 요소를 게시한다 — 자막 패널이 기존 `useVideoSegment` 로 현재 문장을 계산한다. 언마운트 시 해제 */
export function usePublishHtmlClock(assetId: number, el: HTMLMediaElement | null): void {
  useEffect(() => {
    if (el === null) return
    usePlayerClockStore.getState().publish({ assetId, kind: "html", el })
    return () => usePlayerClockStore.getState().clear(assetId)
  }, [assetId, el])
}

/** libmpv 플레이어가 위치 이벤트(최대 5Hz)·재생 상태·배속을 게시한다. 언마운트 시 해제 */
export function usePublishMpvClock(assetId: number, timeMs: number, playing: boolean, rate: number): void {
  useEffect(() => {
    usePlayerClockStore.getState().publish({ assetId, kind: "mpv", timeMs, playing, rate })
  }, [assetId, timeMs, playing, rate])
  useEffect(() => () => usePlayerClockStore.getState().clear(assetId), [assetId])
}
