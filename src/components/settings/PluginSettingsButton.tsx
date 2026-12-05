import { Settings2 } from "lucide-react"
import { useTranslation } from "react-i18next"
import { Button } from "@/components/ui/button"
import { useOpenPluginSettings } from "@/hooks/usePluginSettings"
import type { PluginInfo, PluginSettingsStatus } from "@/lib/ipc-plugin"

/** 플러그인 카드의 [설정 열기] — 설정 파일을 선언한 플러그인에만 보인다. 실패는 `onError` 로 카드의 인라인 alert 에 올린다. */
export function PluginSettingsButton({
  plugin,
  status,
  onStart,
  onError,
}: {
  plugin: PluginInfo
  status: PluginSettingsStatus | undefined
  onStart: () => void
  onError: (e: unknown) => void
}) {
  const { t } = useTranslation()
  const open = useOpenPluginSettings(plugin.id)
  if (status?.declared !== true) return null
  return (
    <Button
      size="sm"
      variant="outline"
      disabled={open.isPending}
      onClick={() => {
        onStart()
        open.mutate(undefined, { onError })
      }}
    >
      <Settings2 aria-hidden="true" />
      {t("settings.plugins.settingsFile.open")}
    </Button>
  )
}
