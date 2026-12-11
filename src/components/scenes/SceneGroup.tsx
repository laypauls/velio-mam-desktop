import { FileAudio } from "lucide-react"
import { useTranslation } from "react-i18next"
import { AssetThumb } from "@/components/gallery/AssetThumb"
import { AvailabilityBadge } from "@/components/gallery/AvailabilityBadge"
import { useDisplayName } from "@/hooks/useDisplayName"
import { formatDuration } from "@/lib/format"
import type { AssetSummary } from "@/lib/ipc-contract"
import type { MomentHit } from "@/lib/ipc-contract-moments"
import { heatPositions } from "./sceneRows"

/** 파일 묶음 머리글 — 썸네일(지연 로딩) · 파일명 · 길이 · 장면 수 · 파일 전체에서 일치 위치 막대. 오프라인·파일 없음은 배지로 구분한다. */
export function SceneGroup({ asset, hits }: { asset: AssetSummary; hits: readonly MomentHit[] }) {
  const { t } = useTranslation()
  const { nameOf } = useDisplayName()
  const positions = heatPositions(hits, asset.durationMs)
  const audio = asset.mediaType === "audio"
  return (
    <div className="flex h-full items-center gap-3 border-b border-border bg-muted/30 px-3">
      <div className="size-10 shrink-0 overflow-hidden rounded-md">
        {audio ? (
          <div className="flex size-full items-center justify-center bg-muted text-media-audio">
            <FileAudio role="img" aria-label={t("scenes.row.audio")} className="size-5" />
          </div>
        ) : (
          <AssetThumb asset={asset} size={320} />
        )}
      </div>
      <div className="min-w-0 flex-1">
        <div className="flex items-center gap-2">
          <span className="truncate text-sm font-medium" title={asset.fileName}>
            {nameOf(asset)}
          </span>
          <AvailabilityBadge availability={asset.availability} />
        </div>
        <p className="truncate text-xs text-muted-foreground">{t("scenes.group.meta", { duration: formatDuration(asset.durationMs), count: hits.length })}</p>
      </div>
      {positions.length > 0 && (
        <div role="img" aria-label={t("scenes.group.positions", { count: positions.length })} data-testid="scene-heat" className="relative h-2 w-28 shrink-0 rounded-full bg-muted">
          {positions.map((p, i) => (
            <i key={i} data-heat-mark="true" className="absolute top-0 h-full w-1 rounded-full bg-primary" style={{ left: `${p}%` }} />
          ))}
        </div>
      )}
    </div>
  )
}
