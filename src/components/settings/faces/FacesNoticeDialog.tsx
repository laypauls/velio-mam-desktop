import { useTranslation } from "react-i18next"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { errorKey } from "@/lib/errors"
import { formatBytes } from "@/lib/format"

interface Props {
  open: boolean
  /** 받을 모델 크기 합(바이트) */
  modelBytes: number
  pending: boolean
  error: unknown
  onConfirm: () => void
  onCancel: () => void
}

/** 처음 켤 때 안내(D7) — 로컬 처리·제3자 얼굴·삭제 방법·모델 다운로드를 알리고, 확인하면 안내 확인 기록 + 켜기까지 이어서 한다 */
export function FacesNoticeDialog({ open, modelBytes, pending, error, onConfirm, onCancel }: Props) {
  const { t } = useTranslation()
  return (
    <Dialog open={open} onOpenChange={(o) => !o && !pending && onCancel()}>
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>{t("faces.notice.title")}</DialogTitle>
          <DialogDescription className="break-keep">{t("faces.notice.description")}</DialogDescription>
        </DialogHeader>
        <ul className="flex list-disc flex-col gap-1.5 pl-5 text-sm break-keep">
          <li>{t("faces.notice.local")}</li>
          <li>{t("faces.notice.others")}</li>
          <li>{t("faces.notice.delete")}</li>
          <li>{t("faces.notice.model", { size: formatBytes(modelBytes) })}</li>
        </ul>
        {error !== null && error !== undefined && (
          <p role="alert" className="text-xs break-keep text-destructive">
            {t(errorKey(error))}
          </p>
        )}
        <DialogFooter>
          <Button variant="outline" disabled={pending} onClick={onCancel}>
            {t("common.cancel")}
          </Button>
          <Button aria-busy={pending} disabled={pending} onClick={onConfirm}>
            {t("faces.notice.enable")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
