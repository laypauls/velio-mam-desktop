import type { ReactNode } from "react"
import { useTranslation } from "react-i18next"
import type { PluginInfo } from "@/lib/ipc-plugin"
import { PluginMergeNotice } from "./PluginMergeNotice"

/**
 * 구성(기본) 플러그인 카드 안에 묶인 확장 블록 — 확장 카드(`children`, 중첩 `PluginRow`)들을 "확장" 제목 아래에 보인다.
 * 이관 안내(`mergeNotice`)는 구성 플러그인에 붙어 있지만 TMDB 동의 버튼이 이 블록 안에 있어 여기서 보인다.
 */
export function PluginExtensions({ base, children }: { base: PluginInfo; children: ReactNode }) {
  const { t } = useTranslation()
  return (
    <section aria-label={t("settings.plugins.extensions.heading")} className="flex flex-col gap-2 border-t border-border pt-2">
      <h4 className="text-xs font-medium text-muted-foreground">{t("settings.plugins.extensions.heading")}</h4>
      <PluginMergeNotice plugin={base} />
      <ul className="flex flex-col gap-2">{children}</ul>
    </section>
  )
}
