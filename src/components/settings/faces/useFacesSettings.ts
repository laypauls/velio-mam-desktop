import { useMutation, useQueryClient } from "@tanstack/react-query"
import { useTranslation } from "react-i18next"
import { toast } from "sonner"
import { qk } from "@/hooks/keys"
import { useInvalidateFaces } from "@/hooks/useFaceEdits"
import { useApi } from "@/lib/api"
import { dropStalePersonFilters } from "@/lib/dropStalePersonFilters"
import type { FacesStatus } from "@/lib/ipc-contract-faces"
import { useSearchStore } from "@/stores"

/** 얼굴 인식 설정 동작 — 켜기(안내 확인 포함)·끄기(데이터 삭제 선택)·일괄 삭제·일시정지/재개·재시도. 실패는 mutation 의 `error` 로 호출부가 인라인 표시한다. */
export function useFacesSettings() {
  const api = useApi()
  const qc = useQueryClient()
  const { t } = useTranslation()
  const invalidate = useInvalidateFaces()
  const setStatus = (s: FacesStatus) => qc.setQueryData(qk.facesStatus, s)

  /** 처음이면 안내 확인을 먼저 기록한 뒤 켠다 */
  const enable = useMutation({
    mutationFn: async (needsNotice: boolean) => {
      if (needsNotice) await api.facesSetNoticeAccepted(true)
      return api.facesSetEnabled(true)
    },
    onSuccess: async (s) => {
      setStatus(s)
      await invalidate()
    },
  })
  const disable = useMutation({
    mutationFn: (deleteData: boolean) => api.facesSetEnabled(false, deleteData),
    onSuccess: async (s, deleteData) => {
      setStatus(s)
      if (deleteData) dropStalePersonFilters(useSearchStore.getState().filters.personIds ?? [])
      await invalidate()
    },
  })
  const deleteAll = useMutation({
    mutationFn: () => api.facesDeleteAll(),
    onSuccess: async (r) => {
      dropStalePersonFilters(useSearchStore.getState().filters.personIds ?? [])
      toast.success(t("faces.deleteAll.done", { faces: r.faces, persons: r.persons }))
      await invalidate()
    },
  })
  const togglePause = useMutation({
    mutationFn: (paused: boolean) => (paused ? api.resumeJobs("ai") : api.pauseJobs("ai")),
    onSuccess: () => qc.invalidateQueries({ queryKey: qk.facesStatus }),
  })
  const retry = useMutation({
    mutationFn: () => api.facesRetryFailed(),
    onSuccess: async (n) => {
      toast.info(t("faces.settings.retried", { count: n }))
      await qc.invalidateQueries({ queryKey: qk.facesStatus })
    },
  })
  /** 자동 묶기 기준 저장 — 새 상태로 캐시를 갱신한다(앞으로 묶는 얼굴에만 적용되므로 목록 무효화는 불필요) */
  const setThreshold = useMutation({
    mutationFn: (value: number) => api.facesSetGroupThreshold(value),
    onSuccess: setStatus,
  })
  return { enable, disable, deleteAll, togglePause, retry, setThreshold }
}
