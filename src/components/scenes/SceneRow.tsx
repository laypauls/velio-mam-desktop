import { FileAudio } from "lucide-react"
import { memo } from "react"
import { useTranslation } from "react-i18next"
import { AssetThumb } from "@/components/gallery/AssetThumb"
import { HighlightedText } from "@/components/common/HighlightedText"
import { Badge } from "@/components/ui/badge"
import { formatDuration } from "@/lib/format"
import type { AssetSummary } from "@/lib/ipc-contract"
import type { MomentHit } from "@/lib/ipc-contract-moments"
import { cn } from "@/lib/utils"
import { hitOptionId } from "./sceneRows"

interface Props {
  asset: AssetSummary
  hit: MomentHit
  selected: boolean
  onSelect: (hit: MomentHit) => void
}

/** 장면 한 줄 — 썸네일(+시작 시각) · 강조된 자막 문장 · 출처 배지 · 구간. 클릭하면 선택(미리보기 이동). 강조는 텍스트 노드 + `<mark>` 로만 그린다. */
export const SceneRow = memo(function SceneRow({ asset, hit, selected, onSelect }: Props) {
  const { t } = useTranslation()
  const audio = asset.mediaType === "audio"
  const label = `${formatDuration(hit.startMs)} ${hit.text ?? ""}`.trim()
  return (
    <div
      role="option"
      id={hitOptionId(hit.assetId, hit.startMs)}
      aria-selected={selected}
      aria-label={label}
      title={t("scenes.row.seek", { time: formatDuration(hit.startMs) })}
      data-asset-id={hit.assetId}
      data-start-ms={hit.startMs}
      onClick={() => onSelect(hit)}
      className={cn("flex h-full cursor-pointer items-center gap-3 border-b border-border py-2 pr-3 pl-6 text-sm select-none hover:bg-muted/50", selected && "bg-accent outline-2 -outline-offset-2 outline-ring")}
    >
      <div className="relative size-12 shrink-0 overflow-hidden rounded-md">
        {audio ? (
          <div className="flex size-full items-center justify-center bg-muted text-media-audio">
            <FileAudio role="img" aria-label={t("scenes.row.audio")} className="size-5" />
          </div>
        ) : (
          <AssetThumb asset={asset} size={320} />
        )}
        <span className="absolute inset-x-0 bottom-0 bg-background/80 text-center text-[10px] leading-4 tabular-nums">{formatDuration(hit.startMs)}</span>
      </div>
      <p className="line-clamp-2 min-w-0 flex-1 break-keep select-text">{hit.text !== null && <HighlightedText text={hit.text} highlights={hit.highlights} />}</p>
      <div className="flex shrink-0 flex-col items-end gap-1 text-xs text-muted-foreground tabular-nums">
        <Badge variant="secondary" className="rounded-sm px-1.5 break-keep">
          {t(`scenes.source.badge.${hit.source}`)}
        </Badge>
        <span>{`${formatDuration(hit.startMs)} – ${formatDuration(hit.endMs)}`}</span>
      </div>
    </div>
  )
})
