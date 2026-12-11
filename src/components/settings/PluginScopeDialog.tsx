import { FolderOpen, Info } from "lucide-react"
import { useState } from "react"
import { useTranslation } from "react-i18next"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Checkbox } from "@/components/ui/checkbox"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import type { ManagedFolder } from "@/lib/ipc"

/** 폴더 표시명 — 별칭이 있으면 별칭, 없으면 경로 */
export const folderLabel = (f: ManagedFolder) => f.alias ?? f.path

/**
 * 적용할 관리 폴더 선택 Dialog. 열릴 때마다 새로 마운트되어 `initial` 로 선택을 시작한다 — 취소하면 아무것도 바뀌지 않는다.
 * 선택 0개면 저장할 수 없다(서버도 빈 목록을 거부).
 */
export function PluginScopeDialog({
  folders,
  initial,
  saving,
  onSave,
  onCancel,
}: {
  folders: ManagedFolder[]
  initial: number[]
  saving: boolean
  onSave: (folderIds: number[]) => void
  onCancel: () => void
}) {
  const { t } = useTranslation()
  const [selected, setSelected] = useState<Set<number>>(() => new Set(initial.filter((id) => folders.some((f) => f.folderId === id))))
  const toggle = (id: number, on: boolean) =>
    setSelected((prev) => {
      const next = new Set(prev)
      if (on) next.add(id)
      else next.delete(id)
      return next
    })

  return (
    <Dialog open onOpenChange={(open) => !open && onCancel()}>
      <DialogContent className="sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>{t("settings.plugins.scope.dialogTitle")}</DialogTitle>
          <DialogDescription>{t("settings.plugins.scope.dialogDescription")}</DialogDescription>
        </DialogHeader>
        {folders.length === 0 ? (
          <div className="flex flex-col items-center gap-2 rounded-xl border border-dashed border-border p-6 text-center">
            <FolderOpen aria-hidden="true" className="size-8 text-muted-foreground" />
            <h3 className="text-sm font-medium break-keep">{t("settings.plugins.scope.noFoldersTitle")}</h3>
            <p className="text-xs break-keep text-muted-foreground">{t("settings.plugins.scope.noFoldersDescription")}</p>
          </div>
        ) : (
          <ul className="relative flex max-h-72 flex-col gap-1 overflow-y-auto" aria-label={t("settings.plugins.scope.dialogTitle")}>
            {folders.map((f) => (
              <li key={f.folderId} className="flex items-center gap-2 rounded-md px-1 py-1.5">
                <Checkbox
                  id={`plugin-scope-folder-${f.folderId}`}
                  checked={selected.has(f.folderId)}
                  onCheckedChange={(v) => toggle(f.folderId, v === true)}
                />
                <label htmlFor={`plugin-scope-folder-${f.folderId}`} className="flex min-w-0 flex-1 flex-wrap items-center gap-x-2 text-sm">
                  <span className="break-all">{folderLabel(f)}</span>
                  {f.alias !== null && <span className="text-xs break-all text-muted-foreground">{f.path}</span>}
                </label>
                {f.hidden && (
                  <Badge variant="outline" className="rounded-sm">
                    {t("settings.plugins.scope.hidden")}
                  </Badge>
                )}
              </li>
            ))}
          </ul>
        )}
        <p className="flex items-start gap-2 text-xs break-keep text-muted-foreground">
          <Info aria-hidden="true" className="mt-0.5 size-3.5 shrink-0" />
          {t("settings.plugins.scope.expandedHint")}
        </p>
        <DialogFooter>
          <Button variant="outline" onClick={onCancel}>
            {t("settings.plugins.scope.cancel")}
          </Button>
          <Button disabled={selected.size === 0 || saving} onClick={() => onSave([...selected].sort((a, b) => a - b))}>
            {t("settings.plugins.scope.save")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
