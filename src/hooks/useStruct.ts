import { useInfiniteQuery, useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query"
import { useEffect, useMemo } from "react"
import { useApi } from "@/lib/api"
import { onPluginChanged } from "@/lib/ipc-plugin"
import type { StructAssetInfo, StructTreeInfo } from "@/lib/ipc-contract-plugin"
import { useSearchStore } from "@/stores"
import { AssetInfoBatcher } from "./structAssetBatch"
import { qk } from "./keys"

/** 트리에서 한 번에 받는 자식 노드 수 (백엔드 상한 500) */
export const STRUCT_CHILDREN_PAGE = 100

/** 활성·정상 플러그인의 구성(트리) 목록 — 건수는 숨김 폴더 제외 값이다. 구성이 없으면 빈 배열. */
export function useStructTrees() {
  const api = useApi()
  return useQuery({ queryKey: qk.struct.trees, queryFn: () => api.structTrees(), retry: false })
}

/** 한 라이브러리 그룹 안의 구성 목록 — 건수는 그 그룹의 연결 폴더 안 값(`rootCount` 합 = 사이드바 시리즈 수). `groupId` 가 null 이면 조회하지 않는다. */
export function useGroupStructTrees(groupId: number | null) {
  const api = useApi()
  return useQuery({
    queryKey: groupId === null ? ["struct", "trees", "group", "off"] : qk.struct.groupTrees(groupId),
    queryFn: () => api.structTrees(groupId as number),
    enabled: groupId !== null,
    retry: false,
  })
}

/** 자식 노드 — 펼칠 때만 조회(`enabled`)하고 `limit` 단위로 이어 받는다 (지연 로딩). `groupId` 가 있으면 그 그룹 안 노드. */
export function useStructChildren(pluginId: string, providerId: string, nodeId: number | null, enabled: boolean, groupId?: number) {
  const api = useApi()
  return useInfiniteQuery({
    queryKey: groupId === undefined ? qk.struct.children(pluginId, providerId, nodeId) : qk.struct.groupChildren(pluginId, providerId, groupId, nodeId),
    queryFn: ({ pageParam }) => api.structChildren(pluginId, providerId, nodeId, pageParam, STRUCT_CHILDREN_PAGE, groupId),
    initialPageParam: null as string | null,
    getNextPageParam: (last) => last.nextCursor,
    enabled,
    retry: false,
  })
}

/** 노드 경로·건수 — 머리글 경로 표시와 보기 보호(`useViewGuards`)가 쓴다. 숫자 노드가 아니면 조회하지 않는다. */
export function useStructNodePath(pluginId: string | null, providerId: string | null, nodeId: number | null, groupId?: number) {
  const api = useApi()
  const enabled = pluginId !== null && providerId !== null && nodeId !== null
  let queryKey: readonly unknown[] = ["struct", "path", "off"]
  if (enabled) queryKey = groupId === undefined ? qk.struct.path(pluginId, providerId, nodeId) : qk.struct.groupPath(pluginId, providerId, groupId, nodeId)
  return useQuery({
    queryKey,
    queryFn: () => api.structNodePath(pluginId as string, providerId as string, nodeId as number, groupId),
    enabled,
    retry: false,
  })
}

/** Dialog 의 노드 검색 — 같은 구성 안에서 제목으로 찾는다 (최대 50건). */
export function useStructFindNodes(pluginId: string, providerId: string, query: string, enabled: boolean) {
  const api = useApi()
  return useQuery({
    queryKey: qk.struct.find(pluginId, providerId, query),
    queryFn: () => api.structFindNodes(pluginId, providerId, query, 50),
    enabled,
    retry: false,
  })
}

/** 이 노드로 합쳐진 원래 노드 목록 */
export function useStructMerges(pluginId: string, providerId: string, nodeId: number, enabled: boolean) {
  const api = useApi()
  return useQuery({
    queryKey: qk.struct.merges(pluginId, providerId, nodeId),
    queryFn: () => api.structNodeMerges(pluginId, providerId, nodeId),
    enabled,
    retry: false,
  })
}

/** 구성 보기 중인 구성 `(pluginId, providerId)` — 아니면 null */
export function useCurrentStruct(): { pluginId: string; providerId: string } | null {
  const view = useSearchStore((s) => s.view)
  return view.kind === "structNode" ? { pluginId: view.pluginId, providerId: view.providerId } : null
}

const batchers = new WeakMap<QueryClient, Map<string, AssetInfoBatcher>>()

/**
 * 카드 보조 표시(label)·제안 경로 — 보이는 카드의 요청을 16ms 단위로 모아 `struct_asset_info` 1회(≤200개)로 받는다.
 * 구성 보기가 아니면(`struct` = null) 조회하지 않는다. 소속이 없는 자산은 null.
 */
export function useStructAssetInfo(struct: { pluginId: string; providerId: string } | null, assetId: number): StructAssetInfo | null | undefined {
  const api = useApi()
  const qc = useQueryClient()
  const pluginId = struct?.pluginId ?? ""
  const providerId = struct?.providerId ?? ""
  const batcher = useMemo(() => {
    let perClient = batchers.get(qc)
    if (!perClient) {
      perClient = new Map()
      batchers.set(qc, perClient)
    }
    const key = `${pluginId}/${providerId}`
    let b = perClient.get(key)
    if (!b) {
      b = new AssetInfoBatcher((ids) => api.structAssetInfo(pluginId, providerId, ids))
      perClient.set(key, b)
    }
    return b
  }, [qc, api, pluginId, providerId])
  const q = useQuery({
    queryKey: qk.struct.asset(pluginId, providerId, assetId),
    queryFn: () => batcher.load(assetId),
    enabled: struct !== null,
    staleTime: 60_000,
    retry: false,
  })
  return q.data
}

/** 한 구성의 조회 캐시를 비운다 (트리 목록 + 자식·경로·합침·카드 정보) */
export function invalidateStruct(qc: QueryClient, pluginId: string, providerId: string): void {
  void qc.invalidateQueries({ queryKey: qk.struct.trees })
  void qc.invalidateQueries({ queryKey: qk.struct.series })
  void qc.invalidateQueries({ queryKey: qk.struct.tree(pluginId, providerId) })
}

/**
 * 앱 전체에서 한 번만 마운트한다(AppShell).
 * - `plugin://struct-changed` → 그 구성의 트리 조회를 무효화하고, 지금 그 구성을 보고 있으면 갤러리 질의를 "오래됨"으로만 표시한다(세대 변경으로 다시 받는다)
 * - `plugin://changed` → 구성 조회 전체·동봉 목록 무효화 (설치·켜기/끄기·권한 변경이 트리 목록을 바꾼다)
 */
export function useStructSync(): void {
  const api = useApi()
  const qc = useQueryClient()
  useEffect(() => {
    let disposed = false
    const offs: (() => void)[] = []
    const keep = (p: Promise<() => void>) =>
      p
        .then((fn) => {
          if (disposed) fn()
          else offs.push(fn)
        })
        .catch(() => undefined) // 이벤트 채널이 없는 환경(웹 미리보기) — 조회 때·변경 때 다시 받는다
    keep(
      api.onStructChanged((c) => {
        invalidateStruct(qc, c.pluginId, c.providerId)
        const view = useSearchStore.getState().view
        if (view.kind !== "structNode" || view.pluginId !== c.pluginId) return
        // "분류되지 않음"은 excludedBy 의 다른 구성 결과에 의존한다 — 트리 정보를 모르면 안전하게 오래됨 표시
        const tree = qc.getQueryData<StructTreeInfo[]>(qk.struct.trees)?.find((x) => x.pluginId === view.pluginId && x.providerId === view.providerId)
        const dependsOnOther = view.node === "unclassified" && (tree === undefined || (tree.excludedBy ?? []).some((x) => x.providerId === c.providerId))
        if (view.providerId === c.providerId || dependsOnOther) void qc.invalidateQueries({ queryKey: qk.search, refetchType: "none" })
      }),
    )
    keep(
      onPluginChanged(() => {
        void qc.invalidateQueries({ queryKey: qk.struct.all })
        void qc.invalidateQueries({ queryKey: qk.bundledPlugins })
        void qc.invalidateQueries({ queryKey: qk.plugins }) // 그룹 안내(적용 범위 밖 폴더)가 읽는 목록
      }),
    )
    return () => {
      disposed = true
      for (const off of offs) off()
    }
  }, [api, qc])
}
