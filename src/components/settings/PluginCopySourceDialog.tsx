import { FolderOpen, Loader2 } from "lucide-react"
import { useState } from "react"
import { useTranslation } from "react-i18next"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { useApi } from "@/lib/api"
import { errorKey, isCommandError } from "@/lib/errors"
import { pluginCopyBundledSource, type PluginInfo } from "@/lib/ipc-plugin"

/** `plugin_copy_bundled_source` 가 `invalid_input` 으로 돌려주는 메시지 상수(명세 §7.2) → 번역 키 */
const COPY_ERRORS: Record<string, string> = {
  "destination overlaps a managed folder": "settings.plugins.copy.error.overlapManaged",
  "destination overlaps the app data folder": "settings.plugins.copy.error.overlapAppData",
  "destination already exists": "settings.plugins.copy.error.exists",
  "destDir must be an existing absolute folder": "settings.plugins.copy.error.notFolder",
}

export function copyErrorKey(e: unknown): string {
  if (isCommandError(e) && e.code === "invalid_input" && e.message in COPY_ERRORS) return COPY_ERRORS[e.message]
  return errorKey(e)
}

/** 편집용 복사본 만들기 — 폴더를 고르면 그 아래에 동봉 소스가 복사된다. 거부(겹침·이미 있음)는 Dialog 안에 인라인으로 알린다. */
export function PluginCopySourceDialog({ plugin, onClose }: { plugin: PluginInfo | null; onClose: () => void }) {
  const { t } = useTranslation()
  const api = useApi()
  const [dir, setDir] = useState<string | null>(null)
  const [error, setError] = useState<unknown>(null)
  const [busy, setBusy] = useState(false)
  const close = () => {
    setDir(null)
    setError(null)
    onClose()
  }
  const pick = async () => {
    setError(null)
    try {
      const picked = await api.pickDirectory()
      if (picked !== null) setDir(picked)
    } catch (e) {
      setError(e)
    }
  }
  const copy = async () => {
    if (plugin === null || dir === null) return
    setBusy(true)
    setError(null)
    try {
      const r = await pluginCopyBundledSource(plugin.id, dir)
      toast.success(t("settings.plugins.copy.done", { path: r.path }))
      close()
    } catch (e) {
      setError(e)
    } finally {
      setBusy(false)
    }
  }
  return (
    <Dialog open={plugin !== null} onOpenChange={(o) => !o && !busy && close()}>
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>{t("settings.plugins.copy.title", { name: plugin?.displayName ?? "" })}</DialogTitle>
          <DialogDescription className="break-keep">{t("settings.plugins.copy.description")}</DialogDescription>
        </DialogHeader>
        <div className="flex flex-col gap-2">
          <Button variant="outline" className="self-start" disabled={busy} onClick={() => void pick()}>
            <FolderOpen aria-hidden="true" />
            {t("settings.plugins.copy.pick")}
          </Button>
          <p className="text-sm break-all text-muted-foreground">{dir ?? t("settings.plugins.copy.noFolder")}</p>
        </div>
        {error !== null && (
          <p role="alert" className="text-sm break-keep text-destructive">
            {t(copyErrorKey(error))}
          </p>
        )}
        <DialogFooter>
          <Button variant="outline" disabled={busy} onClick={close}>
            {t("common.cancel")}
          </Button>
          <Button aria-busy={busy} disabled={dir === null || busy} onClick={() => void copy()}>
            {busy && <Loader2 aria-hidden="true" className="animate-spin" />}
            {t("settings.plugins.copy.confirm")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
