import { useTranslation } from "react-i18next"
import { Switch } from "@/components/ui/switch"
import { useUpdateSettings } from "@/hooks/useSettings"
import type { Settings } from "@/lib/ipc-contract"
import { SettingRow } from "./SettingRow"
import { SettingsSubsection } from "./SettingsSubsection"

/**
 * 설정 > 플레이어 > 장면전환점: 표시 설정만 — 컨트롤 바 장면 추출 버튼, 탐색 바 장면전환점 표시. 단축키 안내는 "단축키" 소제목.
 * 새 동영상 자동 추출·검출 민감도·기존 동영상 일괄 추출은 "로컬 AI·검색 > 장면전환점 추출"(`SceneExtractSection`).
 */
export function SceneCutsSection({ settings }: { settings: Settings }) {
  const { t } = useTranslation()
  const update = useUpdateSettings()
  return (
    <SettingsSubsection title={t("settings.scene.title")}>
      <SettingRow label={t("settings.scene.extractButton")} description={t("settings.scene.extractButtonHint")}>
        <Switch aria-label={t("settings.scene.extractButton")} checked={settings.sceneExtractButton} onCheckedChange={(sceneExtractButton) => update.mutate({ sceneExtractButton })} />
      </SettingRow>
      <SettingRow label={t("settings.scene.visible")} description={t("settings.scene.visibleHint")}>
        <Switch aria-label={t("settings.scene.visible")} checked={settings.sceneCutsVisible} onCheckedChange={(sceneCutsVisible) => update.mutate({ sceneCutsVisible })} />
      </SettingRow>
    </SettingsSubsection>
  )
}
