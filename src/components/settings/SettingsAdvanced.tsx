import { ChevronRight } from "lucide-react"
import type { ReactNode } from "react"
import { useTranslation } from "react-i18next"
import { Badge } from "@/components/ui/badge"
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible"

/**
 * 섹션의 「고급 설정 (n)」 접기 줄 — 기본 접힘(저장하지 않음). 접힌 줄에는 안에 든 항목 이름을 미리 보여 주고,
 * 기본값에서 바꾼 값이 있으면(`changed`) 「변경됨」 배지를 보인다. 항목 이름이 없으면(`names` 비어 있음) 아무것도 그리지 않는다.
 */
export function SettingsAdvanced({ names, changed = false, children }: { names: string[]; changed?: boolean; children: ReactNode }) {
  const { t } = useTranslation()
  if (names.length === 0) return null
  return (
    <Collapsible className="flex flex-col border-t border-border pt-2">
      <CollapsibleTrigger className="group flex w-full items-center gap-2 rounded-md px-1 py-1.5 text-left text-sm text-muted-foreground outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring/50">
        <ChevronRight aria-hidden="true" className="size-4 shrink-0 transition-transform group-data-[state=open]:rotate-90" />
        <span className="shrink-0 font-medium">{t("settings.advanced.title", { count: names.length })}</span>
        {/* 접혔을 때만 — 안에 든 항목 이름이 유일한 단서다 */}
        <span aria-hidden="true" className="min-w-0 flex-1 truncate text-xs group-data-[state=open]:invisible">
          {names.join(" · ")}
        </span>
        {changed && (
          <Badge variant="outline" className="shrink-0 rounded-sm">
            {t("settings.advanced.changed")}
          </Badge>
        )}
      </CollapsibleTrigger>
      <CollapsibleContent className="flex flex-col gap-4 pt-3">{children}</CollapsibleContent>
    </Collapsible>
  )
}
