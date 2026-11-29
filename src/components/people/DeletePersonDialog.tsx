import { useState, type MouseEvent } from "react"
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
import { useInvalidateFaces } from "@/hooks/useFaceEdits"
import { useApi } from "@/lib/api"
import { dropStalePersonFilters } from "@/lib/dropStalePersonFilters"
import { errorKey } from "@/lib/errors"
import type { PersonRow } from "@/lib/ipc-contract-faces"

interface Props {
  person: PersonRow | null
  onOpenChange: (open: boolean) => void
}

/** 인물 삭제 확인 — 인물만 지우고 얼굴은 미분류로 돌아간다(자동 묶기가 다시 묶을 수 있음). 원본 파일은 건드리지 않는다. 실패하면 열어 둔 채 오류 toast */
export function DeletePersonDialog({ person, onOpenChange }: Props) {
  const { t } = useTranslation()
  const api = useApi()
  const invalidate = useInvalidateFaces()
  const [busy, setBusy] = useState(false)
  // 닫히는 애니메이션 동안에도 문구가 유지되게 마지막 대상을 기억한다
  const [last, setLast] = useState<PersonRow | null>(null)
  if (person !== null && last !== person) setLast(person)
  const shown = person ?? last

  const confirm = async (e: MouseEvent) => {
    e.preventDefault() // 실패 시 대화상자를 닫지 않는다
    if (!person || busy) return
    setBusy(true)
    try {
      await api.personDelete(person.personId)
      dropStalePersonFilters([person.personId])
      toast.success(t("people.delete.done"))
      await invalidate()
      onOpenChange(false)
    } catch (err) {
      toast.error(t(errorKey(err)))
    } finally {
      setBusy(false)
    }
  }

  const named = shown?.name != null && shown.name.trim() !== ""
  return (
    <AlertDialog open={person !== null} onOpenChange={(open) => !busy && onOpenChange(open)}>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle className="break-keep">{named ? t("people.delete.title", { name: shown?.name }) : t("people.delete.titleUnnamed")}</AlertDialogTitle>
          <AlertDialogDescription className="break-keep">{t("people.delete.description", { count: shown?.faceCount ?? 0 })}</AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel disabled={busy}>{t("common.cancel")}</AlertDialogCancel>
          <AlertDialogAction variant="destructive" disabled={busy} onClick={(e) => void confirm(e)}>
            {t("people.delete.confirm")}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  )
}
