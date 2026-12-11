import { Layers } from "lucide-react"
import { useCallback, useEffect, useId, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react"
import { useTranslation } from "react-i18next"
import { EmptyState } from "@/components/gallery/EmptyState"
import { LoadingSkeleton } from "@/components/gallery/GalleryStates"
import { IndexRail } from "@/components/gallery/IndexRail"
import { InlineError } from "@/components/gallery/InlineError"
import { useElementSize } from "@/components/gallery/useElementWidth"
import { useGalleryScroller } from "@/components/gallery/useGalleryScroller"
import { GroupBreadcrumb } from "@/components/groups/GroupBreadcrumb"
import { Button } from "@/components/ui/button"
import { SERIES_BLOCK, useGroupSeriesIndex, useSeriesBlocks, useSeriesPosters } from "@/hooks/useGroupSeries"
import { useSettings } from "@/hooks/useSettings"
import { useGroupStructTrees } from "@/hooks/useStruct"
import type { StructTreeInfo } from "@/lib/ipc-contract-plugin"
import { useSearchStore, useSelectionStore } from "@/stores"
import { seriesOptionId, type VirtualKind } from "./SeriesCard"
import { SeriesGrid, type VirtualEntry } from "./SeriesGrid"
import { firstRow, offsetToRevealRow, useSeriesGeometry, visibleRows } from "./seriesGeometry"
import { useSeriesController } from "./useSeriesController"
import { useStructDragAutoScroll } from "./useStructDragAutoScroll"

/** 그룹 안 구성들의 "분류되지 않음"·"확인 필요" 합계 — 건수가 있는 첫 구성이 클릭 대상이다 */
export function virtualEntries(trees: readonly StructTreeInfo[] | undefined): VirtualEntry[] {
  const out: VirtualEntry[] = []
  for (const kind of ["unclassified", "review"] as const satisfies readonly VirtualKind[]) {
    const withCount = (trees ?? []).filter((x) => x[kind] > 0)
    if (withCount.length > 0) out.push({ kind, count: withCount.reduce((n, x) => n + x[kind], 0), pluginId: withCount[0].pluginId, providerId: withCount[0].providerId })
  }
  return out
}

/** 위치 구간 [first, last] 가 걸친 블록 + 앞뒤 반 블록 선읽기 */
function blocksOf(first: number, last: number, total: number): number[] {
  if (total <= 0 || first >= total) return []
  const from = Math.floor(Math.max(0, first - SERIES_BLOCK / 2) / SERIES_BLOCK)
  const to = Math.floor(Math.min(total - 1, last + SERIES_BLOCK / 2) / SERIES_BLOCK)
  return Array.from({ length: to - from + 1 }, (_, i) => from + i)
}

/**
 * 그룹 보기의 기본 화면 — 시리즈(그룹 안 구성의 1단 노드) 카드 그리드 + 첫 글자 목차 레일.
 * 파일 갤러리와 같은 오프셋 스크롤(`useGalleryScroller`)·레일(`IndexRail`)을 쓰고, 카드 목록은 블록(100개) 단위로 필요한 곳만 받는다.
 * 검색 요청(`search_assets`·`search_index`)은 보내지 않는다 — 시리즈 목록이 따로 있다.
 */
export function SeriesGallery({ groupId }: { groupId: number }) {
  const { t } = useTranslation()
  const settings = useSettings()
  const setView = useSearchStore((s) => s.setView)
  const scrollAreaId = useId()
  const [scrollEl, setScrollEl] = useState<HTMLDivElement | null>(null)
  const { width, height } = useElementSize(scrollEl)
  const trees = useGroupStructTrees(groupId)
  const virtuals = useMemo(() => virtualEntries(trees.data), [trees.data])
  const index = useGroupSeriesIndex(groupId)

  // 화면 근처 블록만 요청한다 — 레일로 빠르게 훑는 동안(isFast)은 멈출 때까지 미룬다
  const [wanted, setWanted] = useState<number[]>([0])
  const blocks = useSeriesBlocks(groupId, wanted)
  const total = blocks.total ?? 0
  const geo = useSeriesGeometry(width, height, total + virtuals.length)
  const scroller = useGalleryScroller({ el: scrollEl, contentH: geo.contentH, viewportH: height })
  useStructDragAutoScroll(scrollEl, scroller.scrollBy)
  const controller = useSeriesController({ scroller, geo, index: index.data, total })
  const rows = visibleRows(geo, scroller.offset)
  const wantedNow = rows ? blocksOf(rows[0] * geo.cols, (rows[1] + 1) * geo.cols - 1, total) : []
  const wantedKey = wantedNow.join(",")
  const { isFast } = scroller
  useEffect(() => {
    if (!isFast()) {
      setWanted(wantedNow)
      return
    }
    const id = setTimeout(() => setWanted(wantedNow), 150)
    return () => clearTimeout(id)
    // wantedNow 는 wantedKey 에서 온다
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [wantedKey, isFast])
  const posters = useSeriesPosters(blocks.loadedItems)

  // 이 화면에 들어오면 파일 갤러리에서 남은 선택을 비운다 (상세 패널·선택 바가 옛 파일을 가리키지 않게)
  useEffect(() => {
    useSelectionStore.getState().clear()
  }, [])

  // 열기 — 시리즈 카드는 그 노드, 가상 카드는 "분류되지 않음"/"확인 필요" (그룹 안 구성 노드 보기)
  const open = (pos: number) => {
    const v = pos >= total ? virtuals[pos - total] : undefined
    if (v) return setView({ kind: "structNode", pluginId: v.pluginId, providerId: v.providerId, node: v.kind, groupId })
    const item = blocks.itemAt(pos)
    if (item) setView({ kind: "structNode", pluginId: item.pluginId, providerId: item.providerId, node: item.nodeId, groupId })
  }
  const openRef = useRef(open)
  openRef.current = open
  const onOpen = useCallback((pos: number) => openRef.current(pos), [])

  // 키보드 — 방향키·Home/End·PageUp/Down 이동, Enter 열기 (포커스는 목록 상자에 두고 활성 카드는 aria-activedescendant 로 알린다)
  const [activePos, setActivePos] = useState<number | null>(null)
  const move = (to: number) => {
    const p = Math.max(0, Math.min(geo.count - 1, to))
    setActivePos(p)
    scroller.scrollTo(offsetToRevealRow(geo, Math.floor(p / geo.cols), scroller.offset), { jump: true })
  }
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (geo.count === 0 || e.ctrlKey || e.metaKey || e.altKey) return
    if (e.key === "Enter") {
      if (activePos === null) return
      e.preventDefault()
      return open(activePos)
    }
    const page = Math.max(1, Math.floor(height / geo.rowH)) * geo.cols
    const delta: Record<string, number | undefined> = { ArrowRight: 1, ArrowLeft: -1, ArrowDown: geo.cols, ArrowUp: -geo.cols, PageDown: page, PageUp: -page }
    const edge = e.key === "Home" ? 0 : e.key === "End" ? geo.count - 1 : null
    if (delta[e.key] === undefined && edge === null) return
    e.preventDefault()
    if (edge !== null) return move(edge)
    // 첫 입력은 화면 맨 위 카드에 놓는다
    move(activePos === null ? firstRow(geo, scroller.offset) * geo.cols : activePos + (delta[e.key] ?? 0))
  }

  const hasItems = geo.count > 0
  let content: ReactNode
  if (blocks.isLoading || (total === 0 && trees.isPending)) content = <LoadingSkeleton width={width} />
  else if (blocks.isError && !hasItems) content = <InlineError error={blocks.error} onRetry={blocks.retry} />
  else if (!hasItems)
    content = (
      <EmptyState
        icon={Layers}
        title={t("series.empty.title")}
        description={t("series.empty.description")}
        action={
          <Button variant="outline" onClick={() => setView({ kind: "group", groupId, mode: "files" })}>
            {t("series.empty.action")}
          </Button>
        }
      />
    )
  else
    content = <SeriesGrid groupId={groupId} geo={geo} offset={scroller.offset} total={total} virtuals={virtuals} itemAt={blocks.itemAt} posters={posters} activePos={activePos} onOpen={onOpen} />

  return (
    <section aria-label={t("series.section")} className="relative flex min-h-0 min-w-0 flex-1 flex-col">
      <GroupBreadcrumb seriesCount={blocks.total} />
      {blocks.isError && hasItems && <InlineError error={blocks.error} onRetry={blocks.retry} />}
      <div className="flex min-h-0 flex-1">
        {/* 네이티브 스크롤바 없음 — 오프셋을 직접 관리한다(휠·키보드·레일). 파일 갤러리와 같다 */}
        <div
          ref={setScrollEl}
          id={scrollAreaId}
          tabIndex={0}
          onKeyDown={onKeyDown}
          role={hasItems ? "listbox" : undefined}
          aria-label={hasItems ? t("series.label") : t("series.section")}
          aria-activedescendant={hasItems && activePos !== null ? seriesOptionId(activePos) : undefined}
          className="relative min-h-0 min-w-0 flex-1 overflow-hidden outline-none"
        >
          {content}
        </div>
        {total > 0 && <IndexRail controller={controller} mode={settings.data?.indexRail ?? "always"} pageSize={SERIES_BLOCK} scrollAreaId={scrollAreaId} />}
      </div>
    </section>
  )
}
