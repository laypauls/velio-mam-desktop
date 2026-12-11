import { Loader2 } from "lucide-react"
import { useTranslation } from "react-i18next"
import {
  AlertDialog,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog"
import { Button } from "@/components/ui/button"
import { useReinstallBundled } from "@/hooks/usePlugins"
import { errorKey } from "@/lib/errors"
import type { PluginInfo } from "@/lib/ipc-plugin"

/** "기본 제공본으로 되돌리기" 확인 — 사용자가 설치한 수정본을 동봉본으로 바꾼다(비활성으로 시작, 데이터·사용자 수정은 유지). 실패는 Dialog 안 인라인. */
export function PluginRevertDialog({ plugin, onClose }: { plugin: PluginInfo | null; onClose: () => void }) {
  const { t } = useTranslation()
  const reinstall = useReinstallBundled()
  const close = () => {
    reinstall.reset()
    onClose()
  }
  return (
    <AlertDialog open={plugin !== null} onOpenChange={(o) => !o && !reinstall.isPending && close()}>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>{t("settings.plugins.revert.title", { name: plugin?.displayName ?? "" })}</AlertDialogTitle>
          <AlertDialogDescription className="break-keep">{t("settings.plugins.revert.description")}</AlertDialogDescription>
        </AlertDialogHeader>
        {reinstall.isError && (
          <p role="alert" className="text-sm break-keep text-destructive">
            {t(errorKey(reinstall.error))}
          </p>
        )}
        <AlertDialogFooter>
          <AlertDialogCancel disabled={reinstall.isPending}>{t("common.cancel")}</AlertDialogCancel>
          <Button aria-busy={reinstall.isPending} disabled={reinstall.isPending || plugin === null} onClick={() => plugin && reinstall.mutate(plugin.id, { onSuccess: close })}>
            {reinstall.isPending && <Loader2 aria-hidden="true" className="animate-spin" />}
            {t("settings.plugins.revert.confirm")}
          </Button>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  )
}
