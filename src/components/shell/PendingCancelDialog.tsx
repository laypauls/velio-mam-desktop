import type { MouseEvent } from "react"
import { useTranslation } from "react-i18next"
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog"
import { useCancelPending } from "@/hooks/useJobDismiss"
import { formatNumber } from "@/lib/format"
import type { CancelKind } from "@/lib/ipc-contract"

interface Props {
  /** 확인 대상 종류. null 이면 그리지 않는다 */
  kind: CancelKind | null
  /** 팝오버 요약의 현재 대기 수 */
  count: number
  onClose: () => void
}

/** 대기 작업 삭제 확인 — 실행 중인 작업과 완료된 결과는 유지된다. 해시는 중복 검사 제외 경고를 덧붙인다(D12). 실패하면 열어 둔 채 오류 toast */
export function PendingCancelDialog({ kind, count, onClose }: Props) {
  const { t } = useTranslation()
  const cancel = useCancelPending()
  if (kind === null) return null
  const name = t(`status.kind.${kind}`)

  const confirm = (e: MouseEvent) => {
    e.preventDefault() // 실패 시 대화상자를 닫지 않는다
    if (cancel.isPending) return
    cancel.mutate(kind, { onSuccess: onClose })
  }

  return (
    <AlertDialog open onOpenChange={(open) => !open && !cancel.isPending && onClose()}>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle className="break-keep">{t("status.detail.cancel.title", { name })}</AlertDialogTitle>
          <AlertDialogDescription className="break-keep">
            {t("status.detail.cancel.description", { count: formatNumber(count) })}
            {kind === "hash" && <span className="mt-2 block">{t("status.detail.cancel.hashWarning")}</span>}
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel disabled={cancel.isPending}>{t("common.cancel")}</AlertDialogCancel>
          <AlertDialogAction variant="destructive" disabled={cancel.isPending} onClick={confirm}>
            {t("status.detail.cancel.confirm")}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  )
}
