import { useState } from "react"
import { useTranslation } from "react-i18next"
import { toast } from "sonner"
import { PersonAvatar } from "@/components/people/PersonAvatar"
import { personName } from "@/components/people/personName"
import { Checkbox } from "@/components/ui/checkbox"
import { Input } from "@/components/ui/input"
import { useFacesEnabled, usePersons } from "@/hooks/useFaces"
import { formatNumber } from "@/lib/format"
import { MAX_PERSON_FILTERS } from "@/lib/ipc-contract-faces"
import { nextPersonIds, personIdsOrUndefined } from "@/lib/personFilter"
import { useSearchStore } from "@/stores"

/** 필터 팝오버의 "인물" 다중 선택 — 고른 인물이 모두 나온 자산(AND). 얼굴 인식이 켜져 있을 때만 보인다 */
export function PersonFilterRow() {
  const { t } = useTranslation()
  const enabled = useFacesEnabled() === true
  const personIds = useSearchStore((s) => s.filters.personIds)
  const patch = useSearchStore((s) => s.patchFilters)
  const [text, setText] = useState("")
  const q = usePersons(text.trim(), enabled)
  if (!enabled) return null
  const persons = q.data?.pages.flatMap((p) => p.items) ?? []

  const toggle = (id: number) => {
    const next = nextPersonIds(personIds ?? [], id, true)
    if (next === "limit") toast.info(t("people.filter.limit", { max: MAX_PERSON_FILTERS }))
    else patch({ personIds: personIdsOrUndefined(next) })
  }

  return (
    <div role="group" aria-label={t("people.filter.label")} className="flex flex-col !items-start gap-1">
      <span className="text-xs font-medium text-muted-foreground">{t("people.filter.label")}</span>
      <Input type="search" value={text} onChange={(e) => setText(e.target.value)} aria-label={t("people.filter.search")} placeholder={t("people.filter.search")} className="h-8" />
      {q.data && persons.length === 0 ? (
        <p className="text-xs break-keep text-muted-foreground">{t(text.trim() === "" ? "people.panel.empty" : "people.panel.noMatch")}</p>
      ) : (
        <ul className="relative flex max-h-40 w-full flex-col overflow-y-auto">
          {persons.map((p) => (
            <li key={p.personId}>
              <label className="flex cursor-pointer items-center gap-2 rounded-md px-1 py-1 text-sm hover:bg-muted">
                <Checkbox checked={personIds?.includes(p.personId) ?? false} onCheckedChange={() => toggle(p.personId)} />
                <PersonAvatar assetId={p.coverAssetId} faceId={p.coverFaceId} className="size-6" />
                <span className="min-w-0 flex-1 truncate">{personName(t, p.name)}</span>
                <span className="text-xs text-muted-foreground tabular-nums">{formatNumber(p.assetCount)}</span>
              </label>
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}
