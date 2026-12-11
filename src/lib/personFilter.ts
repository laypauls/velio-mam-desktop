import { MAX_PERSON_FILTERS } from "@/lib/ipc-contract-faces"

/** 빈 목록은 `undefined` — 필터 객체(저장된 검색 JSON 포함)에 `personIds: []` 가 실리지 않게 한다 */
export function personIdsOrUndefined(ids: readonly number[]): number[] | undefined {
  return ids.length > 0 ? [...ids] : undefined
}

/** 인물 선택 규칙 — 클릭 = 그 인물만, Ctrl/⌘+클릭 = 추가(AND, 상한 `MAX_PERSON_FILTERS`), 이미 고른 인물 클릭 = 해제 */
export function nextPersonIds(current: readonly number[], id: number, additive: boolean): number[] | "limit" {
  if (current.includes(id)) return current.filter((x) => x !== id)
  if (!additive) return [id]
  return current.length >= MAX_PERSON_FILTERS ? "limit" : [...current, id]
}
