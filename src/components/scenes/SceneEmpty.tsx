import { ScanSearch } from "lucide-react"
import { useTranslation } from "react-i18next"
import { EmptyState } from "@/components/gallery/EmptyState"
import { Button } from "@/components/ui/button"
import { useMomentCoverage } from "@/hooks/useMoments"
import { formatNumber } from "@/lib/format"
import { useSearchStore } from "@/stores"
import { useScenesStore } from "@/stores/scenes"
import { useViewStore } from "@/stores/view"
import { SubtitleBatchButton } from "./SceneCoverageCard"

/** 결과 0건 — 아이콘 + 제목 + 이유(검색 가능 범위) + 액션(자막 없는 항목 생성 · 라이브러리에서 파일 검색). */
export function SceneEmpty({ query }: { query: string }) {
  const { t } = useTranslation()
  const coverage = useMomentCoverage().data
  const setScreen = useViewStore((s) => s.setScreen)
  const setLibraryQuery = useSearchStore((s) => s.setQuery)
  const missing = coverage ? Math.max(0, coverage.total - coverage.subtitled) : 0
  const searchLibrary = () => {
    setLibraryQuery(useScenesStore.getState().query)
    setScreen("library")
  }
  return (
    <EmptyState
      icon={ScanSearch}
      title={t("scenes.empty.title")}
      description={coverage ? t("scenes.empty.coverage", { query, subtitled: formatNumber(coverage.subtitled), missing: formatNumber(missing) }) : t("scenes.empty.title")}
      action={
        <div className="flex flex-wrap justify-center gap-2">
          {missing > 0 && <SubtitleBatchButton variant="default" />}
          <Button size="sm" variant="outline" onClick={searchLibrary}>
            {t("scenes.empty.searchLibrary")}
          </Button>
        </div>
      }
    />
  )
}
