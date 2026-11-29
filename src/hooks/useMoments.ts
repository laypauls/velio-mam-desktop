import { keepPreviousData, useInfiniteQuery, useQuery, useQueryClient } from "@tanstack/react-query"
import { useEffect, useMemo } from "react"
import { useApi } from "@/lib/api"
import { isCommandError, isSearchNotReady } from "@/lib/errors"
import type { MomentCoverageRequest, MomentSearchRequest } from "@/lib/ipc-contract-moments"
import { useScenesStore } from "@/stores/scenes"
import { qk } from "./keys"

/** 페이지당 파일 묶음 수 (서버 1..=100) */
export const MOMENT_PAGE_FILES = 30
/** 준비 중(`index_not_ready`) 재시도 주기 */
export const MOMENT_RETRY_MS = 3000

/** 장면 검색 화면의 현재 조건으로 만든 요청 — 커서 제외. `mode` 는 항상 생략(키워드) */
export function useMomentRequest(): Omit<MomentSearchRequest, "cursor"> {
  const query = useScenesStore((s) => s.query)
  const media = useScenesStore((s) => s.media)
  const excluded = useScenesStore((s) => s.excludedFolderIds)
  const filters = useScenesStore((s) => s.filters)
  const momentMinMs = useScenesStore((s) => s.momentMinMs)
  const momentMaxMs = useScenesStore((s) => s.momentMaxMs)
  const sort = useScenesStore((s) => s.sort)
  return useMemo(
    () => ({ query, scope: { media, excludedFolderIds: excluded }, filters, sort, momentMinMs, momentMaxMs, limit: MOMENT_PAGE_FILES }),
    [query, media, excluded, filters, momentMinMs, momentMaxMs, sort]
  )
}

/**
 * 장면 검색 — 파일 묶음 단위 무한 조회. 빈 질의는 요청하지 않는다(시작 화면).
 * 다음 페이지가 낡은 커서(`invalid_input`)로 거부되면 쿼리를 리셋해 첫 페이지부터 다시 읽는다. 색인 준비 중이면 주기적으로 다시 시도한다.
 */
export function useMoments() {
  const api = useApi()
  const qc = useQueryClient()
  const req = useMomentRequest()
  const key = qk.moments(req)
  const q = useInfiniteQuery({
    queryKey: key,
    queryFn: ({ pageParam }) => api.searchMoments({ ...req, cursor: pageParam }),
    initialPageParam: null as string | null,
    getNextPageParam: (last) => last.nextCursor,
    enabled: req.query !== "",
    placeholderData: keepPreviousData,
    // 코어가 판정한 오류(낡은 커서·준비 중 등)는 다시 해도 같다 — 일시적 실패(IPC 끊김)만 재시도한다
    retry: (count, e) => !isCommandError(e) && count < 2,
    refetchInterval: (query) => (isSearchNotReady(query.state.error) ? MOMENT_RETRY_MS : false),
  })
  // 다음 페이지를 읽다가, 또는 색인 재구축 뒤 무효화로 여러 페이지를 다시 읽다가 낡은 커서로 거부되면 첫 페이지부터 다시 읽는다
  const staleCursor = (q.isFetchNextPageError || q.isRefetchError) && isCommandError(q.error) && q.error.code === "invalid_input"
  useEffect(() => {
    if (staleCursor) void qc.resetQueries({ queryKey: key, exact: true })
  }, [staleCursor, qc, key])
  return q
}

/** 같은 범위의 "자막 있음 / 전체" — 질의와 무관 */
export function useMomentCoverage() {
  const api = useApi()
  const media = useScenesStore((s) => s.media)
  const excluded = useScenesStore((s) => s.excludedFolderIds)
  const filters = useScenesStore((s) => s.filters)
  const req: MomentCoverageRequest = useMemo(() => ({ scope: { media, excludedFolderIds: excluded }, filters }), [media, excluded, filters])
  return useQuery({ queryKey: qk.momentCoverage(req.scope, req.filters), queryFn: () => api.momentCoverage(req), placeholderData: keepPreviousData })
}
