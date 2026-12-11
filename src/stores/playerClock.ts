import { create } from "zustand"

/**
 * 열린 플레이어가 게시하는 현재 시각 — 자막 패널이 "현재 문장"을 정할 때 읽는다(시간 계산은 기존 훅을 그대로 쓴다).
 * html 경로는 `<video>/<audio>` 요소를, libmpv 경로는 이벤트 위치(최대 5Hz)·재생 상태·배속을 싣는다.
 */
export type PlayerClock =
  | { assetId: number; kind: "html"; el: HTMLMediaElement }
  | { assetId: number; kind: "mpv"; timeMs: number; playing: boolean; rate: number }

interface PlayerClockState {
  clock: PlayerClock | null
  publish: (clock: PlayerClock) => void
  /** 게시한 플레이어가 사라질 때 — 다른 플레이어가 이미 덮어썼다면 건드리지 않는다 */
  clear: (assetId: number) => void
}

export const usePlayerClockStore = create<PlayerClockState>()((set) => ({
  clock: null,
  publish: (clock) => set({ clock }),
  clear: (assetId) => set((s) => (s.clock?.assetId === assetId ? { clock: null } : s)),
}))
