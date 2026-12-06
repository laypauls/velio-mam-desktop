import { Loader2, ShieldAlert } from "lucide-react"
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
import { tmdbErrorKey } from "@/lib/errors-tmdb"

interface Props {
  /** give = 켜기 전 동의, withdraw = 동의 철회 */
  mode: "give" | "withdraw"
  open: boolean
  pluginName: string
  pending: boolean
  error: unknown
  onConfirm: () => void
  onCancel: () => void
}

function GiveBody({ pluginName }: { pluginName: string }) {
  const { t } = useTranslation()
  return (
    <div className="flex flex-col gap-3 text-sm break-keep text-foreground">
      <p>{t("tmdb.consent.dialog.description", { name: pluginName })}</p>
      <dl className="grid grid-cols-[auto_1fr] gap-x-3 gap-y-1.5 rounded-lg border border-border p-3">
        <dt className="font-medium">{t("tmdb.consent.dialog.sendsHeading")}</dt>
        <dd>{t("tmdb.consent.dialog.sends")}</dd>
        <dt className="font-medium">{t("tmdb.consent.dialog.notSendsHeading")}</dt>
        <dd>{t("tmdb.consent.dialog.notSends")}</dd>
      </dl>
      <p className="flex items-start gap-1.5 text-xs text-muted-foreground">
        <ShieldAlert aria-hidden="true" className="mt-0.5 size-3.5 shrink-0" />
        {t("tmdb.consent.dialog.scopeNote")}
      </p>
    </div>
  )
}

/**
 * TMDB 전송 동의(켜기 전)·철회 확인 — 동의 전에는 TMDB 로 어떤 요청도 가지 않는다. 취소하면 아무것도 바뀌지 않는다.
 * 파괴적 원본 작업이 아니므로 비밀번호는 없다. 실패는 Dialog 안 인라인.
 */
export function TmdbConsentDialog({ mode, open, pluginName, pending, error, onConfirm, onCancel }: Props) {
  const { t } = useTranslation()
  const give = mode === "give"
  return (
    <AlertDialog open={open} onOpenChange={(o) => !o && !pending && onCancel()}>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>{t(give ? "tmdb.consent.dialog.title" : "tmdb.consent.withdrawDialog.title", { name: pluginName })}</AlertDialogTitle>
          <AlertDialogDescription asChild>
            <div>
              {give ? <GiveBody pluginName={pluginName} /> : <p className="text-sm break-keep text-foreground">{t("tmdb.consent.withdrawDialog.description")}</p>}
              {error !== null && (
                <p role="alert" className="mt-3 text-sm break-keep text-destructive">
                  {t(tmdbErrorKey(error))}
                </p>
              )}
            </div>
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel disabled={pending}>
            {t("common.cancel")}
          </AlertDialogCancel>
          <Button variant={give ? "default" : "destructive"} aria-busy={pending} disabled={pending} onClick={onConfirm}>
            {pending && <Loader2 aria-hidden="true" className="animate-spin" />}
            {t(give ? "tmdb.consent.dialog.confirm" : "tmdb.consent.withdrawDialog.confirm")}
          </Button>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  )
}
