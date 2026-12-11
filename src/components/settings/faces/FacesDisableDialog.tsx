import { useState } from "react"
import { useTranslation } from "react-i18next"
import { AlertDialog, AlertDialogCancel, AlertDialogContent, AlertDialogDescription, AlertDialogFooter, AlertDialogHeader, AlertDialogTitle } from "@/components/ui/alert-dialog"
import { Button } from "@/components/ui/button"
import { Checkbox } from "@/components/ui/checkbox"
import { Label } from "@/components/ui/label"
import { errorKey } from "@/lib/errors"

interface Props {
  open: boolean
  pending: boolean
  error: unknown
  onConfirm: (deleteData: boolean) => void
  onCancel: () => void
}

/** 끄기 확인 — 대기 작업만 멈추고 데이터는 유지(기본). "인물 데이터도 삭제" 를 체크하면 얼굴·인물을 함께 지운다(원본은 그대로) */
export function FacesDisableDialog({ open, pending, error, onConfirm, onCancel }: Props) {
  const { t } = useTranslation()
  const [deleteData, setDeleteData] = useState(false)
  return (
    <AlertDialog open={open} onOpenChange={(o) => !o && !pending && onCancel()}>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>{t("faces.disable.title")}</AlertDialogTitle>
          <AlertDialogDescription className="break-keep">{t("faces.disable.description")}</AlertDialogDescription>
        </AlertDialogHeader>
        <div className="flex items-center gap-2">
          <Checkbox id="faces-delete-data" checked={deleteData} onCheckedChange={(v) => setDeleteData(v === true)} />
          <Label htmlFor="faces-delete-data" className="font-normal break-keep">
            {t("faces.disable.deleteData")}
          </Label>
        </div>
        {error !== null && error !== undefined && (
          <p role="alert" className="text-xs break-keep text-destructive">
            {t(errorKey(error))}
          </p>
        )}
        <AlertDialogFooter>
          <AlertDialogCancel disabled={pending}>{t("common.cancel")}</AlertDialogCancel>
          <Button variant={deleteData ? "destructive" : "default"} aria-busy={pending} disabled={pending} onClick={() => onConfirm(deleteData)}>
            {t("faces.disable.confirm")}
          </Button>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  )
}
