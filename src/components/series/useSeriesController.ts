import { useMemo } from "react"
import type { GalleryScrollController } from "@/components/gallery/useGalleryViewport"
import type { GalleryScroller } from "@/components/gallery/useGalleryScroller"
import type { SearchIndex } from "@/lib/ipc-contract"
import { firstRow, lastRow, rowTop, type SeriesGeometry } from "./seriesGeometry"

interface Args {
  scroller: GalleryScroller
  geo: SeriesGeometry
  /** 첫 글자 구간(`struct_group_series_index`) — 아직 없으면 레일은 위치 핸들만 */
  index: SearchIndex | undefined
  /** 시리즈 수 — 레일은 가상 카드(끝 위치)를 모른다 */
  total: number
}

/**
 * 갤러리 목차 레일(`IndexRail`)이 시리즈 그리드를 읽고 움직이는 창구. 레일은 이 값만 알면 되므로
 * 파일 갤러리와 같은 `GalleryScrollController` 형태(무한 스크롤 모드, 쪽 1개)로 맞춘다.
 */
export function useSeriesController({ scroller, geo, index, total }: Args): GalleryScrollController {
  const starts = useMemo(() => {
    const out = [0]
    for (const s of index?.sections ?? []) out.push(out[out.length - 1] + s.count)
    return out
  }, [index])
  const { offset, maxOffset, scrollTo } = scroller
  const clampItem = (n: number) => Math.max(0, Math.min(total - 1, n))
  const offsetOfItem = (item: number) => (item <= 0 ? 0 : rowTop(geo, Math.floor(item / geo.cols)))
  return {
    mode: "infinite",
    total,
    index,
    fraction: maxOffset > 0 ? offset / maxOffset : 0,
    page: 0,
    pageCount: 1,
    range: [0, total],
    scrollToFraction: (f, o) => scrollTo(Math.min(1, Math.max(0, f)) * maxOffset, o),
    scrollToSection: (i) => scrollTo(offsetOfItem(starts[i] ?? 0), { jump: true }),
    scrollToItem: (item) => scrollTo(offsetOfItem(item), { jump: true }),
    sectionFraction: (i) => (maxOffset > 0 ? Math.min(1, offsetOfItem(starts[i] ?? 0) / maxOffset) : 0),
    firstItem: clampItem(firstRow(geo, offset) * geo.cols),
    lastItem: clampItem((lastRow(geo, offset) + 1) * geo.cols - 1),
    wheel: scroller.handleWheel,
    onScrollActivity: scroller.subscribe,
  }
}
