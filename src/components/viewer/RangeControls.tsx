import { Brackets } from "lucide-react"
import { useTranslation } from "react-i18next"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { rangeKeyLabel, type RangeKeyActionType } from "./playRangeKeys"
import type { RangeUi } from "./useRangeController"

/**
 * 구간 알약 — `[시작][끝] (개수) [ ]`. [시작][끝] 은 구간 시작/끝 키와 같은 동작이고 툴팁에 현재 프리셋의 키를 보인다.
 * 구간이 0개이면 개수 배지를 숨긴다. "구간만 재생" 토글은 ⚙ 메뉴로 옮겼고, 켜져 있을 때만 알약에 `[ ]` 아이콘이 나타나 상태를 알리며 누르면 끈다
 * (연속 재생 중에는 재생 바의 토글이 맡으므로 `canToggleRangesOnly` 가 꺼진다).
 */
export function RangeControls({ ui }: { ui: RangeUi }) {
  const { t } = useTranslation()
  const count = ui.ranges.length
  const mark = (action: RangeKeyActionType, label: string, run: () => void, pending: boolean) => {
    const key = rangeKeyLabel(ui.preset, action)
    return (
      <Button
        size="icon-sm"
        variant={pending ? "secondary" : "ghost"}
        className="font-mono text-xs"
        aria-label={label}
        aria-pressed={pending}
        title={key ? t("viewer.withKey", { label, key }) : label}
        onClick={run}
      >
        {key}
      </Button>
    )
  }
  return (
    <div role="group" aria-label={t("ranges.group")} className="flex items-center gap-1 rounded-full bg-muted/60 px-1 py-0.5">
      {mark("markIn", t("ranges.markIn"), ui.markIn, ui.pendingInMs !== null)}
      {mark("markOut", t("ranges.markOut"), ui.markOut, ui.pendingOutMs !== null)}
      {count > 0 && (
        <Badge variant="secondary" className="rounded-sm break-keep @max-md:sr-only">
          {t("ranges.count", { count })}
        </Badge>
      )}
      {count > 0 && ui.canToggleRangesOnly && ui.rangesOnly && (
        <Button size="icon-xs" variant="secondary" aria-pressed aria-label={t("ranges.only")} title={t("ranges.only")} onClick={ui.toggleRangesOnly}>
          <Brackets aria-hidden="true" />
        </Button>
      )}
    </div>
  )
}
