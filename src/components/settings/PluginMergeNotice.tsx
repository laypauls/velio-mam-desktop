import { Info, X } from "lucide-react"
import { useTranslation } from "react-i18next"
import { Button } from "@/components/ui/button"
import { useDismissMergeNotice } from "@/hooks/usePlugins"
import { errorKey } from "@/lib/errors"
import type { PluginInfo } from "@/lib/ipc-plugin"

/** 은퇴한 플러그인의 TMDB 연결을 이관받은 직후 1회 안내 — 닫을 때까지 보인다. 닫기 실패는 안내 안에 인라인으로 보인다 */
export function PluginMergeNotice({ plugin }: { plugin: PluginInfo }) {
  const { t } = useTranslation()
  const dismiss = useDismissMergeNotice()
  if (plugin.mergeNotice === null) return null
  return (
    <div role="note" className="flex flex-col gap-1 rounded-lg border border-border bg-muted p-3 text-xs">
      <div className="flex items-start justify-between gap-2">
        <p className="flex items-start gap-1 break-keep">
          <Info aria-hidden="true" className="mt-0.5 size-3.5 shrink-0" />
          {t("settings.plugins.merged.notice", { count: plugin.mergeNotice.links })}
        </p>
        <Button
          size="icon-xs"
          variant="ghost"
          disabled={dismiss.isPending}
          aria-label={t("settings.plugins.merged.dismiss")}
          onClick={() => dismiss.mutate(plugin.id)}
        >
          <X aria-hidden="true" />
        </Button>
      </div>
      {dismiss.isError && (
        <p role="alert" className="break-keep text-destructive">
          {t(errorKey(dismiss.error))}
        </p>
      )}
    </div>
  )
}
