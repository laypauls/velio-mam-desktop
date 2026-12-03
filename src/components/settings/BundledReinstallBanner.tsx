import { Info, Loader2, RotateCcw } from "lucide-react"
import { useTranslation } from "react-i18next"
import { Button } from "@/components/ui/button"
import { useBundledPlugins, useReinstallBundled } from "@/hooks/usePlugins"

/** 목록 아래 안내 — 사용자가 제거해 다시 설치하지 않는 기본 플러그인이 있을 때만 그린다. 설치되면(제거 기록이 지워지면) 사라진다. */
export function BundledReinstallBanner() {
  const { t } = useTranslation()
  const bundled = useBundledPlugins()
  const reinstall = useReinstallBundled()
  const removed = (bundled.data ?? []).filter((b) => b.removed && !b.installed)
  if (removed.length === 0) return null
  return (
    <section aria-label={t("settings.plugins.bundledBanner.label")} className="flex flex-col gap-2 rounded-xl border border-border bg-muted/40 p-4">
      <p className="flex items-start gap-1.5 text-sm break-keep">
        <Info aria-hidden="true" className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
        {t("settings.plugins.bundledBanner.message", { count: removed.length })}
      </p>
      <ul className="flex flex-wrap gap-2">
        {removed.map((b) => (
          <li key={b.id}>
            <Button size="sm" variant="outline" aria-busy={reinstall.isPending && reinstall.variables === b.id} disabled={reinstall.isPending} onClick={() => reinstall.mutate(b.id)}>
              {reinstall.isPending && reinstall.variables === b.id ? <Loader2 aria-hidden="true" className="animate-spin" /> : <RotateCcw aria-hidden="true" />}
              {t("settings.plugins.bundledBanner.reinstall", { name: b.displayName })}
            </Button>
          </li>
        ))}
      </ul>
    </section>
  )
}
