import { ChevronRight, Info, Layers } from "lucide-react"
import { useTranslation } from "react-i18next"
import { Button } from "@/components/ui/button"
import { useLibraryGroup } from "@/hooks/useLibraryGroups"
import { useGroupStructTrees, useStructNodePath, useStructTrees } from "@/hooks/useStruct"
import { formatNumber } from "@/lib/format"
import type { StructNodeSel } from "@/lib/ipc-contract-plugin"
import { useSearchStore } from "@/stores"

/**
 * 구성 노드 보기 위쪽 경로 표시 — 구성 › 시리즈 › 시즌. 윗단 노드를 누르면 그 노드로 이동한다. 구성 노드 보기가 아니면 그리지 않는다.
 * 그룹 안 구성 노드(`groupId`)면 첫 칸이 그룹 이름 버튼이고(누르면 그룹 보기), 그룹 안 구성이 2개 이상일 때만 구성 제목 칸이 뒤따른다.
 */
export function StructBreadcrumb() {
  const view = useSearchStore((s) => s.view)
  if (view.kind !== "structNode") return null
  return <Crumbs pluginId={view.pluginId} providerId={view.providerId} node={view.node} groupId={view.groupId} />
}

function Crumbs({ pluginId, providerId, node, groupId }: { pluginId: string; providerId: string; node: StructNodeSel; groupId?: number }) {
  const { t } = useTranslation()
  const setView = useSearchStore((s) => s.setView)
  const globalTrees = useStructTrees()
  const groupTrees = useGroupStructTrees(groupId ?? null)
  const trees = groupId === undefined ? globalTrees : groupTrees
  const group = useLibraryGroup(groupId ?? null)
  const path = useStructNodePath(pluginId, providerId, typeof node === "number" ? node : null, groupId)
  const tree = trees.data?.find((x) => x.pluginId === pluginId && x.providerId === providerId)
  const entries = typeof node === "number" ? (path.data?.path ?? []) : []
  const count = typeof node === "number" ? path.data?.count : node === "review" ? tree?.review : tree?.unclassified
  const last = typeof node === "number" ? entries[entries.length - 1]?.title : t(`struct.${node}`)
  const excluded = node === "unclassified" ? (tree?.excludedBy ?? []) : []
  const goNode = (nodeId: number) => setView({ kind: "structNode", pluginId, providerId, node: nodeId, ...(groupId !== undefined ? { groupId } : {}) })
  // 그룹 안: 첫 칸 = 그룹 이름, 구성 제목은 그룹 안에 보이는 구성이 2개 이상일 때만
  const shownInGroup = (groupTrees.data ?? []).filter((x) => x.classified + x.review + x.unclassified + x.unprocessed > 0).length
  const showTreeTitle = groupId === undefined || shownInGroup >= 2
  return (
    <>
      <nav aria-label={groupId === undefined ? t("struct.breadcrumb") : t("libraryGroups.breadcrumb")} className="flex items-center gap-1 border-b border-border px-4 py-2 text-sm">
        <Layers aria-hidden="true" className="size-4 shrink-0 text-muted-foreground" />
        <ol className="flex min-w-0 flex-wrap items-center gap-1">
          {groupId !== undefined && (
            <li className="flex items-center gap-1">
              <Button size="xs" variant="ghost" onClick={() => setView({ kind: "group", groupId })}>
                {group?.name ?? ""}
              </Button>
            </li>
          )}
          {showTreeTitle && (
            <li className="flex items-center gap-1 text-muted-foreground">
              {groupId !== undefined && <ChevronRight aria-hidden="true" className="size-3.5" />}
              {tree?.title ?? ""}
            </li>
          )}
          {entries.slice(0, -1).map((e) => (
            <li key={e.nodeId} className="flex items-center gap-1">
              <ChevronRight aria-hidden="true" className="size-3.5 text-muted-foreground" />
              <Button size="xs" variant="ghost" onClick={() => goNode(e.nodeId)}>
                {e.title}
              </Button>
            </li>
          ))}
          {last !== undefined && (
            <li className="flex items-center gap-1">
              <ChevronRight aria-hidden="true" className="size-3.5 text-muted-foreground" />
              <span aria-current="page" className="font-medium">
                {last}
              </span>
            </li>
          )}
        </ol>
        {count !== undefined && <span className="ml-1 text-xs text-muted-foreground tabular-nums">{t("struct.count", { count: formatNumber(count) })}</span>}
      </nav>
      {excluded.length > 0 && (
        <p role="note" className="flex items-start gap-1.5 border-b border-border px-4 py-1.5 text-xs text-muted-foreground break-keep">
          <Info aria-hidden="true" className="mt-0.5 size-3.5 shrink-0" />
          {t("struct.excludedNote", { trees: excluded.map((x) => x.title).join(", ") })}
        </p>
      )}
    </>
  )
}
