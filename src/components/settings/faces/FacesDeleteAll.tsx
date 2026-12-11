import { Trash2 } from "lucide-react"
import { useState } from "react"
import { useTranslation } from "react-i18next"
import { AlertDialog, AlertDialogCancel, AlertDialogContent, AlertDialogDescription, AlertDialogFooter, AlertDialogHeader, AlertDialogTitle } from "@/components/ui/alert-dialog"
import { Button } from "@/components/ui/button"
import { errorKey } from "@/lib/errors"
import { DangerZone } from "../DangerZone"
import { useFacesSettings } from "./useFacesSettings"

/**
 * 위험 영역 — "인물 데이터 모두 삭제"(D6·D9: 확인 대화상자만, 비밀번호 없음 — 원본이 아닌 MAM 데이터).
 * 얼굴 위치·얼굴 정보·인물 이름·얼굴 조각을 지우고 얼굴 인식도 끈다. 원본과 이전 백업은 그대로.
 */
export function FacesDeleteAll() {
  const { t } = useTranslation()
  const { deleteAll } = useFacesSettings()
  const [open, setOpen] = useState(false)
  const close = () => {
    deleteAll.reset()
    setOpen(false)
  }
  return (
    <DangerZone>
      <div className="flex flex-col gap-1.5">
        <span className="text-sm font-medium">{t("faces.deleteAll.title")}</span>
        <p className="text-xs break-keep text-muted-foreground">{t("faces.deleteAll.hint")}</p>
        <Button size="sm" variant="destructive" className="self-start" onClick={() => setOpen(true)}>
          <Trash2 aria-hidden="true" />
          {t("faces.deleteAll.button")}
        </Button>
      </div>
      <AlertDialog open={open} onOpenChange={(o) => !o && !deleteAll.isPending && close()}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{t("faces.deleteAll.confirmTitle")}</AlertDialogTitle>
            <AlertDialogDescription className="break-keep">{t("faces.deleteAll.confirmBody")}</AlertDialogDescription>
          </AlertDialogHeader>
          {deleteAll.isError && (
            <p role="alert" className="text-xs break-keep text-destructive">
              {t(errorKey(deleteAll.error))}
            </p>
          )}
          <AlertDialogFooter>
            <AlertDialogCancel disabled={deleteAll.isPending}>{t("common.cancel")}</AlertDialogCancel>
            <Button variant="destructive" aria-busy={deleteAll.isPending} disabled={deleteAll.isPending} onClick={() => deleteAll.mutate(undefined, { onSuccess: close })}>
              {t("faces.deleteAll.confirm")}
            </Button>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </DangerZone>
  )
}
