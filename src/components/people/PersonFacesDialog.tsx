import { useState } from "react"
import { useTranslation } from "react-i18next"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover"
import { useInvalidateFaces } from "@/hooks/useFaceEdits"
import { useApi } from "@/lib/api"
import { errorKey } from "@/lib/errors"
import { formatNumber } from "@/lib/format"
import type { FaceEditResult } from "@/lib/ipc-contract-faces"
import { FaceGrid } from "./FaceGrid"
import { PersonNameField } from "./PersonNameField"
import { PersonPicker } from "./PersonPicker"
import { personName } from "./personName"

/** 열려 있는 대상 — `personId` null = 미분류 얼굴. 이름·개수는 열 때의 값(편집하면 이 화면이 갱신한다) */
export interface FacesTarget {
  personId: number | null
  name: string | null
  faceCount: number
}

interface Props {
  target: FacesTarget | null
  onOpenChange: (open: boolean) => void
}

function FacesBody({ target, onClose }: { target: FacesTarget; onClose: () => void }) {
  const { t } = useTranslation()
  const api = useApi()
  const invalidate = useInvalidateFaces()
  const { personId } = target
  const [name, setName] = useState(target.name)
  const [count, setCount] = useState(target.faceCount)
  const [selected, setSelected] = useState<ReadonlySet<number>>(new Set())
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [moveOpen, setMoveOpen] = useState(false)
  const ids = [...selected]

  const toggle = (id: number) =>
    setSelected((prev) => {
      const next = new Set(prev)
      if (!next.delete(id)) next.add(id)
      return next
    })

  /** 편집 실행 — 성공하면 선택을 비우고 목록을 다시 읽는다. 얼굴이 모두 빠져 비면 닫는다 */
  const run = async (doneKey: string, fn: () => Promise<FaceEditResult>) => {
    setBusy(true)
    setError(null)
    try {
      const r = await fn()
      toast.success(t(doneKey, { count: r.faces }))
      setSelected(new Set())
      await invalidate()
      const left = count - r.faces
      setCount(Math.max(0, left))
      if (left <= 0) onClose()
    } catch (e) {
      setError(t(errorKey(e)))
    } finally {
      setBusy(false)
    }
  }

  const title =
    personId === null
      ? t("people.faces.titleUnassigned", { count: formatNumber(count) })
      : t("people.faces.title", { name: personName(t, name), count: formatNumber(count) })

  return (
    <>
      <DialogHeader>
        <DialogTitle className="truncate">{title}</DialogTitle>
        <DialogDescription className="break-keep">{t(personId === null ? "people.faces.descriptionUnassigned" : "people.faces.description")}</DialogDescription>
      </DialogHeader>
      {personId !== null && <PersonNameField personId={personId} name={name} onSaved={setName} />}
      <FaceGrid personId={personId} selected={selected} onToggle={toggle} />
      {error !== null && (
        <p role="alert" className="text-xs break-keep text-destructive">
          {error}
        </p>
      )}
      <div className="flex flex-wrap items-center gap-2">
        <span role="status" className="mr-auto text-xs text-muted-foreground">
          {t("people.faces.selected", { count: ids.length })}
        </span>
        <Button size="sm" variant="outline" disabled={ids.length === 0 || busy} onClick={() => void run("people.faces.splitDone", () => api.facesSplit(ids))}>
          {t(personId === null ? "people.faces.newPerson" : "people.faces.split")}
        </Button>
        {personId !== null && (
          <Button size="sm" variant="outline" disabled={ids.length === 0 || busy} onClick={() => void run("people.faces.rejectDone", () => api.faceReject(ids, personId))}>
            {t("people.faces.reject")}
          </Button>
        )}
        <Popover open={moveOpen} onOpenChange={setMoveOpen}>
          <PopoverTrigger asChild>
            <Button size="sm" variant="outline" disabled={ids.length === 0 || busy}>
              {t(personId === null ? "people.faces.assign" : "people.faces.move")}
            </Button>
          </PopoverTrigger>
          <PopoverContent align="end" className="relative w-72">
            <PersonPicker
              excludeId={personId}
              onPick={(p) => {
                setMoveOpen(false)
                void run("people.faces.moveDone", () => api.facesMove(ids, p.personId))
              }}
            />
          </PopoverContent>
        </Popover>
      </div>
      <DialogFooter>
        <Button variant="outline" onClick={onClose}>
          {t("common.close")}
        </Button>
      </DialogFooter>
    </>
  )
}

/** 인물 얼굴 보기 — 얼굴 격자(다중 선택) + 이름 + 분리·"이 사람 아님"·이동. 미분류(`personId` null)는 새 인물로 묶기·인물 지정 */
export function PersonFacesDialog({ target, onOpenChange }: Props) {
  return (
    <Dialog open={target !== null} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-2xl">{target !== null && <FacesBody key={target.personId ?? "unassigned"} target={target} onClose={() => onOpenChange(false)} />}</DialogContent>
    </Dialog>
  )
}
