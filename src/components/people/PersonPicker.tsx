import { useEffect, useState } from "react"
import { useTranslation } from "react-i18next"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { usePersons } from "@/hooks/useFaces"
import { formatNumber } from "@/lib/format"
import type { PersonRow } from "@/lib/ipc-contract-faces"
import { cn } from "@/lib/utils"
import { PersonAvatar } from "./PersonAvatar"
import { personName } from "./personName"

interface Props {
  /** 목록에서 뺄 인물 (이동·병합의 원래 인물) */
  excludeId?: number | null
  selectedId?: number | null
  onPick: (person: PersonRow) => void
}

function useDebounced<T>(value: T, ms: number): T {
  const [v, setV] = useState(value)
  useEffect(() => {
    const id = setTimeout(() => setV(value), ms)
    return () => clearTimeout(id)
  }, [value, ms])
  return v
}

/** 인물 고르기 — 이름 검색 + 자산 수 많은 순 목록(더 보기). 이동·병합 대화상자와 팝오버가 함께 쓴다 */
export function PersonPicker({ excludeId = null, selectedId = null, onPick }: Props) {
  const { t } = useTranslation()
  const [text, setText] = useState("")
  const q = usePersons(useDebounced(text, 200))
  const items = (q.data?.pages.flatMap((p) => p.items) ?? []).filter((p) => p.personId !== excludeId)

  return (
    <div className="flex flex-col gap-2">
      <Input type="search" value={text} onChange={(e) => setText(e.target.value)} aria-label={t("people.picker.search")} placeholder={t("people.picker.search")} className="h-8" />
      {q.isError ? (
        <p role="alert" className="text-xs break-keep text-destructive">
          {t("people.panel.error")}
        </p>
      ) : q.data && items.length === 0 ? (
        <p className="text-xs break-keep text-muted-foreground">{t(text.trim() === "" ? "people.panel.empty" : "people.panel.noMatch")}</p>
      ) : (
        <ul aria-label={t("people.picker.list")} className="relative flex max-h-56 flex-col gap-0.5 overflow-y-auto">
          {items.map((p) => (
            <li key={p.personId}>
              <Button
                type="button"
                variant="ghost"
                aria-pressed={selectedId === p.personId}
                onClick={() => onPick(p)}
                className={cn("h-auto w-full justify-start gap-2 px-2 py-1.5 font-normal", selectedId === p.personId && "bg-accent text-accent-foreground")}
              >
                <PersonAvatar assetId={p.coverAssetId} faceId={p.coverFaceId} />
                <span className="min-w-0 flex-1 truncate text-left">{personName(t, p.name)}</span>
                <span className="text-xs text-muted-foreground tabular-nums">{formatNumber(p.assetCount)}</span>
              </Button>
            </li>
          ))}
        </ul>
      )}
      {q.hasNextPage && (
        <Button type="button" size="xs" variant="outline" disabled={q.isFetchingNextPage} onClick={() => void q.fetchNextPage()} className="self-start">
          {t("people.panel.more")}
        </Button>
      )}
    </div>
  )
}
