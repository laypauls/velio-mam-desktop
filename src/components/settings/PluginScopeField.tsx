import { Info, TriangleAlert } from "lucide-react"
import { useState } from "react"
import { useTranslation } from "react-i18next"
import { Button } from "@/components/ui/button"
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select"
import { useFolders } from "@/hooks/useLibrary"
import { useSetPluginScope } from "@/hooks/usePlugins"
import type { PluginInfo, PluginScope } from "@/lib/ipc-plugin"
import { folderLabel, PluginScopeDialog } from "./PluginScopeDialog"

type Mode = PluginScope["mode"]

/** 플러그인 카드의 "적용 범위" 줄 — Select(전체/선택 폴더) + 폴더 선택 Dialog + 요약·경고·확대 안내. 실패는 `onError` 로 카드에 올린다. */
export function PluginScopeField({
  plugin,
  onError,
  onStart,
}: {
  plugin: PluginInfo
  onError: (e: unknown) => void
  onStart: () => void
}) {
  const { t } = useTranslation()
  const folders = useFolders().data ?? []
  const setScope = useSetPluginScope()
  const [dialogOpen, setDialogOpen] = useState(false)
  const [expanded, setExpanded] = useState(false)
  const scope = plugin.scope
  const ids = scope.mode === "folders" ? scope.folderIds : []
  const selectedNames = folders.filter((f) => ids.includes(f.folderId)).map(folderLabel)
  const usable = plugin.status === "ok"

  const save = (next: PluginScope, grew: boolean, closeDialog: boolean) =>
    setScope.mutate(
      { pluginId: plugin.id, scope: next },
      {
        onSuccess: () => {
          setExpanded(grew)
          if (closeDialog) setDialogOpen(false)
        },
        onError: (e) => {
          onError(e)
          if (closeDialog) setDialogOpen(false)
        },
      },
    )

  const onModeChange = (mode: string) => {
    if (mode === scope.mode) return
    if (mode === "folders") {
      setDialogOpen(true) // 취소하면 Select 는 저장된 모드("all") 그대로
      return
    }
    onStart()
    save({ mode: "all" }, true, false)
  }

  const onDialogSave = (folderIds: number[]) => {
    onStart()
    save({ mode: "folders", folderIds }, scope.mode === "all" || folderIds.some((id) => !ids.includes(id)), true)
  }

  const pick = (
    <Button size="xs" variant="outline" disabled={!usable} onClick={() => setDialogOpen(true)}>
      {t("settings.plugins.scope.pick")}
    </Button>
  )

  return (
    <div className="flex flex-col gap-1.5">
      <div className="flex flex-wrap items-center gap-2 text-xs">
        <span className="font-medium">{t("settings.plugins.scope.label")}</span>
        <Select value={scope.mode} onValueChange={onModeChange} disabled={!usable || setScope.isPending}>
          <SelectTrigger size="sm" aria-label={t("settings.plugins.scope.label")}>
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value={"all" satisfies Mode}>{t("settings.plugins.scope.all")}</SelectItem>
            <SelectItem value={"folders" satisfies Mode}>{t("settings.plugins.scope.folders")}</SelectItem>
          </SelectContent>
        </Select>
        {scope.mode === "folders" && ids.length > 0 && pick}
      </div>
      {scope.mode === "folders" && ids.length > 0 && selectedNames.length > 0 && (
        <p className="text-xs break-all text-muted-foreground">
          {ids.length === 1
            ? t("settings.plugins.scope.summaryOne", { names: selectedNames.join(", ") })
            : t("settings.plugins.scope.summary", { names: selectedNames.join(", "), count: ids.length })}
        </p>
      )}
      {scope.mode === "folders" && ids.length === 0 && (
        <div role="alert" className="flex flex-wrap items-center gap-2 text-xs text-destructive">
          <TriangleAlert aria-hidden="true" className="size-3.5 shrink-0" />
          <span className="break-keep">{t("settings.plugins.scope.emptyWarning")}</span>
          {pick}
        </div>
      )}
      {expanded && (
        <p role="status" className="flex items-start gap-2 text-xs break-keep text-muted-foreground">
          <Info aria-hidden="true" className="mt-0.5 size-3.5 shrink-0" />
          {scope.mode === "all" ? t("settings.plugins.scope.expandedHintAll") : t("settings.plugins.scope.expandedHint")}
        </p>
      )}
      {dialogOpen && <PluginScopeDialog folders={folders} initial={ids} saving={setScope.isPending} onSave={onDialogSave} onCancel={() => setDialogOpen(false)} />}
    </div>
  )
}
