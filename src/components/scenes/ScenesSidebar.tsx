import { Mic, ScanSearch } from "lucide-react"
import { useTranslation } from "react-i18next"
import { Badge } from "@/components/ui/badge"
import { Checkbox } from "@/components/ui/checkbox"
import { Label } from "@/components/ui/label"
import { RadioGroup, RadioGroupItem } from "@/components/ui/radio-group"
import { Button } from "@/components/ui/button"
import { Group } from "@/components/shell/SidebarParts"
import { useFolders } from "@/hooks/useLibrary"
import { useSceneRecent } from "@/hooks/useSceneRecent"
import type { MomentMedia } from "@/lib/ipc-contract-moments"
import { useScenesStore } from "@/stores/scenes"
import { SceneCoverageCard } from "./SceneCoverageCard"

/** 장면 사이드바 DOM id — 라이브러리 사이드바(`sidebar-panel`)와 둘 다 마운트되므로 id 를 따로 쓴다 */
export const SCENES_PANEL_ID = "scenes-sidebar-panel"
const MEDIA: MomentMedia[] = ["all", "video", "audio"]

function SectionTitle({ children }: { children: string }) {
  return <h3 className="mt-2 mb-1 px-2 text-xs font-semibold text-muted-foreground first:mt-0">{children}</h3>
}

/** 장면 검색 사이드바 — 검색 범위(유형)·관리 폴더·찾는 대상·최근 검색·검색 가능 범위. 라이브러리 사이드바 자리에 놓인다. */
export function ScenesSidebar() {
  const { t } = useTranslation()
  const media = useScenesStore((s) => s.media)
  const setMedia = useScenesStore((s) => s.setMedia)
  const excluded = useScenesStore((s) => s.excludedFolderIds)
  const toggleFolder = useScenesStore((s) => s.toggleFolder)
  const setQuery = useScenesStore((s) => s.setQuery)
  const folders = useFolders().data?.filter((f) => !f.hidden) ?? []
  const { recent, clear } = useSceneRecent()

  return (
    <nav id={SCENES_PANEL_ID} aria-label={t("scenes.title")} className="flex w-60 shrink-0 flex-col border-r border-border">
      <Group title={t("scenes.title")}>
        <SectionTitle>{t("scenes.scope.title")}</SectionTitle>
        <RadioGroup value={media} onValueChange={(v) => setMedia(v as MomentMedia)} aria-label={t("scenes.scope.title")} className="gap-1 px-2">
          {MEDIA.map((m) => (
            <div key={m} className="flex items-center gap-2">
              <RadioGroupItem id={`scene-media-${m}`} value={m} />
              <Label htmlFor={`scene-media-${m}`} className="font-normal">
                {t(`scenes.scope.${m}`)}
              </Label>
            </div>
          ))}
        </RadioGroup>

        <SectionTitle>{t("scenes.folders.title")}</SectionTitle>
        <ul aria-label={t("scenes.folders.title")} className="flex flex-col gap-1 px-2">
          {folders.length === 0 && <li className="text-xs break-keep text-muted-foreground">{t("scenes.folders.all")}</li>}
          {folders.map((f) => (
            <li key={f.folderId} className="flex items-center gap-2">
              <Checkbox id={`scene-folder-${f.folderId}`} checked={!excluded.includes(f.folderId)} onCheckedChange={() => toggleFolder(f.folderId)} />
              <Label htmlFor={`scene-folder-${f.folderId}`} className="min-w-0 flex-1 font-normal">
                <span className="truncate" title={f.path}>
                  {f.alias ?? f.path}
                </span>
                {f.availability === "offline" && <span className="shrink-0 text-xs text-muted-foreground">{t("scenes.folders.offline")}</span>}
              </Label>
            </li>
          ))}
        </ul>

        <SectionTitle>{t("scenes.source.title")}</SectionTitle>
        <div className="flex flex-col gap-1 px-2">
          <div className="flex items-center gap-2">
            <Checkbox id="scene-source-speech" checked disabled />
            <Label htmlFor="scene-source-speech" className="font-normal">
              <Mic aria-hidden="true" className="size-3.5 text-muted-foreground" />
              {t("scenes.source.speech")}
            </Label>
          </div>
          <div className="flex items-center gap-2">
            <Checkbox id="scene-source-visual" checked={false} disabled />
            <Label htmlFor="scene-source-visual" className="font-normal text-muted-foreground">
              <ScanSearch aria-hidden="true" className="size-3.5" />
              {t("scenes.source.visual")}
            </Label>
            <Badge variant="outline" className="rounded-sm">
              {t("common.roadmap")}
            </Badge>
          </div>
        </div>

        <div className="mt-2 flex items-center justify-between px-2">
          <h3 className="text-xs font-semibold text-muted-foreground">{t("scenes.recent.title")}</h3>
          {recent.length > 0 && (
            <Button size="xs" variant="ghost" onClick={clear}>
              {t("scenes.recent.clear")}
            </Button>
          )}
        </div>
        {recent.length === 0 ? (
          <p className="px-2 text-xs break-keep text-muted-foreground">{t("scenes.recent.empty")}</p>
        ) : (
          <ul aria-label={t("scenes.recent.title")} className="flex flex-col">
            {recent.map((q) => (
              <li key={q}>
                <button type="button" onClick={() => setQuery(q)} className="w-full truncate rounded-md px-2 py-1 text-left text-sm hover:bg-muted">
                  {q}
                </button>
              </li>
            ))}
          </ul>
        )}

        <div className="mt-3">
          <SceneCoverageCard />
        </div>
      </Group>
    </nav>
  )
}
