import { useId, useState } from "react"
import { useTranslation } from "react-i18next"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { useApi } from "@/lib/api"
import { errorKey } from "@/lib/errors"
import { MAX_PERSON_NAME_CHARS } from "@/lib/ipc-contract-faces"
import { useInvalidateFaces } from "@/hooks/useFaceEdits"

interface Props {
  personId: number
  /** 현재 이름 (없으면 null) */
  name: string | null
  /** 저장 성공 — 저장된 이름(비우면 null) */
  onSaved: (name: string | null) => void
}

/** 인물 이름 입력 + 저장 — 비우면 이름을 지운다. 실패는 입력 아래에 인라인으로 보인다(`aria-invalid` + `aria-describedby`). */
export function PersonNameField({ personId, name, onSaved }: Props) {
  const { t } = useTranslation()
  const api = useApi()
  const invalidate = useInvalidateFaces()
  const [value, setValue] = useState(name ?? "")
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const inputId = useId()
  const errorId = useId()
  const next = value.trim() === "" ? null : value.trim()
  const dirty = next !== (name === null || name.trim() === "" ? null : name.trim())

  const save = async () => {
    if (!dirty || busy) return
    setBusy(true)
    setError(null)
    try {
      await api.personRename(personId, next)
      onSaved(next)
      await invalidate()
    } catch (e) {
      setError(t(errorKey(e)))
    } finally {
      setBusy(false)
    }
  }

  return (
    <form
      className="flex flex-col gap-1.5"
      onSubmit={(e) => {
        e.preventDefault()
        void save()
      }}
    >
      <Label htmlFor={inputId}>{t("people.name.label")}</Label>
      <div className="flex items-center gap-2">
        <Input
          id={inputId}
          value={value}
          maxLength={MAX_PERSON_NAME_CHARS}
          placeholder={t("people.unnamed")}
          aria-invalid={error !== null}
          aria-describedby={error !== null ? errorId : undefined}
          onChange={(e) => setValue(e.target.value)}
          className="h-8"
        />
        <Button type="submit" size="sm" disabled={!dirty || busy}>
          {t("people.name.save")}
        </Button>
      </div>
      {error !== null && (
        <p id={errorId} role="alert" className="text-xs break-keep text-destructive">
          {error}
        </p>
      )}
    </form>
  )
}
