import type { StructSeriesItem } from "@/lib/ipc-contract-plugin"
import type { TmdbNodeMeta } from "@/lib/ipc-tmdb"
import { seriesKey } from "@/hooks/useGroupSeries"
import { SeriesCard, VirtualSeriesCard, type VirtualKind } from "./SeriesCard"
import { SERIES_GAP, SERIES_PAD, rowTop, visibleRows, type SeriesGeometry } from "./seriesGeometry"

/** 가상 카드 — 건수가 있는 첫 구성(`pluginId`/`providerId`)의 "분류되지 않음"·"확인 필요" */
export interface VirtualEntry {
  kind: VirtualKind
  count: number
  pluginId: string
  providerId: string
}

interface Props {
  groupId: number
  geo: SeriesGeometry
  offset: number
  /** 실제 시리즈 수 — 이 위치부터 `virtuals` 가상 카드가 이어진다 */
  total: number
  virtuals: readonly VirtualEntry[]
  itemAt: (pos: number) => StructSeriesItem | undefined
  posters: ReadonlyMap<string, TmdbNodeMeta>
  activePos: number | null
  onOpen: (pos: number) => void
}

/**
 * 오프셋 기준 격자 — 보이는 행(+여유)만 그린다. 모든 행이 같은 높이라 위치는 산술로 구한다.
 * 위치·크기는 가상화 계산값이라 동적 style 이 불가피하다(Tailwind 로 표현 불가) — 갤러리 `VirtualGrid` 와 같다.
 */
export function SeriesGrid({ groupId, geo, offset, total, virtuals, itemAt, posters, activePos, onOpen }: Props) {
  const rows = visibleRows(geo, offset)
  if (geo.cell === 0 || rows === null) return null
  return (
    <div role="presentation" className="relative h-full w-full overflow-hidden">
      {Array.from({ length: rows[1] - rows[0] + 1 }, (_, k) => {
        const row = rows[0] + k
        const first = row * geo.cols
        const count = Math.min(geo.cols, geo.count - first)
        return (
          <div
            key={row}
            role="presentation"
            className="absolute top-0 left-0 flex w-full"
            style={{ height: geo.cardH, gap: SERIES_GAP, paddingInline: SERIES_PAD, transform: `translateY(${rowTop(geo, row) - offset}px)` }}
          >
            {Array.from({ length: count }, (_, c) => {
              const pos = first + c
              const v = pos >= total ? virtuals[pos - total] : undefined
              const item = v ? undefined : itemAt(pos)
              return (
                <div key={pos} role="presentation" className="shrink-0" style={{ width: geo.cell }}>
                  {v ? (
                    <VirtualSeriesCard pos={pos} kind={v.kind} count={v.count} active={pos === activePos} posterH={geo.posterH} onOpen={onOpen} />
                  ) : (
                    <SeriesCard
                      pos={pos}
                      item={item}
                      meta={item ? posters.get(seriesKey(item.pluginId, item.providerId, item.nodeId)) : undefined}
                      active={pos === activePos}
                      posterH={geo.posterH}
                      groupId={groupId}
                      onOpen={onOpen}
                    />
                  )}
                </div>
              )
            })}
          </div>
        )
      })}
    </div>
  )
}
