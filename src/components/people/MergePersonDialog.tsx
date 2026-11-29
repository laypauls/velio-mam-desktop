import { useState } from "react"
import { useTranslation } from "react-i18next"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { useInvalidateFaces } from "@/hooks/useFaceEdits"
import { useApi } from "@/lib/api"
import { dropStalePersonFilters } from "@/lib/dropStalePersonFilters"
import { errorKey } from "@/lib/errors"
import type { PersonRow } from "@/lib/ipc-contract-faces"
import { PersonPicker } from "./PersonPicker"
import { personName } from "./personName"

interface Props {
  /** 합쳐서 사라질 인물 */
  source: PersonRow | null
  onOpenChange: (open: boolean) => void
}

function MergeBody({ source, onDone }: { source: PersonRow; onDone: () => void }) {
  const { t } = useTranslation()
  const api = useApi()
  const invalidate = useInvalidateFaces()
  const [target, setTarget] = useState<PersonRow | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)

  const merge = async () => {
    if (!target) return
    setBusy(true)
    setError(null)
    try {
      const r = await api.personsMerge(target.personId, [source.personId])
      dropStalePersonFilters([source.personId], target.personId)
      toast.success(t("people.merge.done", { count: r.faces }))
      await invalidate()
      onDone()
    } catch (e) {
      setError(t(errorKey(e)))
    } finally {
      setBusy(false)
    }
  }

  return (
    <>
      <DialogHeader>
        <DialogTitle>{t("people.merge.title", { name: personName(t, source.name) })}</DialogTitle>
        <DialogDescription className="break-keep">{t("people.merge.description")}</DialogDescription>
      </DialogHeader>
      <PersonPicker excludeId={source.personId} selectedId={target?.personId ?? null} onPick={setTarget} />
      {error !== null && (
        <p role="alert" className="text-xs break-keep text-destructive">
          {error}
        </p>
      )}
      <DialogFooter>
        <Button variant="outline" onClick={onDone}>
          {t("common.cancel")}
        </Button>
        <Button disabled={!target || busy} onClick={() => void merge()}>
          {target ? t("people.merge.confirm", { name: personName(t, target.name) }) : t("people.merge.pick")}
        </Button>
      </DialogFooter>
    </>
  )
}

/** 다른 인물과 병합 — 원본 인물의 얼굴을 고른 인물로 옮기고 원본은 사라진다. 이 화면에서 한 병합은 사용자 지정이라 자동 묶기가 되돌리지 않는다 */
export function MergePersonDialog({ source, onOpenChange }: Props) {
  return (
    <Dialog open={source !== null} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-md">{source !== null && <MergeBody source={source} onDone={() => onOpenChange(false)} />}</DialogContent>
    </Dialog>
  )
}
