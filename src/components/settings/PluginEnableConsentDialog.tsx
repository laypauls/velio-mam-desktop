import { Loader2, ShieldAlert } from "lucide-react"
import { useTranslation } from "react-i18next"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { errorKey } from "@/lib/errors"
import type { PluginInfo } from "@/lib/ipc-plugin"
import { dialogPermissions, useNotProvidedText, usePermissionLabel } from "./pluginPermissions"
import { TmdbConsentPermissionNote } from "./TmdbConsentPermissionNote"

interface Props {
  plugin: PluginInfo
  open: boolean
  pending: boolean
  error: unknown
  onConfirm: () => void
  onCancel: () => void
}

/** 기본 제공 플러그인을 켜기 전 권한 동의 — 선언한 권한을 모두 허용해야 켜진다(O3). 취소하면 꺼진 채로 남는다. */
export function PluginEnableConsentDialog({ plugin, open, pending, error, onConfirm, onCancel }: Props) {
  const { t } = useTranslation()
  const label = usePermissionLabel()
  const notProvided = useNotProvidedText(plugin.permissions)
  return (
    <Dialog open={open} onOpenChange={(o) => !o && !pending && onCancel()}>
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>{t("settings.plugins.enableConsent.title", { name: plugin.displayName })}</DialogTitle>
          <DialogDescription className="break-keep">{t("settings.plugins.enableConsent.description")}</DialogDescription>
        </DialogHeader>
        <section aria-label={t("settings.plugins.consent.requested")} className="flex flex-col gap-1 break-keep">
          <h3 className="text-sm font-medium">{t("settings.plugins.consent.requested")}</h3>
          <ul className="flex list-disc flex-col gap-0.5 pl-5 text-sm">
            {dialogPermissions(plugin.permissions).map((p) => (
              <li key={p}>{label(p)}</li>
            ))}
          </ul>
        </section>
        {plugin.permissions.includes("meta.tmdb") && <TmdbConsentPermissionNote />}
        <p className="flex items-start gap-1.5 text-xs break-keep text-muted-foreground">
          <ShieldAlert aria-hidden="true" className="mt-0.5 size-3.5 shrink-0" />
          {notProvided}
        </p>
        {error !== null && (
          <p role="alert" className="text-sm break-keep text-destructive">
            {t(errorKey(error))}
          </p>
        )}
        <DialogFooter>
          <Button variant="outline" disabled={pending} onClick={onCancel}>
            {t("common.cancel")}
          </Button>
          <Button aria-busy={pending} disabled={pending} onClick={onConfirm}>
            {pending && <Loader2 aria-hidden="true" className="animate-spin" />}
            {t("settings.plugins.enableConsent.confirm")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
