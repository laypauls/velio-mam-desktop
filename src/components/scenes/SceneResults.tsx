import { useVirtualizer } from "@tanstack/react-virtual"
import { ChevronDown, ChevronUp, Info } from "lucide-react"
import { useEffect, useMemo, useRef, type KeyboardEvent } from "react"
import { useTranslation } from "react-i18next"
import { Button } from "@/components/ui/button"
import { Skeleton } from "@/components/ui/skeleton"
import { useFetchNearEnd } from "@/hooks/useFetchNearEnd"
import { useMoments } from "@/hooks/useMoments"
import { errorKey, isSearchNotReady } from "@/lib/errors"
import type { MomentHit } from "@/lib/ipc-contract-moments"
import { useScenesStore } from "@/stores/scenes"
import { useViewStore } from "@/stores/view"
import { SceneEmpty } from "./SceneEmpty"
import { SceneGroup } from "./SceneGroup"
import { SceneResultsHeader } from "./SceneResultsHeader"
import { SceneRow } from "./SceneRow"
import { buildSceneRows, hitKey, hitOptionId, neighborHit, ROW_HEIGHT, type SceneListRow } from "./sceneRows"
import { useSceneSelection } from "./useSceneSelection"

const FOOTER_HEIGHT = 48
const OVERSCAN = 6

/** 장면 검색 결과 — 파일 묶음 가상 스크롤 목록. 목록 안의 ↑↓ 는 이 목록이 쓴다(`data-own-arrows` — 플레이어 음량 단축키 양보). */
export function SceneResults({ query }: { query: string }) {
  const { t } = useTranslation()
  const q = useMoments()
  const expanded = useScenesStore((s) => s.expanded)
  const toggleExpanded = useScenesStore((s) => s.toggleExpanded)
  const selected = useScenesStore((s) => s.selected)
  const choose = useSceneSelection()
  const listRef = useRef<HTMLDivElement>(null)
  const pages = q.data?.pages
  const rows = useMemo(() => buildSceneRows(pages ?? [], new Set(expanded)), [pages, expanded])
  const hasNext = q.hasNextPage
  const count = rows.length + (hasNext ? 1 : 0)
  const virtualizer = useVirtualizer({
    count,
    getScrollElement: () => listRef.current,
    estimateSize: (i) => (i >= rows.length ? FOOTER_HEIGHT : ROW_HEIGHT[rows[i].kind]),
    getItemKey: (i) => (i >= rows.length ? "footer" : rows[i].key),
    overscan: OVERSCAN,
    initialRect: { width: 800, height: 600 },
  })
  const items = virtualizer.getVirtualItems()
  useFetchNearEnd(items[items.length - 1]?.index, count, hasNext, q.isFetchingNextPage, () => void q.fetchNextPage())
  const selectedKey = selected ? hitKey(selected.assetId, selected.startMs) : null
  const selectedIndex = selectedKey === null ? -1 : rows.findIndex((r) => r.kind === "hit" && r.key === selectedKey)

  // 질의·필터가 바뀌어 새 결과가 오면 맨 위부터 보여 준다
  const firstKey = rows[0]?.key
  useEffect(() => {
    listRef.current?.scrollTo?.({ top: 0 })
  }, [firstKey])

  const onSelect = (hit: MomentHit) => {
    listRef.current?.focus()
    choose(hit)
  }
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.ctrlKey || e.altKey || e.metaKey || e.shiftKey) return
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      const next = neighborHit(rows, selectedKey, e.key === "ArrowDown" ? 1 : -1)
      e.preventDefault()
      if (next?.kind !== "hit") return
      choose(next.hit, e.repeat)
      virtualizer.scrollToIndex(rows.indexOf(next), { align: "auto" })
    } else if (e.key === "Enter" && selected) {
      e.preventDefault()
      useViewStore.getState().setFullscreen(true)
    }
  }

  if (q.isPending && q.fetchStatus !== "idle") {
    return <Skeleton role="status" aria-busy="true" aria-label={t("common.loading")} className="m-4 h-40 flex-1" />
  }
  if (q.isError && !q.data) {
    const notReady = isSearchNotReady(q.error)
    return (
      <div role={notReady ? "status" : "alert"} className="flex h-full flex-col items-center justify-center gap-3 p-8 text-center text-sm">
        <Info aria-hidden="true" className="size-8 text-muted-foreground" />
        <p className="break-keep">{notReady ? t("scenes.notReady") : t(errorKey(q.error))}</p>
        <Button size="sm" variant="outline" onClick={() => void q.refetch()}>
          {t("common.retry")}
        </Button>
      </div>
    )
  }
  const first = pages?.[0]
  if (!first || first.items.length === 0) return <SceneEmpty query={query} />

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <SceneResultsHeader query={query} page={first} />
      {first.degraded === true && (
        <div role="status" className="flex items-center gap-2 border-b border-border bg-muted/40 px-4 py-2 text-sm">
          <Info aria-hidden="true" className="size-4 shrink-0 text-muted-foreground" />
          <span className="break-keep">{t("scenes.degraded")}</span>
        </div>
      )}
      {/* relative: 스크롤 컨테이너 안의 absolute 자손이 바깥 조상 기준으로 배치되지 않게 한다 */}
      <div
        ref={listRef}
        role="listbox"
        tabIndex={0}
        data-own-arrows=""
        aria-label={t("scenes.title")}
        aria-activedescendant={selected && selectedIndex >= 0 ? hitOptionId(selected.assetId, selected.startMs) : undefined}
        onKeyDown={onKeyDown}
        className="relative min-h-0 flex-1 overflow-y-auto outline-none focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:ring-inset"
      >
        <div className="relative w-full" style={{ height: virtualizer.getTotalSize() }}>
          {items.map((v) => (
            <div key={v.key} role="presentation" data-index={v.index} className="absolute top-0 left-0 w-full" style={{ height: v.size, transform: `translateY(${v.start}px)` }}>
              {v.index >= rows.length ? (
                <div className="flex h-full items-center justify-center">
                  <Button size="sm" variant="ghost" disabled={q.isFetchingNextPage} onClick={() => void q.fetchNextPage()}>
                    {t("scenes.results.loadMore")}
                  </Button>
                </div>
              ) : (
                <RowView row={rows[v.index]} selectedKey={selectedKey} onSelect={onSelect} onToggle={toggleExpanded} />
              )}
            </div>
          ))}
        </div>
      </div>
    </div>
  )
}

function RowView({ row, selectedKey, onSelect, onToggle }: { row: SceneListRow; selectedKey: string | null; onSelect: (hit: MomentHit) => void; onToggle: (assetId: number) => void }) {
  const { t } = useTranslation()
  if (row.kind === "group") return <SceneGroup asset={row.asset} hits={row.hits} />
  if (row.kind === "hit") return <SceneRow asset={row.asset} hit={row.hit} selected={row.key === selectedKey} onSelect={onSelect} />
  const Icon = row.expanded ? ChevronUp : ChevronDown
  return (
    <div className="flex h-full items-center border-b border-border pl-6">
      <Button size="xs" variant="ghost" aria-expanded={row.expanded} onClick={() => onToggle(row.assetId)}>
        <Icon aria-hidden="true" />
        {row.expanded ? t("scenes.group.less") : t("scenes.group.more", { count: row.hidden })}
      </Button>
    </div>
  )
}
