import { ChevronDown, ChevronUp, Search } from "lucide-react"
import { useTranslation } from "react-i18next"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"

interface Props {
  query: string
  onQueryChange: (q: string) => void
  /** 일치한 구간 수 */
  count: number
  /** 현재 일치(0-기준) — 없으면 -1 */
  current: number
  onStep: (delta: 1 | -1) => void
}

/** 자막 안에서 찾기 — 입력 · "n/m" · 이전/다음(순환). Enter = 다음, Shift+Enter = 이전. */
export function SubtitleFind({ query, onQueryChange, count, current, onStep }: Props) {
  const { t } = useTranslation()
  const searching = query.trim() !== ""
  return (
    <div className="flex items-center gap-1.5">
      <div className="relative min-w-0 flex-1">
        <Search aria-hidden="true" className="pointer-events-none absolute top-1/2 left-2 size-3.5 -translate-y-1/2 text-muted-foreground" />
        <Input
          type="search"
          aria-label={t("ai.subtitle.panel.find")}
          placeholder={t("ai.subtitle.panel.find")}
          value={query}
          onChange={(e) => onQueryChange(e.target.value)}
          onKeyDown={(e) => {
            if (e.key !== "Enter" || e.nativeEvent.isComposing) return
            e.preventDefault()
            onStep(e.shiftKey ? -1 : 1)
          }}
          className="h-7 pl-7 text-xs"
        />
      </div>
      <span role="status" className="min-w-10 text-center text-xs text-muted-foreground tabular-nums">
        {searching ? (count === 0 ? t("ai.subtitle.panel.noMatch") : t("ai.subtitle.panel.findCount", { current: current + 1, count })) : ""}
      </span>
      <Button size="icon-xs" variant="ghost" aria-label={t("ai.subtitle.panel.prev")} disabled={count === 0} onClick={() => onStep(-1)}>
        <ChevronUp aria-hidden="true" />
      </Button>
      <Button size="icon-xs" variant="ghost" aria-label={t("ai.subtitle.panel.next")} disabled={count === 0} onClick={() => onStep(1)}>
        <ChevronDown aria-hidden="true" />
      </Button>
    </div>
  )
}
