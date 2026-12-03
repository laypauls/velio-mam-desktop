import { create } from "zustand"

/** 자산 이동 Dialog 대상 — 이 구성 안에서만 노드를 고른다 */
export interface StructMoveTarget {
  pluginId: string
  providerId: string
  assetIds: number[]
}

/** 노드 합치기·합친 이름 Dialog 대상 */
export interface StructNodeTarget {
  pluginId: string
  providerId: string
  nodeId: number
  title: string
  depth: number
}

interface StructUiState {
  /** 접어 둔 트리 (`pluginId/providerId`) — 접기 상태만 메모리에 기억한다(V11(a)) */
  collapsed: Record<string, true>
  move: StructMoveTarget | null
  merge: StructNodeTarget | null
  merges: StructNodeTarget | null
  toggleTree: (key: string) => void
  openMove: (t: StructMoveTarget) => void
  openMerge: (t: StructNodeTarget) => void
  openMerges: (t: StructNodeTarget) => void
  closeMove: () => void
  closeMerge: () => void
  closeMerges: () => void
}

/** 구성 보기 UI 상태 — 트리 접기와 이동·합치기 Dialog 의 열림 상태(여러 화면이 연다). */
export const useStructUiStore = create<StructUiState>()((set) => ({
  collapsed: {},
  move: null,
  merge: null,
  merges: null,
  toggleTree: (key) =>
    set((s) => {
      const next = { ...s.collapsed }
      if (next[key]) delete next[key]
      else next[key] = true
      return { collapsed: next }
    }),
  openMove: (move) => set({ move }),
  openMerge: (merge) => set({ merge }),
  openMerges: (merges) => set({ merges }),
  closeMove: () => set({ move: null }),
  closeMerge: () => set({ merge: null }),
  closeMerges: () => set({ merges: null }),
}))

export const structTreeKey = (pluginId: string, providerId: string) => `${pluginId}/${providerId}`
