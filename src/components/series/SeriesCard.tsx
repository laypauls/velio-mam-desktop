import { Inbox, Layers, TriangleAlert, type LucideIcon } from "lucide-react"
import { memo, useState, type ReactNode } from "react"
import { useTranslation } from "react-i18next"
import { Skeleton } from "@/components/ui/skeleton"
import { TmdbPoster } from "@/components/struct/TmdbPoster"
import { useStructNodeDrag, type StructDragNode } from "@/components/struct/useStructNodeDrag"
import { tmdbEnrichment } from "@/lib/enrichment"
import { useApi } from "@/lib/api"
import { formatNumber } from "@/lib/format"
import type { StructSeriesItem } from "@/lib/ipc-contract-plugin"
import type { TmdbNodeMeta } from "@/lib/ipc-tmdb"
import { cn } from "@/lib/utils"

export type VirtualKind = "unclassified" | "review"

/** 카드 DOM id — 목록 상자의 `aria-activedescendant` */
export const seriesOptionId = (pos: number) => `series-card-${pos}`

/** 대표 회차 썸네일 — 받지 못하면(썸네일 없음·오프라인) 아이콘. 지연 로딩 */
function CoverThumb({ assetId }: { assetId: number }) {
  const api = useApi()
  const [failedId, setFailedId] = useState<number | null>(null)
  if (failedId === assetId) return <Layers aria-hidden="true" className="size-12 text-muted-foreground" />
  return (
    <img
      data-testid="series-cover"
      src={api.thumbUrl(assetId, 320)}
      alt=""
      loading="lazy"
      decoding="async"
      draggable={false}
      onError={() => setFailedId(assetId)}
      className="size-full object-cover"
    />
  )
}

interface FrameProps {
  pos: number
  active: boolean
  label: string
  onOpen: (pos: number) => void
  posterH: number
  children: ReactNode
  title: string
  sub: string
  dashed?: boolean
  badge?: string
  /** 끌고 놓을 수 있는 노드 — 가상 카드는 없다 */
  dragNode?: StructDragNode
}

/** 카드 공통 틀 — 2:3 이미지 칸 + 제목 + 보조 줄. 크기는 가상화가 계산한 값이라 동적 style 이 불가피하다 */
function Frame({ pos, active, label, onOpen, posterH, children, title, sub, dashed, badge, dragNode }: FrameProps) {
  const drag = useStructNodeDrag(dragNode ?? null)
  return (
    <div
      id={seriesOptionId(pos)}
      role="option"
      aria-selected={false}
      aria-label={label}
      data-active={active || undefined}
      onClick={() => onOpen(pos)}
      {...drag.dragProps}
      className={cn("group/card flex size-full cursor-pointer flex-col gap-1.5 outline-none", drag.dragging && "opacity-50")}
    >
      <div
        style={{ height: posterH }}
        className={cn(
          "relative flex shrink-0 items-center justify-center overflow-hidden rounded-lg bg-muted group-hover/card:ring-2 group-hover/card:ring-border group-data-[active]/card:ring-2 group-data-[active]/card:ring-ring",
          dashed && "border border-dashed border-muted-foreground/50 bg-muted/50",
          drag.over && "ring-2 ring-ring",
        )}
      >
        {children}
        {badge !== undefined && (
          <span aria-hidden="true" className="absolute top-1.5 right-1.5 rounded-sm bg-background/80 px-1.5 text-xs font-medium tabular-nums text-foreground">
            {badge}
          </span>
        )}
      </div>
      <div aria-hidden="true" className="min-w-0">
        <p className="truncate text-sm font-medium" title={title}>
          {title}
        </p>
        <p className="truncate text-xs text-muted-foreground">{sub}</p>
      </div>
    </div>
  )
}

interface SeriesCardProps {
  pos: number
  item: StructSeriesItem | undefined
  meta: TmdbNodeMeta | undefined
  active: boolean
  posterH: number
  /** 이 카드가 속한 그룹 — 같은 그룹 카드끼리만 합칠 수 있다 */
  groupId: number
  onOpen: (pos: number) => void
}

/**
 * 시리즈 카드 — TMDB 연결(linked + 포스터) 노드는 포스터, 그 밖은 대표 회차 썸네일, 둘 다 없으면 아이콘.
 * 아직 받지 못한 칸은 스켈레톤.
 */
export const SeriesCard = memo(function SeriesCard({ pos, item, meta, active, posterH, groupId, onOpen }: SeriesCardProps) {
  const { t } = useTranslation()
  if (!item) return <Skeleton data-placeholder="true" aria-hidden="true" className="w-full rounded-lg" style={{ height: posterH }} />
  const count = formatNumber(item.count)
  const showPoster = meta !== undefined && meta.state === "linked" && meta.posterImageId !== null
  return (
    <Frame
      pos={pos}
      active={active}
      posterH={posterH}
      onOpen={onOpen}
      label={t("series.cardLabel", { title: item.title, count })}
      title={item.title}
      sub={t("series.fileCount", { count })}
      badge={count}
      // 그리드 카드는 1단 노드(depth 1)
      dragNode={{ pluginId: item.pluginId, providerId: item.providerId, nodeId: item.nodeId, depth: 1, title: item.title, groupId }}
    >
      {showPoster ? (
        <TmdbPoster pluginId={tmdbEnrichment(item.enrichments) ?? item.pluginId} meta={meta} size="card" />
      ) : item.coverAssetId !== null ? (
        <CoverThumb assetId={item.coverAssetId} />
      ) : (
        <Layers aria-hidden="true" className="size-12 text-muted-foreground" />
      )}
    </Frame>
  )
})

const VIRTUAL_ICON: Record<VirtualKind, LucideIcon> = { unclassified: Inbox, review: TriangleAlert }

/** 가상 카드 — 그리드 맨 끝의 "분류되지 않음"·"확인 필요" (건수가 있을 때만 그려진다) */
export const VirtualSeriesCard = memo(function VirtualSeriesCard({
  pos,
  kind,
  count,
  active,
  posterH,
  onOpen,
}: {
  pos: number
  kind: VirtualKind
  count: number
  active: boolean
  posterH: number
  onOpen: (pos: number) => void
}) {
  const { t } = useTranslation()
  const Icon = VIRTUAL_ICON[kind]
  const n = formatNumber(count)
  const title = t(`struct.${kind}`)
  return (
    <Frame pos={pos} active={active} posterH={posterH} onOpen={onOpen} dashed label={t("series.cardLabel", { title, count: n })} title={title} sub={t("series.fileCount", { count: n })}>
      <span className="flex flex-col items-center gap-2 text-muted-foreground">
        <Icon aria-hidden="true" className="size-10" />
        <span aria-hidden="true" className="text-lg font-semibold tabular-nums">
          {n}
        </span>
      </span>
    </Frame>
  )
})
