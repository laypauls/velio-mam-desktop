import { useVirtualizer } from "@tanstack/react-virtual"
import { useRef } from "react"
import { useTranslation } from "react-i18next"
import { Badge } from "@/components/ui/badge"
import { Checkbox } from "@/components/ui/checkbox"
import { useFetchNearEnd } from "@/hooks/useFetchNearEnd"
import { formatMonthDayTime } from "@/lib/format"
import type { FailedJobRow, FailureListKind } from "@/lib/ipc-contract"
import { failedCauseText } from "./failedCause"

const ROW_PX = 40
const ROW_GRID = "grid grid-cols-[1.5rem_minmax(0,1fr)_minmax(0,1fr)_5.5rem] items-center gap-2 px-3"

interface Props {
  kind: FailureListKind
  rows: FailedJobRow[]
  selected: ReadonlySet<number>
  onToggle: (assetId: number) => void
  /** 파일명 버튼 — 해당 자산 상세를 연다 */
  onOpen: (assetId: number) => void
  hasNext: boolean
  fetching: boolean
  fetchNext: () => void
}

/** 실패 행 가상 스크롤 목록 — 보이는 행만 DOM 에 둔다. 끝에 가까워지면 다음 페이지를 읽는다. */
export function FailedListRows({ kind, rows, selected, onToggle, onOpen, hasNext, fetching, fetchNext }: Props) {
  const { t } = useTranslation()
  const scrollRef = useRef<HTMLDivElement>(null)
  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => ROW_PX,
    overscan: 8,
    initialRect: { width: 640, height: 320 },
  })
  const items = virtualizer.getVirtualItems()
  useFetchNearEnd(items[items.length - 1]?.index, rows.length, hasNext, fetching, fetchNext)

  return (
    <div className="flex min-h-0 flex-col rounded-lg border border-border">
      <div className={`${ROW_GRID} border-b border-border py-1.5 text-xs text-muted-foreground`}>
        <span aria-hidden="true" />
        <span>{t("status.detail.failedList.colFile")}</span>
        <span>{t("status.detail.failedList.colCause")}</span>
        <span className="text-right">{t("status.detail.failedList.colTime")}</span>
      </div>
      {/* relative: 스크롤 컨테이너 안의 absolute 자손이 바깥 조상 기준으로 배치되지 않게 한다 */}
      <div ref={scrollRef} role="list" aria-label={t("status.detail.failedList.list")} className="relative h-80 overflow-y-auto">
        <div className="relative w-full" style={{ height: virtualizer.getTotalSize() }}>
          {items.map((v) => {
            const r = rows[v.index]
            const name = r.fileName ?? t("status.detail.failedList.unknownFile")
            return (
              <div
                key={r.assetId}
                role="listitem"
                className={`${ROW_GRID} absolute top-0 left-0 w-full border-b border-border text-sm last:border-b-0`}
                style={{ height: v.size, transform: `translateY(${v.start}px)` }}
              >
                <Checkbox aria-label={t("status.detail.failedList.select", { name })} checked={selected.has(r.assetId)} onCheckedChange={() => onToggle(r.assetId)} />
                <span className="flex min-w-0 items-center gap-1.5">
                  <button type="button" className="min-w-0 truncate text-left hover:underline focus-visible:underline focus-visible:outline-none" title={name} onClick={() => onOpen(r.assetId)}>
                    {name}
                  </button>
                  {r.offline && (
                    <Badge variant="outline" className="shrink-0 rounded-sm">
                      {t("status.detail.failedList.offline")}
                    </Badge>
                  )}
                </span>
                <span className="min-w-0 text-xs break-keep text-muted-foreground">{failedCauseText(t, kind, r.code)}</span>
                <span className="text-right text-xs text-muted-foreground tabular-nums">{formatMonthDayTime(r.failedAt)}</span>
              </div>
            )
          })}
        </div>
      </div>
    </div>
  )
}
