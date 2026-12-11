import { Info } from "lucide-react"
import { useTranslation } from "react-i18next"

/** `meta.tmdb` 는 권한 Dialog 로 허용하지 않는다 — 카드의 TMDB 동의로만 허용되고, 켜기를 막지 않는다는 안내 */
export function TmdbConsentPermissionNote() {
  const { t } = useTranslation()
  return (
    <p className="flex items-start gap-1.5 text-xs break-keep text-muted-foreground">
      <Info aria-hidden="true" className="mt-0.5 size-3.5 shrink-0" />
      {t("settings.plugins.consent.tmdbByConsent")}
    </p>
  )
}
