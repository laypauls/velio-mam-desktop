import { useTranslation } from "react-i18next"
import { Separator } from "@/components/ui/separator"
import { useAppPaths } from "@/hooks/useSettings"
import { BrandMark } from "./BrandMark"
import { LicensesTab } from "./LicensesTab"
import { SettingsSubsection } from "./SettingsSubsection"
import { TmdbAttribution } from "./tmdb/TmdbAttribution"
import { UpdateSection } from "./UpdateSection"

function PathRow({ label, value }: { label: string; value: string }) {
  return (
    <div className="flex flex-col gap-0.5">
      <dt className="text-xs text-muted-foreground">{label}</dt>
      <dd className="text-sm break-all">{value}</dd>
    </div>
  )
}

/** 설정 > 정보: 업데이트 / 앱 정보(버전·데이터베이스·로그 폴더 — 관리 데이터 위치는 "데이터·백업") / 오픈소스 라이선스. */
export function AboutTab() {
  const { t } = useTranslation()
  const paths = useAppPaths()
  const rawVersion = import.meta.env.VITE_APP_VERSION as string | undefined
  const version = rawVersion ?? t("settings.general.devBuild")
  return (
    <div className="flex flex-col gap-4">
      <UpdateSection />
      <Separator />
      <SettingsSubsection title={t("settings.general.about")}>
        <BrandMark version={rawVersion ? `v${rawVersion}` : version} />
        <dl className="flex flex-col gap-2">
          <PathRow label={t("settings.general.version")} value={version} />
          {paths.data && (
            <>
              <PathRow label={t("settings.general.database")} value={paths.data.databasePath} />
              <PathRow label={t("settings.general.logs")} value={paths.data.logsDir} />
            </>
          )}
        </dl>
        <TmdbAttribution />
      </SettingsSubsection>
      <Separator />
      <SettingsSubsection title={t("settings.tab.licenses")}>
        <LicensesTab />
      </SettingsSubsection>
    </div>
  )
}
