import { useInfiniteQuery, useQuery, useQueryClient } from "@tanstack/react-query"
import { useEffect } from "react"
import { useApi } from "@/lib/api"
import { MAX_PERSON_IDS_PER_CALL, type FacesStatus, type PersonRef } from "@/lib/ipc-contract-faces"
import { dropStalePersonFilters } from "@/lib/dropStalePersonFilters"
import { personIdsOrUndefined } from "@/lib/personFilter"
import { useSearchStore } from "@/stores"
import { usePersonLabels } from "@/stores/personLabels"
import { qk } from "./keys"

export const PERSONS_PAGE = 60
export const FACES_PAGE = 120

/** 얼굴 인식 상태(켜짐·모델·진행) — `faces://progress` 는 `useFacesSync` 가 캐시에 반영한다 */
export function useFacesStatus() {
  const api = useApi()
  return useQuery({ queryKey: qk.facesStatus, queryFn: () => api.facesGetStatus() })
}

/** 켜져 있는가 — 상태를 받기 전·조회 실패는 `undefined`(꺼진 것과 구분해 저장된 섹션을 성급히 되돌리지 않는다) */
export function useFacesEnabled(): boolean | undefined {
  return useFacesStatus().data?.enabled
}

/**
 * 진행률·변경 이벤트를 캐시에 반영한다. 항상 마운트되는 AppShell 에서 한 번 부른다.
 * - `faces://progress`: 상태 캐시의 진행 수·일시정지만 갱신
 * - `faces://changed`: 얼굴 관련 조회를 모두 다시 읽고, 편집·삭제·설정 변경이면 검색 결과도 다시 읽는다(자동 묶기는 제외 — 결과가 계속 흔들리지 않게)
 * 꺼진 것이 확인되면 남아 있는 인물 필터를 뺀다(꺼진 상태에서는 인물 조건을 쓰지 않는다).
 */
export function useFacesSync(): void {
  const api = useApi()
  const qc = useQueryClient()
  const enabled = useFacesEnabled()
  const hasPersonFilter = useSearchStore((s) => (s.filters.personIds?.length ?? 0) > 0)

  useEffect(() => {
    let disposed = false
    const offs: (() => void)[] = []
    const keep = (p: Promise<() => void>) =>
      void p.then((off) => (disposed ? off() : offs.push(off))).catch(() => undefined)
    keep(
      api.onFacesProgress((p) =>
        qc.setQueryData<FacesStatus>(qk.facesStatus, (prev) => (prev ? { ...prev, counts: p.counts, paused: p.paused } : prev)),
      ),
    )
    keep(
      api.onFacesChanged((p) => {
        void qc.invalidateQueries({ queryKey: qk.facesAll })
        if (p.reason !== "auto") void qc.invalidateQueries({ queryKey: qk.search })
      }),
    )
    return () => {
      disposed = true
      offs.forEach((off) => off())
    }
  }, [api, qc])

  useEffect(() => {
    if (enabled === false && hasPersonFilter) useSearchStore.getState().patchFilters({ personIds: personIdsOrUndefined([]) })
  }, [enabled, hasPersonFilter])
}

/** 인물 목록(자산 수 많은 순) — 이름 검색, keyset 페이지. 본 이름은 필터 칩 표시용으로 기억한다 */
export function usePersons(query: string, enabled = true) {
  const api = useApi()
  const remember = usePersonLabels((s) => s.remember)
  return useInfiniteQuery({
    queryKey: qk.persons(query),
    enabled,
    initialPageParam: null as { assetCount: number; personId: number } | null,
    queryFn: async ({ pageParam }) => {
      const page = await api.personsList(query.trim() === "" ? null : query.trim(), pageParam, PERSONS_PAGE)
      remember(page.items)
      return page
    },
    getNextPageParam: (last) => last.nextCursor,
  })
}

/** 인물(또는 미분류 = null)의 얼굴 — faceId 오름차순 keyset 페이지 */
export function usePersonFaces(personId: number | null, enabled = true) {
  const api = useApi()
  return useInfiniteQuery({
    queryKey: qk.personFaces(personId),
    enabled,
    initialPageParam: null as number | null,
    queryFn: ({ pageParam }) => api.personFaces(personId, pageParam, FACES_PAGE),
    getNextPageParam: (last) => last.nextAfter,
  })
}

/** 자산의 얼굴 — 얼굴 인식이 켜져 있을 때만 조회한다 */
export function useAssetFaces(assetId: number, enabled: boolean) {
  const api = useApi()
  const remember = usePersonLabels((s) => s.remember)
  return useQuery({
    queryKey: qk.assetFaces(assetId),
    enabled,
    queryFn: async () => {
      const faces = await api.assetFaces(assetId)
      remember(faces.flatMap((f) => (f.personId === null ? [] : [{ personId: f.personId, name: f.personName }])))
      return faces
    },
  })
}

/** 한 번에 조회하는 인물 id 상한 (`persons_get` 의 상한과 같다) */
const LOOKUP_CHUNK = MAX_PERSON_IDS_PER_CALL

/**
 * 인물 필터의 id 를 `persons_get` 으로 확인한다 — 이름은 칩 표시용 캐시에 넣고, 없는 id(병합·삭제됨)는 필터에서 뺀다.
 * 조회 키가 `faces` 접두라 `faces://changed` 때 다시 조회된다. 조회가 실패하면 id 를 그대로 두고(칩은 "이름 없음 #id") 아무것도 지우지 않는다.
 * 항상 마운트되는 AppShell 에서 한 번 부른다.
 */
export function usePersonFilterSync(): void {
  const api = useApi()
  const enabled = useFacesEnabled() === true
  const ids = useSearchStore((s) => s.filters.personIds)
  const key = [...(ids ?? [])].sort((a, b) => a - b)
  const remember = usePersonLabels((s) => s.remember)
  const q = useQuery({
    queryKey: qk.personRefs(key),
    enabled: enabled && key.length > 0,
    queryFn: async () => {
      const refs: PersonRef[] = []
      for (let i = 0; i < key.length; i += LOOKUP_CHUNK) refs.push(...(await api.personsGet(key.slice(i, i + LOOKUP_CHUNK))))
      return refs
    },
  })
  useEffect(() => {
    if (!q.data || q.isFetching) return
    remember(q.data)
    const found = new Set(q.data.map((r) => r.personId))
    const missing = key.filter((id) => !found.has(id))
    if (missing.length > 0) dropStalePersonFilters(missing)
    // eslint-disable-next-line react-hooks/exhaustive-deps -- key 는 q.data 와 같은 조회에서 온다
  }, [q.data, q.isFetching, remember])
}
