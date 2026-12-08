import { ChevronDown, ChevronRight, Layers, MoreHorizontal, Merge, Undo2 } from "lucide-react"
import { useState } from "react"
import { useTranslation } from "react-i18next"
import { TmdbPoster } from "@/components/struct/TmdbPoster"
import { useStructNodeDrag } from "@/components/struct/useStructNodeDrag"
import { Button } from "@/components/ui/button"
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "@/components/ui/dropdown-menu"
import { useStructChildren } from "@/hooks/useStruct"
import { useTmdbNodeMetaPages } from "@/hooks/useTmdb"
import { formatNumber } from "@/lib/format"
import type { StructNodeInfo } from "@/lib/ipc-contract-plugin"
import type { TmdbNodeMeta } from "@/lib/ipc-contract-tmdb"
import { cn } from "@/lib/utils"
import { useSearchStore, useStructUiStore } from "@/stores"

interface Ref {
  pluginId: string
  providerId: string
  /** TMDB 보강 플러그인 id(`tmdbEnrichment(StructTreeInfo.enrichments)`) — 있으면 1단 노드에 포스터를 붙이고 이미지는 이 id 로 받는다. 노드 command 는 `pluginId`(노드 소유자) */
  tmdbPluginId?: string | null
}

/** 노드 ⋯ 메뉴 — 다른 노드에 합치기, 합쳐진 이름 보기·분리(합쳐진 노드일 때만). */
function NodeMenu({ struct, node }: { struct: Ref; node: StructNodeInfo }) {
  const { t } = useTranslation()
  const openMerge = useStructUiStore((s) => s.openMerge)
  const openMerges = useStructUiStore((s) => s.openMerges)
  const target = { ...struct, nodeId: node.nodeId, title: node.title, depth: node.depth }
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button size="icon-xs" variant="ghost" aria-label={t("struct.nodeMenu", { name: node.title })}>
          <MoreHorizontal aria-hidden="true" />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start">
        <DropdownMenuItem onSelect={() => openMerge(target)}>
          <Merge aria-hidden="true" />
          {t("struct.merge")}
        </DropdownMenuItem>
        {node.merged && (
          <DropdownMenuItem onSelect={() => openMerges(target)}>
            <Undo2 aria-hidden="true" />
            {t("struct.mergesView")}
          </DropdownMenuItem>
        )}
      </DropdownMenuContent>
    </DropdownMenu>
  )
}

/** 구성 트리의 노드 한 줄 — 자식은 펼칠 때만 조회한다(지연 로딩). 들여쓰기는 깊이별 동적 값이라 style 을 쓴다(`FolderTree` 와 같다). */
export function StructTreeNode({ struct, node, indent, groupId, meta }: { struct: Ref; node: StructNodeInfo; indent: number; groupId?: number; meta?: TmdbNodeMeta }) {
  const { t } = useTranslation()
  const [expanded, setExpanded] = useState(false)
  const view = useSearchStore((s) => s.view)
  const setView = useSearchStore((s) => s.setView)
  // 전역 트리와 그룹 안 트리는 같은 노드 id 라도 다른 보기다 — groupId 까지 같아야 강조한다
  const active =
    view.kind === "structNode" && view.pluginId === struct.pluginId && view.providerId === struct.providerId && view.node === node.nodeId && view.groupId === groupId
  const Chevron = expanded ? ChevronDown : ChevronRight
  // 끌어서 같은 깊이의 다른 노드에 놓으면 합치기(확인 Dialog) — 같은 그룹 트리 안에서만
  const drag = useStructNodeDrag({ pluginId: struct.pluginId, providerId: struct.providerId, nodeId: node.nodeId, depth: node.depth, title: node.title, groupId })
  return (
    <li>
      <div
        {...drag.dragProps}
        className={cn("flex items-center gap-1 rounded-md pr-1 text-sm hover:bg-muted", active && "bg-accent text-accent-foreground", drag.dragging && "opacity-50", drag.over && "ring-2 ring-ring")}
        style={{ paddingLeft: indent * 12 }}
      >
        {node.hasChildren ? (
          <button
            type="button"
            aria-label={t(expanded ? "struct.collapse" : "struct.expand", { name: node.title })}
            aria-expanded={expanded}
            onClick={() => setExpanded((v) => !v)}
            className="flex size-6 shrink-0 items-center justify-center rounded-sm"
          >
            <Chevron aria-hidden="true" className="size-4" />
          </button>
        ) : (
          <span className="size-6 shrink-0" />
        )}
        <button
          type="button"
          aria-current={active ? "true" : undefined}
          onClick={() => setView({ kind: "structNode", pluginId: struct.pluginId, providerId: struct.providerId, node: node.nodeId, ...(groupId !== undefined ? { groupId } : {}) })}
          title={meta?.title ? `${node.title} — ${meta.title}${meta.year === null ? "" : ` (${meta.year})`}` : node.title}
          className="flex min-w-0 flex-1 items-center gap-1.5 py-1 text-left"
        >
          {meta ? <TmdbPoster pluginId={struct.tmdbPluginId ?? struct.pluginId} meta={meta} size="tree" /> : <Layers aria-hidden="true" className="size-4 shrink-0 text-muted-foreground" />}
          <span className="truncate">{node.title}</span>
          <span className="ml-auto text-xs text-muted-foreground tabular-nums">{formatNumber(node.count)}</span>
        </button>
        <NodeMenu struct={struct} node={node} />
      </div>
      {expanded && <StructNodeList struct={struct} parentId={node.nodeId} indent={indent + 1} groupId={groupId} />}
    </li>
  )
}

/** 한 부모의 자식 노드 목록 — `parentId = null` 은 구성의 1단. 100개씩 이어 받는다. `groupId` 가 있으면 그 그룹 안 건수·노드. */
export function StructNodeList({ struct, parentId, indent, groupId }: { struct: Ref; parentId: number | null; indent: number; groupId?: number }) {
  const { t } = useTranslation()
  const q = useStructChildren(struct.pluginId, struct.providerId, parentId, true, groupId)
  // 1단 노드만 TMDB 메타를 받는다 — 받아 온 페이지(≤100개)마다 1회 배치
  const tmdb = (struct.tmdbPluginId ?? null) !== null && parentId === null
  const metas = useTmdbNodeMetaPages(struct.pluginId, struct.providerId, q.data?.pages.map((p) => p.items.map((n) => n.nodeId)) ?? [], tmdb)
  if (q.isPending) return <p className="px-3 py-1 text-xs text-muted-foreground">{t("common.loading")}</p>
  if (q.isError) {
    return (
      <p role="alert" className="px-3 py-1 text-xs text-destructive">
        {t("struct.loadError")}
      </p>
    )
  }
  const nodes = q.data.pages.flatMap((p) => p.items)
  return (
    <ul>
      {nodes.map((node) => (
        <StructTreeNode key={node.nodeId} struct={struct} node={node} indent={indent} groupId={groupId} meta={tmdb ? metas.get(node.nodeId) : undefined} />
      ))}
      {q.hasNextPage && (
        <li style={{ paddingLeft: indent * 12 + 24 }}>
          <Button size="xs" variant="ghost" disabled={q.isFetchingNextPage} onClick={() => void q.fetchNextPage()}>
            {t("struct.loadMore")}
          </Button>
        </li>
      )}
    </ul>
  )
}
