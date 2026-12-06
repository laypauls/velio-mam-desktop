import { useMemo } from "react"

/** 카드 사이 간격·바깥 여백(px) */
export const SERIES_GAP = 14
export const SERIES_PAD = 16
/** 카드 폭 목표 — 실제 폭은 줄을 꽉 채우게 조정한다 */
const TARGET_CELL = 150
/** 포스터 아래 제목 + 보조 줄 높이 */
const INFO_H = 44
/** 보이는 영역 위아래로 더 그리는 높이(px) */
const OVERSCAN_PX = 320
/** 포스터 비율 2:3 */
const POSTER_RATIO = 1.5

/** 시리즈 카드 격자 배치 — 모든 행이 같은 높이라 위치는 산술로 구한다 */
export interface SeriesGeometry {
  cols: number
  cell: number
  posterH: number
  cardH: number
  rowH: number
  rows: number
  count: number
  contentH: number
  viewportH: number
}

export function seriesGeometry(width: number, viewportH: number, count: number): SeriesGeometry {
  const inner = Math.max(0, width - SERIES_PAD * 2)
  const cols = Math.max(1, Math.round((inner + SERIES_GAP) / (TARGET_CELL + SERIES_GAP)))
  const cell = inner > 0 ? Math.floor(((inner - SERIES_GAP * (cols - 1)) / cols) * 100) / 100 : 0
  const posterH = Math.round(cell * POSTER_RATIO)
  const cardH = posterH + INFO_H
  const rowH = cardH + SERIES_GAP
  const rows = Math.ceil(count / cols)
  const contentH = rows > 0 ? SERIES_PAD * 2 + rows * rowH - SERIES_GAP : 0
  return { cols, cell, posterH, cardH, rowH, rows, count, contentH, viewportH }
}

/** `seriesGeometry` 메모 — 입력이 같으면 같은 객체 */
export function useSeriesGeometry(width: number, viewportH: number, count: number): SeriesGeometry {
  return useMemo(() => seriesGeometry(width, viewportH, count), [width, viewportH, count])
}

/** 행의 위쪽 콘텐츠 y */
export const rowTop = (g: SeriesGeometry, row: number) => SERIES_PAD + row * g.rowH

/** 화면(여유 포함)에 걸친 행 구간 [first, last] — 없으면 null */
export function visibleRows(g: SeriesGeometry, offset: number, overscan = OVERSCAN_PX): [number, number] | null {
  if (g.rows === 0 || g.viewportH <= 0) return null
  const first = Math.max(0, Math.floor((offset - overscan - SERIES_PAD) / g.rowH))
  const last = Math.min(g.rows - 1, Math.floor((offset + g.viewportH + overscan - SERIES_PAD) / g.rowH))
  return last < first ? null : [first, last]
}

/** 실제 보이는 첫 행 (여유 없음) */
export function firstRow(g: SeriesGeometry, offset: number): number {
  return Math.min(Math.max(0, g.rows - 1), Math.max(0, Math.floor((offset - SERIES_PAD) / g.rowH)))
}

/** 마지막으로 (일부라도) 보이는 행 */
export function lastRow(g: SeriesGeometry, offset: number): number {
  return Math.min(Math.max(0, g.rows - 1), Math.max(0, Math.floor((offset + g.viewportH - SERIES_PAD - 1) / g.rowH)))
}

/** 행이 화면에 들어오는 최소 이동 후 오프셋 — 이미 보이면 그대로 */
export function offsetToRevealRow(g: SeriesGeometry, row: number, offset: number): number {
  const top = rowTop(g, row)
  const bottom = top + g.cardH
  if (top < offset) return Math.max(0, top - SERIES_PAD)
  if (bottom > offset + g.viewportH) return bottom - g.viewportH + SERIES_PAD
  return offset
}
