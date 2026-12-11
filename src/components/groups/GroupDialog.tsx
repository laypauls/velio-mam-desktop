import { Info } from "lucide-react"
import { useId, useRef, useState, type FormEvent } from "react"
import { useTranslation } from "react-i18next"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { useGroupScopeNotes } from "@/hooks/useGroupScopeNotes"
import { useCreateGroup, useLibraryGroups, useUpdateGroup } from "@/hooks/useLibraryGroups"
import { useInvalidateFolders } from "@/hooks/useFolderAdmin"
import { useFolders } from "@/hooks/useLibrary"
import { errorKey, isCommandError } from "@/lib/errors"
import { LIBRARY_GROUP_NAME_MAX, type LibraryGroup } from "@/lib/ipc-contract-groups"
import { GroupFolderList } from "./GroupFolderList"

export type GroupDialogState = { mode: "create" } | { mode: "edit"; group: LibraryGroup; focus: "name" | "folders" }

/** 이름 비교 키 — 서버(`name_key`)와 같이 NFC + 소문자 */
const nameKey = (s: string) => s.trim().normalize("NFC").toLowerCase()

const sameSet = (a: readonly number[], b: ReadonlySet<number>) => a.length === b.size && a.every((x) => b.has(x))

function GroupForm({ state, onClose }: { state: GroupDialogState; onClose: () => void }) {
  const { t } = useTranslation()
  const edit = state.mode === "edit" ? state.group : null
  const groups = useLibraryGroups().data
  const folders = useFolders().data ?? []
  const create = useCreateGroup()
  const update = useUpdateGroup()
  const invalidateFolders = useInvalidateFolders()
  const nameId = useId()
  const nameErrorId = useId()
  const foldersLabelId = useId()
  const foldersErrorId = useId()
  const nameRef = useRef<HTMLInputElement>(null)
  const [name, setName] = useState(edit?.name ?? "")
  const [selected, setSelected] = useState<ReadonlySet<number>>(() => new Set(edit?.folderIds ?? []))
  const [nameError, setNameError] = useState<string | null>(null)
  const [foldersError, setFoldersError] = useState<string | null>(null)
  const pending = create.isPending || update.isPending
  // 목록에 없는(그 사이 사라진) 폴더는 보내지 않는다
  const known = new Set(folders.map((f) => f.folderId))
  const chosen = [...selected].filter((id) => known.has(id) || folders.length === 0).sort((a, b) => a - b)
  const notes = useGroupScopeNotes(chosen)

  /** 클라이언트 검증 — 오류 문구 또는 null */
  const validate = (value: string): string | null => {
    if (value === "") return t("libraryGroups.dialog.error.nameRequired")
    if ([...value].length > LIBRARY_GROUP_NAME_MAX) return t("libraryGroups.dialog.error.nameTooLong")
    const key = nameKey(value)
    if (groups?.some((g) => g.groupId !== edit?.groupId && nameKey(g.name) === key)) return t("libraryGroups.dialog.error.nameTaken")
    return null
  }

  const onSubmit = async (e: FormEvent) => {
    e.preventDefault()
    const value = name.trim()
    const invalid = validate(value)
    if (invalid !== null) {
      setNameError(invalid)
      nameRef.current?.focus()
      return
    }
    try {
      if (edit === null) {
        await create.mutateAsync({ name: value, folderIds: chosen })
      } else {
        // 바뀐 것만 보낸다 — 아무것도 안 바뀌었으면 호출 없이 닫는다
        const patch: { name?: string; folderIds?: number[] } = {}
        if (value !== edit.name) patch.name = value
        if (!sameSet(edit.folderIds, new Set(chosen))) patch.folderIds = chosen
        if (patch.name !== undefined || patch.folderIds !== undefined) await update.mutateAsync({ groupId: edit.groupId, patch })
      }
      onClose()
    } catch (err) {
      if (isCommandError(err) && err.code === "already_registered") setNameError(t("libraryGroups.dialog.error.nameTaken"))
      else if (isCommandError(err) && err.code === "invalid_input" && err.message.includes("folderIds")) {
        setFoldersError(t("libraryGroups.dialog.error.folderGone"))
        invalidateFolders() // 사라진 폴더가 목록에서 빠지도록 다시 받는다
      } else if (isCommandError(err) && err.code === "invalid_input" && err.message.includes("name")) {
        setNameError(t("libraryGroups.dialog.error.nameRequired"))
      } else toast.error(t(errorKey(err)))
    }
  }

  return (
    <form onSubmit={(e) => void onSubmit(e)} noValidate className="flex flex-col gap-4">
      <DialogHeader>
        <DialogTitle>{edit === null ? t("libraryGroups.dialog.createTitle") : t("libraryGroups.dialog.editTitle")}</DialogTitle>
        <DialogDescription className="break-keep">{t("libraryGroups.dialog.description")}</DialogDescription>
      </DialogHeader>
      <div className="flex flex-col gap-1.5">
        <Label htmlFor={nameId} className="!items-start">
          {t("libraryGroups.dialog.nameLabel")}
        </Label>
        <Input
          id={nameId}
          ref={nameRef}
          autoFocus={!(state.mode === "edit" && state.focus === "folders")}
          value={name}
          placeholder={t("libraryGroups.dialog.namePlaceholder")}
          aria-invalid={nameError !== null}
          aria-describedby={nameError !== null ? nameErrorId : undefined}
          onChange={(e) => {
            setName(e.target.value)
            setNameError(null)
          }}
        />
        {nameError !== null && (
          <p id={nameErrorId} role="alert" className="text-xs break-keep text-destructive">
            {nameError}
          </p>
        )}
      </div>
      <div role="group" aria-labelledby={foldersLabelId} aria-describedby={foldersError !== null ? foldersErrorId : undefined} className="flex flex-col gap-1.5">
        <span id={foldersLabelId} className="text-sm leading-none font-medium">
          {t("libraryGroups.dialog.foldersLabel")}
        </span>
        <GroupFolderList
          folders={folders}
          selected={selected}
          idPrefix={`${nameId}-folder`}
          autoFocusFirst={state.mode === "edit" && state.focus === "folders"}
          onToggle={(id, checked) => {
            setSelected((prev) => {
              const next = new Set(prev)
              if (checked) next.add(id)
              else next.delete(id)
              return next
            })
            setFoldersError(null)
          }}
        />
        {foldersError !== null && (
          <p id={foldersErrorId} role="alert" className="text-xs break-keep text-destructive">
            {foldersError}
          </p>
        )}
      </div>
      {notes.map((n) => (
        <p key={n.pluginId} role="note" className="flex items-start gap-1.5 text-xs text-muted-foreground break-keep">
          <Info aria-hidden="true" className="mt-0.5 size-3.5 shrink-0" />
          {t("libraryGroups.outOfScope", { plugin: n.pluginName, count: n.count })}
        </p>
      ))}
      <DialogFooter>
        <Button type="button" variant="outline" onClick={onClose}>
          {t("common.cancel")}
        </Button>
        <Button type="submit" disabled={pending}>
          {edit === null ? t("libraryGroups.dialog.submitCreate") : t("libraryGroups.dialog.submitSave")}
        </Button>
      </DialogFooter>
    </form>
  )
}

/** 그룹 만들기 / 편집 — 이름 + 연결할 관리 폴더. 검증 오류는 입력 옆 인라인(`aria-invalid` + `aria-describedby`), 그 밖의 실패는 toast. */
export function GroupDialog({ state, onClose }: { state: GroupDialogState | null; onClose: () => void }) {
  return (
    <Dialog open={state !== null} onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="sm:max-w-lg">
        {state !== null && <GroupForm key={state.mode === "edit" ? state.group.groupId : "create"} state={state} onClose={onClose} />}
      </DialogContent>
    </Dialog>
  )
}
