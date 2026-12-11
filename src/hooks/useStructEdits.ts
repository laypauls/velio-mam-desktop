import { useMutation, useQueryClient, type QueryClient } from "@tanstack/react-query"
import { useTranslation } from "react-i18next"
import { toast } from "sonner"
import { useApi } from "@/lib/api"
import { errorKey } from "@/lib/errors"
import { formatNumber } from "@/lib/format"
import { qk } from "./keys"
import { invalidateStruct } from "./useStruct"

interface Ref {
  pluginId: string
  providerId: string
}

/** 편집 성공 뒤: 그 구성의 조회 + 갤러리(지금 보는 노드가 바뀌었을 수 있다)를 다시 받는다 */
function refresh(qc: QueryClient, r: Ref): void {
  invalidateStruct(qc, r.pluginId, r.providerId)
  void qc.invalidateQueries({ queryKey: qk.search })
}

/** 자산을 다른 노드로 옮기거나(nodeId) 구성에서 제외(null)한다. reset 이면 사용자 수정을 지운다(원래 분류로 되돌리기). */
export function useStructMoveAssets() {
  const api = useApi()
  const qc = useQueryClient()
  const { t } = useTranslation()
  return useMutation({
    mutationFn: (v: Ref & { assetIds: number[]; nodeId: number | null; reset?: boolean }) =>
      api.structMoveAsset(v.pluginId, v.providerId, v.assetIds, v.reset ? null : v.nodeId, v.reset),
    onSuccess: (r, v) => {
      refresh(qc, v)
      toast.success(t(v.reset ? "struct.toast.reset" : v.nodeId === null ? "struct.toast.excluded" : "struct.toast.moved", { count: formatNumber(r.updated) }))
    },
  })
}

/** 확인 필요 자산의 제안 경로를 사용자 수정으로 기록한다 */
export function useStructAcceptSuggestion() {
  const api = useApi()
  const qc = useQueryClient()
  const { t } = useTranslation()
  return useMutation({
    mutationFn: (v: Ref & { assetIds: number[] }) => api.structAcceptSuggestion(v.pluginId, v.providerId, v.assetIds),
    onSuccess: (r, v) => {
      refresh(qc, v)
      toast.success(t("struct.toast.accepted", { count: formatNumber(r.updated) }))
    },
  })
}

export function useStructMergeNode() {
  const api = useApi()
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (v: Ref & { fromNodeId: number; toNodeId: number }) => api.structMergeNode(v.pluginId, v.providerId, v.fromNodeId, v.toNodeId),
    onSuccess: (_r, v) => refresh(qc, v),
  })
}

export function useStructUnmergeNode() {
  const api = useApi()
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (v: Ref & { fromNodeId: number }) => api.structUnmergeNode(v.pluginId, v.providerId, v.fromNodeId),
    onSuccess: (_r, v) => refresh(qc, v),
  })
}

/** 구성 편집 실패를 toast 로 알린다(메뉴 항목처럼 인라인 자리가 없는 곳) */
export function useStructToastError() {
  const { t } = useTranslation()
  return (e: unknown) => void toast.error(t(errorKey(e)))
}
