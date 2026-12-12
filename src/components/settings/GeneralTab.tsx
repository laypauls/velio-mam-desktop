import { useTranslation } from "react-i18next"
import { Separator } from "@/components/ui/separator"
import { Switch } from "@/components/ui/switch"
import { useUpdateSettings } from "@/hooks/useSettings"
import type { Settings } from "@/lib/ipc-contract"
import { LanguageSection } from "./LanguageSection"
import { SettingRow } from "./SettingRow"
import { SettingsSubsection } from "./SettingsSubsection"
import { ThemeSection } from "./ThemeSection"

/** 설정 > 일반: 화면 테마 / 표시 언어 / 창. (업데이트·앱 정보·라이선스는 "정보", 재스캔 간격은 "관리 폴더 > 스캔") */
export function GeneralTab({ settings }: { settings: Settings }) {
  const { t } = useTranslation()
  const update = useUpdateSettings()
  return (
    <div className="flex flex-col gap-4">
      <ThemeSection settings={settings} />
      <Separator />
      <LanguageSection settings={settings} />
      <Separator />
      <SettingsSubsection title={t("settings.sub.window")}>
        <SettingRow label={t("settings.general.closeToTray")} description={t("settings.general.closeToTrayHint")}>
          <Switch
            aria-label={t("settings.general.closeToTray")}
            checked={settings.closeToTray}
            onCheckedChange={(closeToTray) => update.mutate({ closeToTray })}
          />
        </SettingRow>
      </SettingsSubsection>
    </div>
  )
}
