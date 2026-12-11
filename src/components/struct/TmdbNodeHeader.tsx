import { ExternalLink, Info, Link2, Link2Off, Loader2, RotateCcw, TriangleAlert } from "lucide-react"
import { useState } from "react"
import { useTranslation } from "react-i18next"
import { Button } from "@/components/ui/button"
import { useStructNodePath, useStructTrees } from "@/hooks/useStruct"
import { useTmdbNodeDetail, useTmdbOpenPage, useTmdbResetLink, useTmdbSetLink } from "@/hooks/useTmdb"
import { tmdbErrorKey } from "@/lib/errors-tmdb"
import { tmdbEnrichment } from "@/lib/enrichment"
import type { TmdbNodeDetail } from "@/lib/ipc-tmdb"
import { useSearchStore } from "@/stores"
import { TmdbEpisodes } from "./TmdbEpisodes"
import { TmdbLinkDialog } from "./TmdbLinkDialog"
import { TmdbPoster } from "./TmdbPoster"

interface Ref {
  pluginId: string
  providerId: string
  nodeId: number
}

function Notice({ icon, children, role }: { icon: "info" | "warn"; children: string; role?: "status" | "alert" }) {
  const Icon = icon === "warn" ? TriangleAlert : Info
  return (
    <p role={role ?? "status"} className="flex items-start gap-1.5 text-xs break-keep text-muted-foreground">
      <Icon aria-hidden="true" className="mt-0.5 size-3.5 shrink-0" />
      {children}
    </p>
  )
}

function Summary({ d, configTitle }: { d: TmdbNodeDetail; configTitle: string | undefined }) {
  const { t } = useTranslation()
  const [open, setOpen] = useState(false)
  const facts = [d.year === null ? null : String(d.year), d.genres.join(", ") || null, d.rating === null ? null : `★ ${d.rating.toFixed(1)}`].filter((x) => x !== null)
  return (
    <div className="flex min-w-0 flex-1 flex-col gap-1">
      <p className="text-sm break-keep">
        <strong>{d.title}</strong>
        {facts.length > 0 && <span className="text-muted-foreground"> · {facts.join(" · ")}</span>}
        {configTitle !== undefined && configTitle !== d.title && <span className="text-xs text-muted-foreground"> {t("tmdb.header.configTitle", { title: configTitle })}</span>}
      </p>
      {d.overview && (
        <div className="flex flex-col items-start gap-0.5">
          <p className={open ? "text-xs break-keep" : "line-clamp-3 text-xs break-keep"}>{d.overview}</p>
          <Button size="xs" variant="ghost" aria-expanded={open} onClick={() => setOpen((v) => !v)}>
            {t(open ? "tmdb.header.collapse" : "tmdb.header.expand")}
          </Button>
        </div>
      )}
      {d.cast.length > 0 && <p className="text-xs break-keep text-muted-foreground">{t("tmdb.header.cast", { names: d.cast.join(", ") })}</p>}
    </div>
  )
}

/** 헤더 본문 — 연결 상태(none·unlinked·review·linked)별 표시와 동작. 오류는 인라인(`role="alert"`) */
/** `tmdbPluginId` = 보강 플러그인(포스터 이미지·검색의 주인), `struct.pluginId` = 노드 소유자(연결·상세 command) */
function HeaderBody({ struct, tmdbPluginId, detail, nodeTitle, count }: { struct: Ref; tmdbPluginId: string; detail: TmdbNodeDetail; nodeTitle: string; count: number }) {
  const { t } = useTranslation()
  const { pluginId, providerId, nodeId } = struct
  const [linkOpen, setLinkOpen] = useState(false)
  const setLink = useTmdbSetLink(pluginId, providerId)
  const reset = useTmdbResetLink(pluginId, providerId)
  const open = useTmdbOpenPage(pluginId, providerId)
  const d = detail
  const hasWork = d.state === "linked" || d.state === "review"
  const busy = setLink.isPending || reset.isPending
  const error = [setLink, reset, open].find((m) => m.isError)?.error ?? null
  const confirmCandidate = () => d.mediaType !== null && d.tmdbId !== null && setLink.mutate({ nodeId, target: { mediaType: d.mediaType, tmdbId: d.tmdbId } })
  return (
    <section aria-label={t("tmdb.header.section")} className="flex flex-col gap-2 border-b border-border px-4 py-3">
      <div className="flex gap-3">
        {hasWork && <TmdbPoster pluginId={tmdbPluginId} meta={d} size="header" />}
        <div className="flex min-w-0 flex-1 flex-col gap-2">
          {hasWork ? <Summary d={d} configTitle={nodeTitle} /> : <p className="text-sm break-keep">{t(d.state === "none" ? "tmdb.header.none" : "tmdb.header.unlinked")}</p>}
          {d.state === "review" && <Notice icon="warn">{t("tmdb.header.review")}</Notice>}
          {d.state === "none" && d.pending && <Notice icon="info">{t("tmdb.header.pending")}</Notice>}
          {hasWork && d.pending && <Notice icon="info">{t("tmdb.header.fetching")}</Notice>}
          {d.stale && <Notice icon="info">{t("tmdb.header.stale")}</Notice>}
          <div className="flex flex-wrap items-center gap-2">
            {hasWork && (
              <Button size="xs" variant="outline" disabled={open.isPending} onClick={() => open.mutate(nodeId)}>
                <ExternalLink aria-hidden="true" />
                {t("tmdb.header.openPage")}
              </Button>
            )}
            {d.state === "review" && (
              <Button size="xs" disabled={busy} onClick={confirmCandidate}>
                {setLink.isPending && <Loader2 aria-hidden="true" className="animate-spin" />}
                {t("tmdb.header.confirm")}
              </Button>
            )}
            <Button size="xs" variant="outline" disabled={busy} onClick={() => setLinkOpen(true)}>
              <Link2 aria-hidden="true" />
              {t("tmdb.header.change")}
            </Button>
            {d.state === "linked" && (
              <Button size="xs" variant="outline" disabled={busy} onClick={() => setLink.mutate({ nodeId, target: null })}>
                <Link2Off aria-hidden="true" />
                {t("tmdb.header.unlink")}
              </Button>
            )}
            {d.origin === "user" && (
              <Button size="xs" variant="outline" disabled={busy} onClick={() => reset.mutate(nodeId)}>
                <RotateCcw aria-hidden="true" />
                {t("tmdb.header.reset")}
              </Button>
            )}
          </div>
        </div>
      </div>
      {d.episodes !== null && d.episodes.length > 0 && <TmdbEpisodes season={d.season} episodes={d.episodes} />}
      {d.episodes === null && d.seasons.length > 1 && (
        <p className="text-xs break-keep text-muted-foreground">{d.seasons.map((s) => t("tmdb.header.seasonCount", { season: s.season, count: s.episodeCount })).join(" · ")}</p>
      )}
      {error !== null && (
        <p role="alert" className="text-xs break-keep text-destructive">
          {t(tmdbErrorKey(error))}
        </p>
      )}
      <TmdbLinkDialog
        open={linkOpen}
        onClose={() => setLinkOpen(false)}
        pluginId={pluginId}
        tmdbPluginId={tmdbPluginId}
        providerId={providerId}
        nodeId={nodeId}
        nodeTitle={nodeTitle}
        count={count}
      />
    </section>
  )
}

/** 상세 조회 + 로딩·오류 상태. 구성 노드 1·2단일 때만 마운트된다 */
function HeaderLoader({ struct, tmdbPluginId, nodeTitle, count }: { struct: Ref; tmdbPluginId: string; nodeTitle: string; count: number }) {
  const { t } = useTranslation()
  const detail = useTmdbNodeDetail(struct.pluginId, struct.providerId, struct.nodeId, true)
  if (detail.isPending) {
    return (
      <p role="status" className="border-b border-border px-4 py-2 text-xs text-muted-foreground">
        {t("common.loading")}
      </p>
    )
  }
  if (detail.isError) {
    return (
      <p role="alert" className="border-b border-border px-4 py-2 text-xs break-keep text-destructive">
        {t(tmdbErrorKey(detail.error))}
      </p>
    )
  }
  return <HeaderBody struct={struct} tmdbPluginId={tmdbPluginId} detail={detail.data} nodeTitle={nodeTitle} count={count} />
}

function WithPath({ struct, tmdbPluginId }: { struct: Ref; tmdbPluginId: string }) {
  const path = useStructNodePath(struct.pluginId, struct.providerId, struct.nodeId)
  // 깊이를 알 때만(1·2단) — TMDB 연결은 작품(1단)·시즌(2단) 노드에만 있다
  if (!path.data || path.data.path.length > 2) return null
  const last = path.data.path[path.data.path.length - 1]
  return <HeaderLoader struct={struct} tmdbPluginId={tmdbPluginId} nodeTitle={last?.title ?? ""} count={path.data.count} />
}

/**
 * 구성 노드 상세 헤더(갤러리 위) — 노드가 TMDB 보강이 붙은 트리(`enrichments` 에 tmdb)의 1·2단 노드일 때만 그린다.
 * 연결 상태별 표시·[TMDB 에서 보기]·[연결 변경…]·[연결 해제]·[자동으로 되돌리기](고정일 때만). 구성 노드 제목은 바꾸지 않는다.
 */
export function TmdbNodeHeader() {
  const view = useSearchStore((s) => s.view)
  const trees = useStructTrees()
  if (view.kind !== "structNode" || typeof view.node !== "number") return null
  const tree = trees.data?.find((x) => x.pluginId === view.pluginId && x.providerId === view.providerId)
  const tmdbPluginId = tmdbEnrichment(tree?.enrichments)
  if (tmdbPluginId === null) return null
  return <WithPath key={`${view.pluginId}/${view.providerId}/${view.node}`} struct={{ pluginId: view.pluginId, providerId: view.providerId, nodeId: view.node }} tmdbPluginId={tmdbPluginId} />
}
