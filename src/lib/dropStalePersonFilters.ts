import { toast } from "sonner"
import i18n from "@/i18n"
import { personIdsOrUndefined } from "@/lib/personFilter"
import { useSearchStore } from "@/stores"

/**
 * 사라진 인물(병합된 원본·일괄 삭제)을 쓰는 인물 필터를 뺀다. `replacement` 가 있으면(병합 대상) 빠진 자리에 넣는다.
 * 인물 이름·존재를 조회하는 command 가 없어 호출부가 아는 id 만 처리한다. 뺀 경우 안내하고, 뺀 인물 수를 돌려준다.
 */
export function dropStalePersonFilters(removed: readonly number[], replacement?: number): number {
  const { filters, patchFilters } = useSearchStore.getState()
  const current = filters.personIds ?? []
  const kept = current.filter((id) => !removed.includes(id))
  const dropped = current.length - kept.length
  if (dropped === 0) return 0
  const next = replacement !== undefined && !kept.includes(replacement) ? [...kept, replacement] : kept
  patchFilters({ personIds: personIdsOrUndefined(next) })
  if (replacement === undefined) toast.info(i18n.t("people.filter.dropped", { count: dropped }))
  return dropped
}
