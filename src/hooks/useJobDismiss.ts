import { useInfiniteQuery, useMutation, useQueryClient } from "@tanstack/react-query"
import { useTranslation } from "react-i18next"
import { toast } from "sonner"
import { useApi } from "@/lib/api"
import { errorKey } from "@/lib/errors"
import { formatNumber } from "@/lib/format"
import type { CancelKind, FailureListKind } from "@/lib/ipc-contract"
import { qk } from "./keys"

/** 실패 목록 한 페이지 크기 (command 상한 500 이하) */
export const FAILED_PAGE = 100

/** 대기 작업 삭제 (`jobs_cancel_pending`). 반환된 요약을 `qk.jobs` 에 바로 넣는다. 실행 중인 작업은 건드리지 않는다. */
export function useCancelPending() {
  const { t } = useTranslation()
  const api = useApi()
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (kind: CancelKind) => api.jobsCancelPending(kind),
    onSuccess: (r) => {
      qc.setQueryData(qk.jobs, r.summary)
      if (r.removed === 0) toast.info(t("status.detail.cancel.doneNone"))
      else toast.success(t("status.detail.cancel.done", { count: formatNumber(r.removed) }))
    },
    onError: (e) => toast.error(t(errorKey(e))),
  })
}

/** 실패 자산 목록 — assetId keyset 커서 페이지 조회. 대화상자가 열려 있을 때(`kind` 지정)만 읽는다. */
export function useFailedList(kind: FailureListKind | null) {
  const api = useApi()
  return useInfiniteQuery({
    queryKey: qk.jobsFailed(kind ?? ""),
    queryFn: ({ pageParam }) => api.jobsFailedList(kind as FailureListKind, pageParam, FAILED_PAGE),
    initialPageParam: null as number | null,
    getNextPageParam: (last) => last.nextCursor,
    enabled: kind !== null,
  })
}

/** 실패 목록의 변경 작업 — 선택 다시 시도 / 실패 정보 삭제(`ids` null = 종류 전체). 성공하면 요약을 갱신하고 목록을 무효화한다. */
export function useFailedActions(kind: FailureListKind | null) {
  const { t } = useTranslation()
  const api = useApi()
  const qc = useQueryClient()
  const refresh = () => qc.invalidateQueries({ queryKey: qk.jobsFailed(kind ?? "") })
  const retry = useMutation({
    mutationFn: (ids: number[]) => api.jobsRetryFailed(kind as FailureListKind, ids),
    onSuccess: async (r) => {
      qc.setQueryData(qk.jobs, r.summary)
      const total = Object.values(r.reset).reduce((n, v) => n + (v ?? 0), 0)
      if (total === 0) toast.info(t("status.detail.retriedNone"))
      else toast.success(t("status.detail.retried", { count: formatNumber(total) }))
      if (r.skipped) toast.info(t("status.detail.failedList.retrySkipped", { count: formatNumber(r.skipped) }))
      await refresh()
    },
    onError: (e) => toast.error(t(errorKey(e))),
  })
  const dismiss = useMutation({
    mutationFn: (ids: number[] | null) => api.jobsDismissFailed(kind as FailureListKind, ids),
    onSuccess: async (r) => {
      qc.setQueryData(qk.jobs, r.summary)
      toast.success(t("status.detail.failedList.dismissed", { count: formatNumber(r.dismissed) }))
      if (r.skipped > 0) toast.info(t("status.detail.failedList.dismissedSkipped", { count: formatNumber(r.skipped) }))
      await refresh()
    },
    onError: (e) => toast.error(t(errorKey(e))),
  })
  return { retry, dismiss }
}
