import { UserRound, X } from "lucide-react"
import { useTranslation } from "react-i18next"
import { personIdsOrUndefined } from "@/lib/personFilter"
import { useSearchStore } from "@/stores"
import { usePersonLabels } from "@/stores/personLabels"

/** 검색창 안의 선택된 인물 칩 — 태그 칩(`SearchTagChips`)과 같은 모양, `filters.personIds`(AND). 이름을 모르는 인물(저장된 검색 등)은 "이름 없음 #id" */
export function SearchPersonChips() {
  const { t } = useTranslation()
  const personIds = useSearchStore((s) => s.filters.personIds)
  const patchFilters = useSearchStore((s) => s.patchFilters)
  const names = usePersonLabels((s) => s.names)
  if (!personIds || personIds.length === 0) return null
  return (
    <ul aria-label={t("people.filter.chips")} className="scrollbar-hidden relative flex max-w-[60%] shrink-0 items-center gap-1 overflow-x-auto">
      {personIds.map((id) => {
        const known = id in names
        const name = names[id]?.trim() ? names[id] : known ? t("people.unnamed") : t("people.unnamedNumbered", { id })
        return (
          <li key={id} className="flex shrink-0 items-center gap-0.5 rounded-sm bg-secondary py-0.5 pr-0.5 pl-1.5 text-xs break-keep text-secondary-foreground">
            <UserRound aria-hidden="true" className="size-3" />
            <span>{name}</span>
            <button
              type="button"
              aria-label={t("people.filter.remove", { name })}
              onClick={() => patchFilters({ personIds: personIdsOrUndefined(personIds.filter((x) => x !== id)) })}
              className="rounded-sm p-0.5 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:outline-none"
            >
              <X aria-hidden="true" className="size-3" />
            </button>
          </li>
        )
      })}
    </ul>
  )
}
