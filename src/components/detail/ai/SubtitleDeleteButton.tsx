import { useQueryClient } from "@tanstack/react-query"
import { Trash2 } from "lucide-react"
import { useState } from "react"
import { useTranslation } from "react-i18next"
import { toast } from "sonner"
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
import { Button } from "@/components/ui/button"
import { qk } from "@/hooks/keys"
import { useApi } from "@/lib/api"
import { errorKey } from "@/lib/errors"
import { formatNumber } from "@/lib/format"
import { ReasonTooltip } from "../ReasonTooltip"

interface Props {
  assetId: number
  /** 지워질 구간 수 (확인 문구에 표시) */
  segmentCount: number
  /** 이 자산의 자막 단계가 대기·실행 중이다 — 실행 중 저장이 삭제를 덮어쓰지 않도록 막는다 */
  busy: boolean
}

/** 상세 패널 자막 영역의 [삭제]. 확인(AlertDialog) 뒤 생성된 자막을 지운다 — 원본 파일은 바뀌지 않아 비밀번호 인증은 없다. */
export function SubtitleDeleteButton({ assetId, segmentCount, busy }: Props) {
  const { t } = useTranslation()
  const api = useApi()
  const qc = useQueryClient()
  const [open, setOpen] = useState(false)

  const remove = async () => {
    try {
      await api.deleteSubtitle(assetId)
      // `ai://analysis` 이벤트가 늦어도 화면이 갱신되도록 직접 무효화한다
      await Promise.all([
        qc.invalidateQueries({ queryKey: qk.assetAi(assetId) }),
        qc.invalidateQueries({ queryKey: qk.analysisHistory(assetId) }),
        qc.invalidateQueries({ queryKey: qk.momentsAll }),
        qc.invalidateQueries({ queryKey: qk.momentCoverageAll }),
        qc.invalidateQueries({ queryKey: qk.search }),
      ])
      toast.success(t("ai.subtitle.deleted"))
    } catch (e) {
      toast.error(t(errorKey(e)))
    }
  }

  return (
    <>
      <ReasonTooltip reason={busy ? t("ai.subtitle.busy") : null}>
        <Button size="xs" variant="outline" disabled={busy} onClick={() => setOpen(true)}>
          <Trash2 aria-hidden="true" />
          {t("ai.subtitle.delete")}
        </Button>
      </ReasonTooltip>
      <AlertDialog open={open} onOpenChange={setOpen}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{t("ai.subtitle.deleteTitle")}</AlertDialogTitle>
            <AlertDialogDescription className="break-keep">
              {t("ai.subtitle.deleteWarning", { segments: formatNumber(segmentCount) })}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{t("common.cancel")}</AlertDialogCancel>
            <AlertDialogAction onClick={() => void remove()}>{t("ai.subtitle.deleteConfirm")}</AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  )
}
