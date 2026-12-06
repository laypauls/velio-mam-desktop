import { Film, Layers, Tv, TriangleAlert } from "lucide-react"
import { useState } from "react"
import { useTranslation } from "react-i18next"
import { pluginImageUrl } from "@/lib/media-urls"
import type { TmdbNodeMeta } from "@/lib/ipc-tmdb"
import { cn } from "@/lib/utils"

/** 포스터가 없을 때 쓰는 아이콘 — 종류를 모르면(연결 전) 구성 트리의 기본 아이콘 */
function FallbackIcon({ mediaType, className }: { mediaType: TmdbNodeMeta["mediaType"]; className?: string }) {
  const Icon = mediaType === "tv" ? Tv : mediaType === "movie" ? Film : Layers
  return <Icon aria-hidden="true" className={className} />
}

/** 이미지 URL — 형식이 잘못된 id 는 그리지 않는다(빌더가 예외) */
function safeUrl(pluginId: string, imageId: string | null): string | null {
  if (imageId === null) return null
  try {
    return pluginImageUrl(pluginId, imageId)
  } catch {
    return null
  }
}

/**
 * TMDB 포스터 — 트리 한 줄용 20×30(`size="tree"`)과 노드 헤더용(`size="header"`). 지연 로딩 `<img>`(장식이라 `alt=""`),
 * 없거나 불러오지 못하면 lucide `Tv`/`Film` 아이콘. `review` 상태면 ⚠ 배지(`aria-label` "TMDB 확인 필요").
 * 포스터는 연결 확정(linked) 노드만 받는다(호스트 규칙) — 그 밖은 항상 아이콘이다.
 */
export function TmdbPoster({ pluginId, meta, size }: { pluginId: string; meta: TmdbNodeMeta; size: "tree" | "header" | "card" }) {
  const { t } = useTranslation()
  const [failed, setFailed] = useState(false)
  const url = failed ? null : safeUrl(pluginId, meta.posterImageId)
  const tree = size === "tree"
  const sizeClass = { tree: "h-7.5 w-5", header: "h-[7.5rem] w-20 rounded-md", card: "size-full rounded-lg" }[size]
  return (
    <span className={cn("relative flex shrink-0 items-center justify-center overflow-visible rounded-sm bg-muted", sizeClass)}>
      {url !== null ? (
        <img
          data-testid="tmdb-poster"
          src={url}
          alt=""
          loading="lazy"
          decoding="async"
          draggable={false}
          onError={() => setFailed(true)}
          className="size-full rounded-[inherit] object-cover"
        />
      ) : (
        <FallbackIcon mediaType={meta.mediaType} className={cn("text-muted-foreground", tree ? "size-3.5" : size === "card" ? "size-12" : "size-8")} />
      )}
      {meta.state === "review" && (
        <span role="img" aria-label={t("tmdb.reviewBadge")} className="absolute -top-1 -right-1 flex rounded-full bg-background p-px text-foreground">
          <TriangleAlert aria-hidden="true" className="size-3" />
        </span>
      )}
    </span>
  )
}
