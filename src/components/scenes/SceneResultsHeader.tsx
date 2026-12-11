import { useTranslation } from "react-i18next"
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group"
import { formatNumber } from "@/lib/format"
import type { MomentPage, MomentSort } from "@/lib/ipc-contract-moments"
import { useScenesStore } from "@/stores/scenes"

const SORTS: MomentSort[] = ["relevance", "fileName", "capturedAt"]

/** 결과 머리글 — 질의 · 장면·파일 수(상위 1,000 한도 안내) · 정렬(관련도·파일순·최근 촬영). */
export function SceneResultsHeader({ query, page }: { query: string; page: MomentPage }) {
  const { t } = useTranslation()
  const sort = useScenesStore((s) => s.sort)
  const setSort = useScenesStore((s) => s.setSort)
  return (
    <div className="flex shrink-0 flex-wrap items-center gap-x-3 gap-y-1 border-b border-border px-4 py-2">
      <h2 className="min-w-0 truncate text-sm font-semibold">{`‘${query}’`}</h2>
      <p className="text-xs break-keep text-muted-foreground">
        {t("scenes.results.summary", { count: formatNumber(page.total), files: formatNumber(page.totalFiles) })}
        {page.totalIsCapped && ` · ${t("scenes.results.capped")}`}
      </p>
      <ToggleGroup
        type="single"
        variant="outline"
        size="sm"
        value={sort}
        aria-label={t("scenes.sort.label")}
        // 선택된 항목을 다시 누르면 빈 값이 온다 — 무시
        onValueChange={(v) => v && setSort(v as MomentSort)}
        className="ml-auto"
      >
        {SORTS.map((s) => (
          <ToggleGroupItem key={s} value={s}>
            {t(`scenes.sort.${s}`)}
          </ToggleGroupItem>
        ))}
      </ToggleGroup>
    </div>
  )
}
