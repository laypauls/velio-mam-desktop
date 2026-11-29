import { useTranslation } from "react-i18next"
import { useScenesStore } from "@/stores/scenes"
import { selectPanelVisible, useViewStore } from "@/stores/view"
import { SceneResults } from "./SceneResults"
import { ScenePreview } from "./ScenePreview"
import { SceneStart } from "./SceneStart"
import { ScenesSidebar } from "./ScenesSidebar"
import { ScenesTopBar } from "./ScenesTopBar"

/**
 * 장면 검색 화면 — 레일의 "장면 검색" 버튼으로 전환한다(라이브러리와 분리된 화면).
 * 레이아웃: 상단 바(검색·필터) / 본문 행 = 사이드바(범위·폴더·최근·검색 가능 범위) · 결과(파일 묶음 가상 스크롤) · 미리보기(플레이어 + 자막 패널).
 * 라이브러리 화면은 언마운트하지 않고 가려 두므로(AppShell) 돌아가면 검색어·스크롤이 그대로다.
 */
export function ScenesPage() {
  const { t } = useTranslation()
  const query = useScenesStore((s) => s.query)
  const panelVisible = useViewStore(selectPanelVisible)
  return (
    <div className="flex min-h-0 flex-1 flex-col" data-testid="scenes-page">
      <ScenesTopBar />
      <div className="flex min-h-0 flex-1">
        {panelVisible && <ScenesSidebar />}
        <main aria-label={t("scenes.title")} className="relative flex min-w-0 flex-1 flex-col">
          {query === "" ? <SceneStart /> : <SceneResults query={query} />}
        </main>
        {query !== "" && <ScenePreview />}
      </div>
    </div>
  )
}
