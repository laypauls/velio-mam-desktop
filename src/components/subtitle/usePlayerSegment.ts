import { useMpvSegment, useVideoSegment } from "@/components/viewer/useGeneratedClock"
import type { SubtitleSegment } from "@/lib/ipc-contract-ai"
import { usePlayerClockStore } from "@/stores/playerClock"

const NONE: readonly SubtitleSegment[] = []

/**
 * 열린 플레이어가 지금 보여 주는 자막 구간 — 플레이어가 게시한 시각(`playerClock`)을 기존 훅(`useVideoSegment`/`useMpvSegment`)에 그대로 넘긴다.
 * 시간 계산(rAF·보간)을 새로 만들지 않는다. 다른 자산의 플레이어이거나 플레이어가 없으면 null.
 */
export function usePlayerSegment(assetId: number, segments: readonly SubtitleSegment[]): SubtitleSegment | null {
  const clock = usePlayerClockStore((s) => (s.clock?.assetId === assetId ? s.clock : null))
  const html = useVideoSegment(clock?.kind === "html" ? clock.el : null, segments)
  const mpv = useMpvSegment(clock?.kind === "mpv" ? segments : NONE, clock?.kind === "mpv" ? clock.timeMs : 0, clock?.kind === "mpv" ? clock.playing : false, clock?.kind === "mpv" ? clock.rate : 1)
  return clock?.kind === "html" ? html : clock?.kind === "mpv" ? mpv : null
}
