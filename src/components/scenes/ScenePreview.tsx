import { FolderOpen, Maximize2, Play, Plus } from "lucide-react"
import { useTranslation } from "react-i18next"
import { DROPDOWN_MENU_PRIMITIVES, CollectionCheckItems } from "@/components/collections/CollectionCheckItems"
import { SubtitlePanel } from "@/components/subtitle/SubtitlePanel"
import { Button } from "@/components/ui/button"
import { DropdownMenu, DropdownMenuContent, DropdownMenuTrigger } from "@/components/ui/dropdown-menu"
import { ViewerBody, useViewerLifecycle } from "@/components/viewer/ContentViewer"
import { ViewerHeader } from "@/components/viewer/ViewerHeader"
import { useFullscreenIdle } from "@/components/viewer/useFullscreenIdle"
import { useWindowFullscreen } from "@/components/viewer/useWindowFullscreen"
import { useAssetDetail } from "@/hooks/useAssetDetail"
import { cn } from "@/lib/utils"
import { useSelectionStore } from "@/stores"
import { useScenesStore } from "@/stores/scenes"
import { useViewStore } from "@/stores/view"

/** 큰 보기(플레이어) 수명 — 마운트된 동안 Esc·닫기 단축키·창 전체화면 반영을 건다(라이브러리의 `ViewerPane` 과 같은 훅) */
function PlayerLifecycle() {
  useViewerLifecycle()
  useWindowFullscreen()
  return null
}

/**
 * 장면 검색의 미리보기 — 선택한 장면의 플레이어(`ViewerBody` 재사용, 전역 `previewId/seekMs/fullscreen` 공유) + 동작 버튼 + 자막 패널.
 * 장면을 고르면 `openPreview(id, start − 1s)` 로 열린다. 라이브러리의 플레이어는 이 화면에서 렌더하지 않으므로 플레이어가 둘이 되지 않는다.
 */
export function ScenePreview() {
  const { t } = useTranslation()
  const selected = useScenesStore((s) => s.selected)
  const previewId = useViewStore((s) => s.previewId)
  const fullscreen = useViewStore((s) => s.fullscreen)
  const closePreview = useViewStore((s) => s.closePreview)
  const idle = useFullscreenIdle(fullscreen)
  const assetId = selected?.assetId ?? null
  const { data } = useAssetDetail(assetId)
  const playing = assetId !== null && previewId === assetId

  const openInLibrary = () => {
    if (assetId === null || selected === null) return
    const start = Math.max(0, selected.startMs - 1000)
    useViewStore.getState().setScreen("library")
    useSelectionStore.getState().selectOnly(assetId)
    useViewStore.getState().openPreview(assetId, start)
  }

  if (assetId === null) {
    return (
      <aside aria-label={t("viewer.region")} className="flex w-112 shrink-0 flex-col items-center justify-center gap-2 border-l border-border p-6 text-center">
        <Play aria-hidden="true" className="size-8 text-muted-foreground" />
        <p className="text-sm break-keep text-muted-foreground">{t("scenes.preview.empty")}</p>
      </aside>
    )
  }
  return (
    <aside
      aria-label={t("viewer.region")}
      data-idle={fullscreen && idle ? "true" : undefined}
      className={cn("group/pane flex w-112 shrink-0 flex-col border-l border-border bg-background", fullscreen && "fixed inset-0 z-40 w-auto border-0 bg-viewer-stage", fullscreen && idle && "**:cursor-none!")}
    >
      {!fullscreen && <ViewerHeader asset={data} onClose={closePreview} />}
      {playing ? (
        <div className={cn("flex flex-col", fullscreen ? "min-h-0 flex-1" : "h-72 shrink-0")}>
          <PlayerLifecycle />
          <ViewerBody key={assetId} assetId={assetId} />
        </div>
      ) : (
        <p className="p-4 text-sm break-keep text-muted-foreground">{t("scenes.preview.empty")}</p>
      )}
      {!fullscreen && (
        <>
          <div className="flex flex-wrap gap-1.5 border-b border-border px-3 py-2">
            <Button size="xs" variant="outline" onClick={openInLibrary}>
              <FolderOpen aria-hidden="true" />
              {t("scenes.preview.openInLibrary")}
            </Button>
            <Button size="xs" variant="outline" disabled={!playing} onClick={() => useViewStore.getState().setFullscreen(true)}>
              <Maximize2 aria-hidden="true" />
              {t("scenes.preview.fullscreen")}
            </Button>
            <DropdownMenu>
              <DropdownMenuTrigger asChild>
                <Button size="xs" variant="outline">
                  <Plus aria-hidden="true" />
                  {t("scenes.preview.addToCollection")}
                </Button>
              </DropdownMenuTrigger>
              <DropdownMenuContent align="start">
                <CollectionCheckItems ids={[assetId]} primitives={DROPDOWN_MENU_PRIMITIVES} />
              </DropdownMenuContent>
            </DropdownMenu>
          </div>
          <div className="relative flex min-h-0 flex-1 flex-col p-3">
            <SubtitlePanel assetId={assetId} />
          </div>
        </>
      )}
    </aside>
  )
}
