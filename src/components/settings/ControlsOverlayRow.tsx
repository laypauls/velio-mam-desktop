import { useTranslation } from "react-i18next"
import { Switch } from "@/components/ui/switch"
import { useUpdateSettings } from "@/hooks/useSettings"
import { SettingRow } from "./SettingRow"

/** 설정 > 플레이어 > 재생: 컨트롤을 영상 위에 표시 — 플레이어 설정 메뉴의 같은 항목과 같은 값(`playerControlsOverlay`) */
export function ControlsOverlayRow({ value }: { value: boolean }) {
  const { t } = useTranslation()
  const update = useUpdateSettings()
  return (
    <SettingRow label={t("settings.player.controlsOverlay")} description={t("settings.player.controlsOverlayHint")}>
      <Switch aria-label={t("settings.player.controlsOverlay")} checked={value} onCheckedChange={(playerControlsOverlay) => update.mutate({ playerControlsOverlay })} />
    </SettingRow>
  )
}
