import { useMutation, useQueries, useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query"
import { useEffect, useState } from "react"
import { onStructChanged } from "@/lib/ipc-plugin"
import {
  onTmdbChanged,
  tmdbCheckKey,
  tmdbClearCache,
  tmdbNodeDetail,
  tmdbNodeMeta,
  tmdbOpenPage,
  tmdbResetLink,
  tmdbRetryFailed,
  tmdbSearch,
  tmdbSetConsent,
  tmdbSetLink,
  tmdbStatus,
  type TmdbLinkTarget,
  type TmdbNodeMeta,
} from "@/lib/ipc-tmdb"
import { qk } from "./keys"

/** 이벤트 채널이 없는 환경(웹 미리보기)·해제 경합을 무시하며 구독을 유지한다 */
function subscribe(listen: Promise<() => void>[]): () => void {
  let disposed = false
  const offs: (() => void)[] = []
  for (const p of listen) {
    p.then((fn) => {
      if (disposed) fn()
      else offs.push(fn)
    }).catch(() => undefined)
  }
  return () => {
    disposed = true
    for (const off of offs) off()
  }
}

/** `tmdb://changed` → 그 플러그인의 모든 TMDB 조회를 무효화한다 */
function useTmdbChanged(pluginId: string, enabled: boolean): void {
  const qc = useQueryClient()
  useEffect(() => {
    if (!enabled) return
    return subscribe([
      onTmdbChanged((c) => {
        if (c.pluginId === pluginId) void qc.invalidateQueries({ queryKey: qk.tmdb.plugin(pluginId) })
      }),
    ])
  }, [qc, pluginId, enabled])
}

/** 동의·키·네트워크·집계·캐시 상태. `enabled` = 플러그인이 `meta.tmdb` 를 선언했을 때만 조회한다 */
export function useTmdbStatus(pluginId: string, enabled: boolean) {
  useTmdbChanged(pluginId, enabled)
  return useQuery({ queryKey: qk.tmdb.status(pluginId), queryFn: () => tmdbStatus(pluginId), enabled, refetchOnWindowFocus: true, staleTime: 0, retry: false })
}

/**
 * 트리 노드 메타 — 보이는 페이지(자식 목록 한 페이지, ≤500개)마다 `tmdb_node_meta` 1회. 페이지 단위 키라 다음 페이지를 받아도 앞 페이지는 다시 조회하지 않는다.
 * `plugin://struct-changed`(노드 추가·삭제·합침)와 `tmdb://changed` 로 무효화한다.
 */
export function useTmdbNodeMetaPages(pluginId: string, providerId: string, pages: readonly (readonly number[])[], enabled: boolean): Map<number, TmdbNodeMeta> {
  const qc = useQueryClient()
  useEffect(() => {
    if (!enabled) return
    return subscribe([
      onTmdbChanged((c) => {
        if (c.pluginId === pluginId) void qc.invalidateQueries({ queryKey: qk.tmdb.nodeMetaAll(pluginId, providerId) })
      }),
      onStructChanged((c) => {
        if (c.pluginId === pluginId && c.providerId === providerId) void qc.invalidateQueries({ queryKey: qk.tmdb.nodeMetaAll(pluginId, providerId) })
      }),
    ])
  }, [qc, pluginId, providerId, enabled])
  const results = useQueries({
    queries: pages.map((ids) => ({
      queryKey: qk.tmdb.nodeMeta(pluginId, providerId, ids),
      queryFn: () => tmdbNodeMeta(pluginId, providerId, [...ids]),
      enabled: enabled && ids.length > 0,
      staleTime: 30_000,
      retry: false,
    })),
  })
  // 노드 수백 개 규모 — 렌더마다 만들어도 가볍다(페이지 수가 가변이라 useMemo 의존 배열을 쓸 수 없다)
  return new Map(results.flatMap((r) => r.data ?? []).map((m) => [m.nodeId, m] as const))
}

/** 노드 상세(헤더) — 구성 노드를 골랐을 때만 */
export function useTmdbNodeDetail(pluginId: string, providerId: string, nodeId: number | null, enabled: boolean) {
  useTmdbChanged(pluginId, enabled && nodeId !== null)
  const on = enabled && nodeId !== null
  const qc = useQueryClient()
  useEffect(() => {
    if (!on) return
    return subscribe([
      onStructChanged((c) => {
        if (c.pluginId === pluginId && c.providerId === providerId) void qc.invalidateQueries({ queryKey: qk.tmdb.plugin(pluginId) })
      }),
    ])
  }, [qc, pluginId, providerId, on])
  return useQuery({
    queryKey: qk.tmdb.detail(pluginId, providerId, nodeId ?? 0),
    queryFn: () => tmdbNodeDetail(pluginId, providerId, nodeId as number),
    enabled: on,
    staleTime: 30_000,
    retry: false,
  })
}

/** 변경이 TMDB 조회 전체에 영향을 주는 mutation 들이 공유 — 한 플러그인의 접두를 무효화 */
function refreshTmdb(qc: QueryClient, pluginId: string): Promise<void> {
  return qc.invalidateQueries({ queryKey: qk.tmdb.plugin(pluginId) })
}

export function useTmdbSetConsent(pluginId: string) {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (given: boolean) => tmdbSetConsent(pluginId, given),
    onSuccess: (status) => {
      qc.setQueryData(qk.tmdb.status(pluginId), status)
      return refreshTmdb(qc, pluginId)
    },
  })
}

export function useTmdbCheckKey(pluginId: string) {
  const qc = useQueryClient()
  return useMutation({ mutationFn: () => tmdbCheckKey(pluginId), onSettled: () => qc.invalidateQueries({ queryKey: qk.tmdb.status(pluginId) }) })
}

export function useTmdbClearCache(pluginId: string) {
  const qc = useQueryClient()
  return useMutation({ mutationFn: () => tmdbClearCache(pluginId), onSuccess: () => refreshTmdb(qc, pluginId) })
}

export function useTmdbRetryFailed(pluginId: string) {
  const qc = useQueryClient()
  return useMutation({ mutationFn: () => tmdbRetryFailed(pluginId), onSuccess: () => refreshTmdb(qc, pluginId) })
}

/** 연결 변경 Dialog 의 검색 — 사용자가 버튼을 눌렀을 때만(캐시 없는 mutation) */
export function useTmdbSearch(pluginId: string) {
  return useMutation({ mutationFn: (v: { query: string }) => tmdbSearch(pluginId, v.query) })
}

export function useTmdbSetLink(pluginId: string, providerId: string) {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (v: { nodeId: number; target: TmdbLinkTarget | null }) => tmdbSetLink(pluginId, providerId, v.nodeId, v.target),
    onSuccess: () => refreshTmdb(qc, pluginId),
  })
}

export function useTmdbResetLink(pluginId: string, providerId: string) {
  const qc = useQueryClient()
  return useMutation({ mutationFn: (nodeId: number) => tmdbResetLink(pluginId, providerId, nodeId), onSuccess: () => refreshTmdb(qc, pluginId) })
}

export function useTmdbOpenPage(pluginId: string, providerId: string) {
  return useMutation({ mutationFn: (nodeId: number) => tmdbOpenPage(pluginId, providerId, nodeId) })
}

/**
 * 켜기 토글 흐름 — `meta.tmdb` 플러그인은 TMDB 전송 동의가 없으면 동의 AlertDialog 를 먼저 띄운다.
 * 동의하면 저장한 뒤 `proceed`(기존 권한 동의 흐름 → 켜기)를 부른다. 취소·실패면 켜기를 부르지 않는다. 끄기는 묻지 않는다.
 * 상태를 아직 모르면(조회 중·실패) 동의 없음으로 보고 묻는다 — 동의 전에 켜지는 쪽으로 틀리지 않는다.
 */
export function useTmdbEnableGate(pluginId: string, metaTmdb: boolean, given: boolean | undefined, proceed: (enabled: boolean) => void) {
  const [open, setOpen] = useState(false)
  const consent = useTmdbSetConsent(pluginId)
  return {
    open,
    pending: consent.isPending,
    error: consent.isError ? consent.error : null,
    request: (enabled: boolean) => {
      if (enabled && metaTmdb && given !== true) setOpen(true)
      else proceed(enabled)
    },
    confirm: () =>
      consent.mutate(true, {
        onSuccess: () => {
          setOpen(false)
          proceed(true)
        },
      }),
    cancel: () => {
      consent.reset()
      setOpen(false)
    },
  }
}
