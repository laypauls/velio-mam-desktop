import { useEffect, useRef } from "react"
import { DetailPanel } from "@/components/detail/DetailPanel"
import { ActionDialogs } from "@/components/actions/ActionDialogs"
import { Gallery } from "@/components/gallery/Gallery"
import { SettingsPage } from "@/components/settings/SettingsPage"
import { ScenesPage } from "@/components/scenes/ScenesPage"
import { ContentViewer } from "@/components/viewer/ContentViewer"
import { SeriesGallery } from "@/components/series/SeriesGallery"
import { seriesGroupIdOf, useProtectStore, useSearchStore, useViewStore } from "@/stores"
import { selectPanelVisible } from "@/stores/view"
import { useAnalysisEvents } from "@/hooks/useAnalysisEvents"
import { useFolderCountSync } from "@/hooks/useFolderCountSync"
import { useCardDisplayPersistence } from "@/hooks/useCardDisplayPersistence"
import { useLayoutPersistence } from "@/hooks/useLayoutPersistence"
import { usePlayerVolumePersistence } from "@/hooks/usePlayerVolumePersistence"
import { useHideShortcut } from "@/hooks/useHideShortcut"
import { useSceneShortcut } from "@/hooks/useSceneShortcut"
import { useViewerPlacement } from "@/hooks/useViewerPlacement"
import { usePluginContributionsSync } from "@/hooks/usePluginContributions"
import { useUserFieldFilterSync } from "@/hooks/useUserFieldFilterSync"
import { useFacesSync, usePersonFilterSync } from "@/hooks/useFaces"
import { useStructSync } from "@/hooks/useStruct"
import { useViewGuards } from "@/hooks/useViewGuards"
import { useLanguageSync } from "@/i18n/useLanguageSync"
import { useTrayLabelsSync } from "@/i18n/useTrayLabelsSync"
import { useThemeSync } from "@/theme/useThemeSync"
import { NavRail } from "./NavRail"
import { Sidebar } from "./Sidebar"
import { NewVolumeDialog } from "@/components/volumes/NewVolumeDialog"
import { StartupNoticeHost } from "./StartupNoticeHost"
import { StatusBar } from "./StatusBar"
import { TopBar } from "./TopBar"
import { usePanelAutoCollapse } from "./usePanelAutoCollapse"

/**
 * 레이아웃: [레일(창 세로 전체)] + 오른쪽 열 { 무대(TopBar / 본문 행 | 설정 화면) , 상태 표시줄 }.
 * 본문 행 = 섹션 패널 · (왼쪽 배치) 보기 영역 · 갤러리 · (오른쪽 배치) 보기 영역 · 상세 패널. TopBar 는 보기 영역과 무관하게 항상 같은 자리다.
 * 장면 검색 화면(`screen === "scenes"`)도 같은 자리를 덮는다(레일의 장면 검색 버튼). 설정이 최상위라 열면 장면 화면도 가려진다.
 * 설정 화면은 무대(레일 오른쪽의 TopBar~본문)만 덮는다 — 레일·상태 표시줄은 유지된다.
 * 라이브러리는 설정 중에도 언마운트하지 않는다 — 검색어·필터·선택·스크롤을 보존하려고 `invisible`(레이아웃·스크롤 유지)
 * + `inert`/`aria-hidden`(포커스·접근성 제외)으로만 가리고, 설정 화면이 위에 겹쳐진다.
 * (`display:none` 은 스크롤 위치를 잃고 폭 0 측정을 만든다.)
 */
export function AppShell() {
  const panelVisible = useViewStore(selectPanelVisible)
  const closePreview = useViewStore((s) => s.closePreview)
  const placement = useViewerPlacement()
  const settingsOpen = useProtectStore((s) => s.settingsOpen)
  const scenes = useViewStore((s) => s.screen === "scenes")
  const openSettings = useProtectStore((s) => s.openSettings)
  const rowRef = useRef<HTMLDivElement>(null)
  const seriesGroupId = useSearchStore((s) => seriesGroupIdOf(s.view))
  useAnalysisEvents()
  useFolderCountSync()
  useCardDisplayPersistence()
  useLayoutPersistence()
  usePlayerVolumePersistence()
  useThemeSync()
  useLanguageSync()
  useTrayLabelsSync()
  useHideShortcut()
  useSceneShortcut()
  useViewGuards()
  useUserFieldFilterSync()
  useFacesSync()
  usePersonFilterSync()
  usePluginContributionsSync()
  useStructSync()
  usePanelAutoCollapse(rowRef)
  // 콘텐츠 보기 영역이 열린 채 설정으로 가면 보기 영역을 닫는다
  useEffect(() => {
    if (settingsOpen) closePreview()
  }, [settingsOpen, closePreview])
  // 라이브러리 층은 설정·장면 검색 화면이 위에 있을 때 가린다(레이아웃·스크롤 유지, 포커스·접근성만 제외)
  const libraryHidden = settingsOpen || scenes
  return (
    <div className="flex h-screen bg-background text-foreground">
      <NavRail />
      <div className="flex min-w-0 flex-1 flex-col">
        <div className="relative flex min-h-0 flex-1 flex-col">
          <div
            inert={libraryHidden}
            aria-hidden={libraryHidden || undefined}
            className={libraryHidden ? "invisible flex min-h-0 flex-1 flex-col" : "flex min-h-0 flex-1 flex-col"}
          >
            <TopBar />
            <div ref={rowRef} className="flex min-h-0 flex-1">
              {panelVisible && <Sidebar />}
              {/* 보기 영역은 왼쪽·오른쪽 배치 모두 이 행 안(갤러리 형제)이라 TopBar 는 움직이지 않는다. 갤러리 최소 폭(288)은 보기 영역 폭 계산(viewerFit)이 보장한다 */}
              {placement === "left" && <ContentViewer />}
              <main className="flex min-w-0 flex-1">
                {/* 그룹 보기의 기본은 시리즈 카드 그리드, `모든 파일` 전환(mode: "files")이면 파일 갤러리. 그룹마다 새로 시작한다 */}
                {seriesGroupId !== null ? <SeriesGallery key={seriesGroupId} groupId={seriesGroupId} /> : <Gallery />}
              </main>
              {placement === "right" && <ContentViewer />}
              <DetailPanel />
            </div>
          </div>
          {/* 장면 검색 화면 — 라이브러리 위에 겹친다(라이브러리는 언마운트하지 않아 돌아가면 검색어·스크롤이 그대로). 설정이 열리면 같은 방식으로 가린다 */}
          {scenes && (
            <div inert={settingsOpen} aria-hidden={settingsOpen || undefined} className={settingsOpen ? "invisible absolute inset-0 flex flex-col bg-background" : "absolute inset-0 flex flex-col bg-background"}>
              <ScenesPage />
            </div>
          )}
          {settingsOpen && (
            <div className="absolute inset-0 flex flex-col bg-background">
              <SettingsPage />
            </div>
          )}
        </div>
        <StatusBar onShowErrors={() => openSettings("folders")} />
      </div>
      <ActionDialogs />
      <StartupNoticeHost />
      <NewVolumeDialog />
    </div>
  )
}
