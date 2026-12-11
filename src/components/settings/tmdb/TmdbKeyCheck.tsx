import { CircleCheck, CircleX, KeyRound, Loader2 } from "lucide-react"
import { useTranslation } from "react-i18next"
import { Button } from "@/components/ui/button"
import { useTmdbCheckKey } from "@/hooks/useTmdb"
import { tmdbErrorKey } from "@/lib/errors-tmdb"

/**
 * "키 확인" 버튼 + 인라인 결과 — 정상은 `role="status"`, 그 밖은 `role="alert"`. 동의 전에는 누를 수 없다(TMDB 로 요청이 나가므로, Q14).
 * 키 값은 이 화면에 오지 않는다 — 결과 종류만 받는다.
 */
export function TmdbKeyCheck({ pluginId, consentGiven }: { pluginId: string; consentGiven: boolean }) {
  const { t } = useTranslation()
  const check = useTmdbCheckKey(pluginId)
  const result = check.data?.result
  return (
    <div className="flex flex-wrap items-center gap-2">
      <Button size="xs" variant="outline" aria-busy={check.isPending} disabled={!consentGiven || check.isPending} onClick={() => check.mutate()}>
        {check.isPending ? <Loader2 aria-hidden="true" className="animate-spin" /> : <KeyRound aria-hidden="true" />}
        {t("tmdb.keyCheck.button")}
      </Button>
      {!consentGiven && <span className="text-xs break-keep text-muted-foreground">{t("tmdb.keyCheck.needsConsent")}</span>}
      {result === "ok" && (
        <p role="status" className="flex items-center gap-1 text-xs text-foreground">
          <CircleCheck aria-hidden="true" className="size-3.5 shrink-0" />
          {t("tmdb.keyCheck.ok")}
        </p>
      )}
      {result !== undefined && result !== "ok" && (
        <p role="alert" className="flex items-center gap-1 text-xs break-keep text-destructive">
          <CircleX aria-hidden="true" className="size-3.5 shrink-0" />
          {t(`tmdb.keyCheck.${result}`)}
        </p>
      )}
      {check.isError && (
        <p role="alert" className="text-xs break-keep text-destructive">
          {t(tmdbErrorKey(check.error))}
        </p>
      )}
    </div>
  )
}
