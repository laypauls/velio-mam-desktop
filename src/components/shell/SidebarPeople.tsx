import { useVirtualizer } from "@tanstack/react-virtual"
import { UserRoundX } from "lucide-react"
import { useRef, useState } from "react"
import { useTranslation } from "react-i18next"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { DeletePersonDialog } from "@/components/people/DeletePersonDialog"
import { MergePersonDialog } from "@/components/people/MergePersonDialog"
import { PersonFacesDialog, type FacesTarget } from "@/components/people/PersonFacesDialog"
import { PersonListItem } from "@/components/people/PersonListItem"
import { PersonNameDialog } from "@/components/people/PersonNameDialog"
import { usePersons } from "@/hooks/useFaces"
import { useFetchNearEnd } from "@/hooks/useFetchNearEnd"
import { formatNumber } from "@/lib/format"
import { MAX_PERSON_FILTERS, type PersonRow } from "@/lib/ipc-contract-faces"
import { nextPersonIds, personIdsOrUndefined } from "@/lib/personFilter"
import { useSearchStore } from "@/stores"
import { Group } from "./SidebarParts"

const ROW_PX = 44

/** "인물" 섹션 패널 — 인물 목록(자산 수 많은 순, 가상 스크롤·페이지 조회), 이름 찾기, 미분류 얼굴. 선택은 검색 필터 `filters.personIds` 다. 얼굴 인식이 켜져 있을 때만 그려진다. */
export function SidebarPeople() {
  const { t } = useTranslation()
  const personIds = useSearchStore((s) => s.filters.personIds)
  const patchFilters = useSearchStore((s) => s.patchFilters)
  const [text, setText] = useState("")
  const [facesTarget, setFacesTarget] = useState<FacesTarget | null>(null)
  const [renaming, setRenaming] = useState<PersonRow | null>(null)
  const [merging, setMerging] = useState<PersonRow | null>(null)
  const [deleting, setDeleting] = useState<PersonRow | null>(null)
  const q = usePersons(text.trim())
  const persons = q.data?.pages.flatMap((p) => p.items) ?? []
  const unassigned = q.data?.pages[0]?.unassignedFaces ?? 0

  const scrollRef = useRef<HTMLDivElement>(null)
  const virtualizer = useVirtualizer({ count: persons.length, getScrollElement: () => scrollRef.current, estimateSize: () => ROW_PX, overscan: 6, initialRect: { width: 240, height: 480 } })
  const rows = virtualizer.getVirtualItems()
  useFetchNearEnd(rows[rows.length - 1]?.index, persons.length, q.hasNextPage, q.isFetchingNextPage, () => void q.fetchNextPage())

  const onPick = (id: number, additive: boolean) => {
    const next = nextPersonIds(personIds ?? [], id, additive)
    if (next === "limit") toast.info(t("people.filter.limit", { max: MAX_PERSON_FILTERS }))
    else patchFilters({ personIds: personIdsOrUndefined(next) })
  }

  return (
    <Group title={t("people.section")}>
      <Input type="search" value={text} onChange={(e) => setText(e.target.value)} aria-label={t("people.panel.search")} placeholder={t("people.panel.search")} className="h-8 shrink-0" />
      {unassigned > 0 && (
        <Button variant="ghost" size="sm" className="shrink-0 justify-start" onClick={() => setFacesTarget({ personId: null, name: null, faceCount: unassigned })}>
          <UserRoundX aria-hidden="true" />
          <span className="flex-1 text-left">{t("people.panel.unassigned")}</span>
          <span className="text-xs text-muted-foreground tabular-nums">{formatNumber(unassigned)}</span>
        </Button>
      )}
      {q.isError ? (
        <p role="alert" className="px-2 text-xs break-keep text-destructive">
          {t("people.panel.error")}
        </p>
      ) : q.data && persons.length === 0 ? (
        <p className="px-2 text-xs break-keep text-muted-foreground">{t(text.trim() === "" ? "people.panel.empty" : "people.panel.noMatch")}</p>
      ) : (
        // relative: 스크롤 컨테이너 안의 absolute 자손이 바깥 조상 기준으로 배치되지 않게 한다
        <div ref={scrollRef} role="list" aria-label={t("people.panel.list")} className="relative min-h-0 flex-1 overflow-y-auto">
          <div className="relative w-full" style={{ height: virtualizer.getTotalSize() }}>
            {rows.map((row) => {
              const p = persons[row.index]
              return (
                <div key={p.personId} role="listitem" className="absolute top-0 left-0 w-full" style={{ height: row.size, transform: `translateY(${row.start}px)` }}>
                  <PersonListItem
                    person={p}
                    active={personIds?.includes(p.personId) ?? false}
                    onPick={(e) => onPick(p.personId, e.ctrlKey || e.metaKey)}
                    onRename={() => setRenaming(p)}
                    onFaces={() => setFacesTarget({ personId: p.personId, name: p.name, faceCount: p.faceCount })}
                    onMerge={() => setMerging(p)}
                    onDelete={() => setDeleting(p)}
                  />
                </div>
              )
            })}
          </div>
        </div>
      )}
      <PersonFacesDialog target={facesTarget} onOpenChange={(open) => !open && setFacesTarget(null)} />
      <PersonNameDialog person={renaming} onOpenChange={(open) => !open && setRenaming(null)} />
      <MergePersonDialog source={merging} onOpenChange={(open) => !open && setMerging(null)} />
      <DeletePersonDialog person={deleting} onOpenChange={(open) => !open && setDeleting(null)} />
    </Group>
  )
}
