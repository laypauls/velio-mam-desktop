import { CircleHelp, Info, Inbox, Play } from "lucide-react"
import { useTranslation } from "react-i18next"
import { Button } from "@/components/ui/button"
import { useRunAllPlugin } from "@/hooks/usePlugins"
import { tmdbEnrichment } from "@/lib/enrichment"
import { formatNumber } from "@/lib/format"
import type { StructNodeSel, StructTreeInfo } from "@/lib/ipc-contract-plugin"
import { useSearchStore } from "@/stores"
import { NavItem } from "./SidebarParts"
import { StructNodeList } from "./StructTreeNode"

const VIRTUAL_ICON = { review: CircleHelp, unclassified: Inbox } as const

/** 가상 노드(확인 필요·분류되지 않음) — 자식이 없는 잎이라 펼치기 없이 갤러리만 연다. `groupId` 가 있으면 그 그룹 안 보기 */
function VirtualNode({ tree, node, count, groupId }: { tree: StructTreeInfo; node: Exclude<StructNodeSel, number>; count: number; groupId?: number }) {
  const { t } = useTranslation()
  const view = useSearchStore((s) => s.view)
  const setView = useSearchStore((s) => s.setView)
  const active =
    view.kind === "structNode" && view.pluginId === tree.pluginId && view.providerId === tree.providerId && view.node === node && view.groupId === groupId
  return (
    <NavItem
      icon={VIRTUAL_ICON[node]}
      label={t(`struct.${node}`)}
      count={count}
      active={active}
      onClick={() => setView({ kind: "structNode", pluginId: tree.pluginId, providerId: tree.providerId, node, ...(groupId !== undefined ? { groupId } : {}) })}
    />
  )
}

/** 분류 전(미처리) 안내 — 설치·범위 확대 직후에는 구성이 비어 있으니 범위 내 전체 실행으로 채운다 */
export function UnprocessedHint({ tree }: { tree: StructTreeInfo }) {
  const { t } = useTranslation()
  const runAll = useRunAllPlugin()
  return (
    <div className="flex flex-col items-start gap-1 px-2 py-1 text-xs text-muted-foreground">
      <p className="flex items-start gap-1.5 break-keep">
        <Info aria-hidden="true" className="mt-0.5 size-3.5 shrink-0" />
        {t("struct.unprocessed", { count: formatNumber(tree.unprocessed) })}
      </p>
      <Button size="xs" variant="outline" disabled={runAll.isPending} onClick={() => runAll.mutate({ pluginId: tree.pluginId, providerId: tree.providerId })}>
        <Play aria-hidden="true" />
        {t("struct.runAll")}
      </Button>
    </div>
  )
}

/** 한 구성의 본문 — 1단 노드 + 확인 필요·분류되지 않음 + 분류 전 안내. 전역 트리와 그룹 안 트리(`groupId`)가 같이 쓴다 */
export function StructTreeBody({ tree, groupId }: { tree: StructTreeInfo; groupId?: number }) {
  const struct = { pluginId: tree.pluginId, providerId: tree.providerId, tmdbPluginId: tmdbEnrichment(tree.enrichments) }
  return (
    <div className="flex flex-col">
      <StructNodeList struct={struct} parentId={null} indent={0} groupId={groupId} />
      <ul>
        {tree.review > 0 && <VirtualNode tree={tree} node="review" count={tree.review} groupId={groupId} />}
        {tree.unclassified > 0 && <VirtualNode tree={tree} node="unclassified" count={tree.unclassified} groupId={groupId} />}
      </ul>
      {tree.unprocessed > 0 && <UnprocessedHint tree={tree} />}
    </div>
  )
}
