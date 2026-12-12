import { useMutation, useQueryClient } from "@tanstack/react-query"
import { useTranslation } from "react-i18next"
import { toast } from "sonner"
import { useApi } from "@/lib/api"
import { errorKey } from "@/lib/errors"
import { formatNumber } from "@/lib/format"
import type { JobSummary, RetryKind } from "@/lib/ipc-contract"
import { qk } from "./keys"

/** 대상 종류(`null` = 전체)가 일시정지 상태인가 — 전역 일시정지 포함. */
function pausedFor(s: JobSummary, kind: RetryKind | null): boolean {
  return s.paused || (kind === null ? s.pausedKinds.length > 0 : s.pausedKinds.includes(kind))
}

/**
 * 실패 작업 재시도 (`jobs_retry_failed`). 성공하면 반환된 요약을 `qk.jobs` 에 바로 넣고 결과 토스트를 띄운다.
 * 일시정지 중에는 큐잉만 되므로 재개해야 처리된다는 안내를 덧붙인다.
 */
export function useRetryFailed() {
  const { t } = useTranslation()
  const api = useApi()
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (kind: RetryKind | null) => api.jobsRetryFailed(kind),
    onSuccess: (r, kind) => {
      qc.setQueryData(qk.jobs, r.summary)
      const total = Object.values(r.reset).reduce((n, v) => n + (v ?? 0), 0)
      if (total === 0) {
        toast.info(t("status.detail.retriedNone"))
        return
      }
      toast.success(t("status.detail.retried", { count: formatNumber(total) }))
      if (pausedFor(r.summary, kind)) toast.info(t("status.detail.retriedPaused"))
    },
    onError: (e) => toast.error(t(errorKey(e))),
  })
}

/** 자산 한 건의 처리 실패(메타·썸네일·해시)를 다시 대기열에 올린다 (`processing_retry_asset`). */
export function useProcessingRetry(assetId: number) {
  const { t } = useTranslation()
  const api = useApi()
  const qc = useQueryClient()
  return useMutation({
    mutationFn: () => api.processingRetryAsset(assetId),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: qk.asset(assetId) })
      void qc.invalidateQueries({ queryKey: qk.jobs })
      toast.success(t("detail.processingFailure.retried"))
    },
    onError: (e) => toast.error(t(errorKey(e))),
  })
}
