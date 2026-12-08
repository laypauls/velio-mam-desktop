import { useQuery, useQueries, useQueryClient } from "@tanstack/react-query"
import { useEffect, useMemo } from "react"
import { useApi } from "@/lib/api"
import type { SearchIndex } from "@/lib/ipc-contract"
import { tmdbEnrichment } from "@/lib/enrichment"
import { STRUCT_SERIES_MAX_LIMIT, type StructSeriesItem } from "@/lib/ipc-contract-plugin"
import { onTmdbChanged, tmdbNodeMeta, type TmdbNodeMeta } from "@/lib/ipc-tmdb"
import { qk } from "./keys"

/** 시리즈 목록을 받는 블록 크기 — 백엔드 상한(200) 이하 */
export const SERIES_BLOCK = Math.min(100, STRUCT_SERIES_MAX_LIMIT)

/**
 * 블록 시작 위치의 커서. 목록은 위치 기반 커서(`sr1:<위치>`)라 레일 이동 때 앞 블록을 건너뛰고 받을 수 있다
 * (0 블록은 커서 없이). 형식을 바꾸면 백엔드 픽스처(`structSeriesPage`)와 함께 갱신한다.
 */
export function seriesCursor(block: number): string | null {
  return block <= 0 ? null : `sr1:${block * SERIES_BLOCK}`
}

/** 그룹 시리즈의 첫 글자 구간 — 레일 목차 */
export function useGroupSeriesIndex(groupId: number) {
  const api = useApi()
  return useQuery({ queryKey: qk.struct.groupSeriesIndex(groupId), queryFn: (): Promise<SearchIndex> => api.structGroupSeriesIndex(groupId), retry: false })
}

/** 노드 메타 맵 키 */
export const seriesKey = (pluginId: string, providerId: string, nodeId: number) => `${pluginId}/${providerId}/${nodeId}`

/**
 * 화면에 필요한 블록(`wanted`, 0 블록은 항상 — 총계)만 받는다. 전체 목록을 메모리에 올리지 않고,
 * `itemAt(위치)` 는 받은 블록 안의 항목만 돌려준다(없으면 undefined = 스켈레톤).
 */
export function useSeriesBlocks(groupId: number, wanted: readonly number[]) {
  const api = useApi()
  const key = wanted.join(",")
  const blocks = useMemo(() => [...new Set([0, ...wanted])].sort((a, b) => a - b), [key]) // eslint-disable-line react-hooks/exhaustive-deps
  const results = useQueries({
    queries: blocks.map((b) => ({
      queryKey: qk.struct.groupSeriesBlock(groupId, b),
      queryFn: () => api.structGroupSeries(groupId, seriesCursor(b), SERIES_BLOCK),
      retry: false,
    })),
  })
  const first = results[0]
  const byBlock = new Map<number, readonly StructSeriesItem[]>()
  blocks.forEach((b, i) => {
    const data = results[i].data
    if (data) byBlock.set(b, data.items)
  })
  const itemAt = (pos: number): StructSeriesItem | undefined => byBlock.get(Math.floor(pos / SERIES_BLOCK))?.[pos % SERIES_BLOCK]
  return {
    total: first.data?.total,
    isLoading: first.isPending,
    isError: first.isError,
    error: first.error,
    retry: () => void first.refetch(),
    itemAt,
    /** 화면 근처로 요청한(`wanted`) 블록 중 받은 것의 항목 — 포스터 조회 대상 (항상 받는 0 블록은 요청했을 때만) */
    loadedItems: [...new Set(wanted)].map((b) => byBlock.get(b) ?? []),
  }
}

/**
 * TMDB 보강이 붙은 구성(`enrichments` 에 tmdb 항목)의 포스터 메타 — 받아 둔 블록마다·구성마다 `tmdb_node_meta` 1회(노드 소유자 id).
 * 이미지 URL 은 보강 플러그인 id 로 만든다(`SeriesCard`). 보강이 없으면 조회하지 않는다.
 * 블록이 화면 근처일 때만 불러온 것이라 화면 밖 노드는 조회하지 않는다. `tmdb://changed` 로 무효화한다.
 */
export function useSeriesPosters(blocks: readonly (readonly StructSeriesItem[])[]): Map<string, TmdbNodeMeta> {
  const qc = useQueryClient()
  useEffect(() => {
    let disposed = false
    let off: (() => void) | null = null
    onTmdbChanged((c) => void qc.invalidateQueries({ queryKey: qk.tmdb.plugin(c.pluginId) }))
      .then((fn) => {
        if (disposed) fn()
        else off = fn
      })
      .catch(() => undefined) // 이벤트 채널이 없는 환경(웹 미리보기)
    return () => {
      disposed = true
      off?.()
    }
  }, [qc])
  const groups: { pluginId: string; providerId: string; ids: number[] }[] = []
  for (const items of blocks) {
    const per = new Map<string, { pluginId: string; providerId: string; ids: number[] }>()
    for (const it of items) {
      if (tmdbEnrichment(it.enrichments) === null) continue
      const k = `${it.pluginId}/${it.providerId}`
      const g = per.get(k) ?? { pluginId: it.pluginId, providerId: it.providerId, ids: [] }
      g.ids.push(it.nodeId)
      per.set(k, g)
    }
    groups.push(...per.values())
  }
  const results = useQueries({
    queries: groups.map((g) => ({
      queryKey: qk.tmdb.nodeMeta(g.pluginId, g.providerId, g.ids),
      queryFn: () => tmdbNodeMeta(g.pluginId, g.providerId, g.ids),
      staleTime: 30_000,
      retry: false,
    })),
  })
  const out = new Map<string, TmdbNodeMeta>()
  groups.forEach((g, i) => {
    for (const m of results[i].data ?? []) out.set(seriesKey(g.pluginId, g.providerId, m.nodeId), m)
  })
  return out
}
