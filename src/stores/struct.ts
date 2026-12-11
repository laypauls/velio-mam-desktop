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
  /** 드래그로 연 합치기의 미리 선택된 대상(놓은 노드) — ⋯ 메뉴 경로는 없음 */
  to?: { nodeId: number; title: string }
}

interface StructUiState {
  /** 펼친 라이브러리 그룹 (`groupId`) — 메모리에만 기억한다. 펼친 그룹만 구성 트리를 조회한다 */
  expandedGroups: Record<number, true>
  move: StructMoveTarget | null
  merge: StructNodeTarget | null
  merges: StructNodeTarget | null
  toggleGroup: (groupId: number) => void
  openMove: (t: StructMoveTarget) => void
  openMerge: (t: StructNodeTarget) => void
  openMerges: (t: StructNodeTarget) => void
  closeMove: () => void
  closeMerge: () => void
  closeMerges: () => void
}

/** 구성 보기 UI 상태 — 그룹 펼침과 이동·합치기 Dialog 의 열림 상태(여러 화면이 연다). */
export const useStructUiStore = create<StructUiState>()((set) => ({
  expandedGroups: {},
  move: null,
  merge: null,
  merges: null,
  toggleGroup: (groupId) =>
    set((s) => {
      const next = { ...s.expandedGroups }
      if (next[groupId]) delete next[groupId]
      else next[groupId] = true
      return { expandedGroups: next }
    }),
  openMove: (move) => set({ move }),
  openMerge: (merge) => set({ merge }),
  openMerges: (merges) => set({ merges }),
  closeMove: () => set({ move: null }),
  closeMerge: () => set({ merge: null }),
  closeMerges: () => set({ merges: null }),
}))

