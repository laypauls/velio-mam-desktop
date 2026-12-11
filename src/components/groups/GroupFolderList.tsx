import { FolderOpen } from "lucide-react"
import { useTranslation } from "react-i18next"
import { Badge } from "@/components/ui/badge"
import { Checkbox } from "@/components/ui/checkbox"
import { Label } from "@/components/ui/label"
import { folderDisplayName } from "@/lib/folders"
import type { ManagedFolder } from "@/lib/ipc-contract"

interface Props {
  folders: readonly ManagedFolder[]
  selected: ReadonlySet<number>
  onToggle: (folderId: number, checked: boolean) => void
  /** 첫 폴더 체크박스에 처음 포커스를 둔다 (폴더 연결 편집으로 열 때) */
  autoFocusFirst?: boolean
  idPrefix: string
}

/** 그룹에 연결할 관리 폴더 체크 목록 — 별칭(없으면 폴더명)과 경로, 숨김 폴더는 배지. 이 영역만 스크롤한다. */
export function GroupFolderList({ folders, selected, onToggle, autoFocusFirst, idPrefix }: Props) {
  const { t } = useTranslation()
  if (folders.length === 0) {
    return (
      <div className="flex flex-col items-center gap-1 rounded-lg border border-dashed border-border px-4 py-6 text-center text-sm text-muted-foreground">
        <FolderOpen aria-hidden="true" className="size-6" />
        <p className="break-keep">{t("libraryGroups.dialog.noManagedFolders")}</p>
      </div>
    )
  }
  return (
    <ul className="relative flex max-h-56 flex-col overflow-y-auto rounded-lg border border-border">
      {folders.map((f, i) => {
        const id = `${idPrefix}-${f.folderId}`
        return (
          <li key={f.folderId} className="flex items-center gap-2 px-3 py-1.5 hover:bg-muted">
            <Checkbox
              id={id}
              autoFocus={autoFocusFirst === true && i === 0}
              checked={selected.has(f.folderId)}
              onCheckedChange={(c) => onToggle(f.folderId, c === true)}
            />
            <Label htmlFor={id} className="min-w-0 flex-1 !items-start gap-2 font-normal">
              <span className="flex min-w-0 flex-1 flex-col">
                <span className="truncate text-sm font-medium">{folderDisplayName(f)}</span>
                <span className="truncate text-xs text-muted-foreground">{f.path}</span>
              </span>
              {f.hidden && (
                <Badge variant="outline" className="shrink-0 rounded-sm">
                  {t("libraryGroups.dialog.hiddenBadge")}
                </Badge>
              )}
            </Label>
          </li>
        )
      })}
    </ul>
  )
}
