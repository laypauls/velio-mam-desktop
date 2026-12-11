import { create } from "zustand"

interface PersonLabelState {
  /** 인물 id → 이름(없으면 null). 목록·상세에서 본 인물만 있다 — 이름 조회 command 가 없어 필터 칩 표시용으로 기억한다 */
  names: Record<number, string | null>
  remember: (rows: readonly { personId: number; name: string | null }[]) => void
}

export const usePersonLabels = create<PersonLabelState>()((set) => ({
  names: {},
  remember: (rows) =>
    set((s) => {
      if (rows.every((r) => r.personId in s.names && s.names[r.personId] === r.name)) return s
      return { names: { ...s.names, ...Object.fromEntries(rows.map((r) => [r.personId, r.name])) } }
    }),
}))
