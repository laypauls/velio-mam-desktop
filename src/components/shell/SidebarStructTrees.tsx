import { ChevronDown, ChevronRight, CircleHelp, Info, Inbox, Play } from "lucide-react"
import { useTranslation } from "react-i18next"
import { Button } from "@/components/ui/button"
import { useRunAllPlugin } from "@/hooks/usePlugins"
import { useStructTrees } from "@/hooks/useStruct"
import { formatNumber } from "@/lib/format"
import type { StructNodeSel, StructTreeInfo } from "@/lib/ipc-contract-plugin"
import { useSearchStore, useStructUiStore, structTreeKey } from "@/stores"
import { NavItem } from "./SidebarParts"
import { StructNodeList } from "./StructTreeNode"

const VIRTUAL_ICON = { review: CircleHelp, unclassified: Inbox } as const

/** 가상 노드(확인 필요·분류되지 않음) — 자식이 없는 잎이라 펼치기 없이 갤러리만 연다 */
function VirtualNode({ tree, node, count }: { tree: StructTreeInfo; node: Exclude<StructNodeSel, number>; count: number }) {
  const { t } = useTranslation()
  const view = useSearchStore((s) => s.view)
  const setView = useSearchStore((s) => s.setView)
  const active = view.kind === "structNode" && view.pluginId === tree.pluginId && view.providerId === tree.providerId && view.node === node
  return (
    <NavItem
      icon={VIRTUAL_ICON[node]}
      label={t(`struct.${node}`)}
      count={count}
      active={active}
      onClick={() => setView({ kind: "structNode", pluginId: tree.pluginId, providerId: tree.providerId, node })}
    />
  )
}

/** 분류 전(미처리) 안내 — 설치·범위 확대 직후에는 구성이 비어 있으니 범위 내 전체 실행으로 채운다 */
function UnprocessedHint({ tree }: { tree: StructTreeInfo }) {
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

function StructTreeSection({ tree }: { tree: StructTreeInfo }) {
  const key = structTreeKey(tree.pluginId, tree.providerId)
  const collapsed = useStructUiStore((s) => s.collapsed[key] === true)
  const toggle = useStructUiStore((s) => s.toggleTree)
  const Chevron = collapsed ? ChevronRight : ChevronDown
  const struct = { pluginId: tree.pluginId, providerId: tree.providerId }
  return (
    <section aria-label={tree.title} className="flex flex-col">
      <button
        type="button"
        aria-expanded={!collapsed}
        title={tree.pluginName}
        onClick={() => toggle(key)}
        className="flex items-center gap-1 rounded-md px-1 py-1.5 text-left text-sm font-medium hover:bg-muted"
      >
        <Chevron aria-hidden="true" className="size-4 shrink-0 text-muted-foreground" />
        <span className="min-w-0 truncate">{tree.title}</span>
      </button>
      {!collapsed && (
        <div className="flex flex-col">
          <StructNodeList struct={struct} parentId={null} indent={0} />
          <ul>
            {tree.review > 0 && <VirtualNode tree={tree} node="review" count={tree.review} />}
            {tree.unclassified > 0 && <VirtualNode tree={tree} node="unclassified" count={tree.unclassified} />}
          </ul>
          {tree.unprocessed > 0 && <UnprocessedHint tree={tree} />}
        </div>
      )}
    </section>
  )
}

/**
 * 라이브러리 패널 고정 5항목 아래의 구성 트리 — 구성(provider)마다 하나, 제목 순(V11).
 * 활성 구성이 하나도 없으면 구분선까지 그리지 않는다(기존 화면 그대로). 조회 실패도 숨긴다(트리가 없는 것과 같다).
 */
export function SidebarStructTrees() {
  const trees = useStructTrees()
  if (!trees.data || trees.data.length === 0) return null
  return (
    <>
      <hr role="separator" className="my-1 border-border" />
      <div className="flex flex-col gap-1">
        {trees.data.map((tree) => (
          <StructTreeSection key={structTreeKey(tree.pluginId, tree.providerId)} tree={tree} />
        ))}
      </div>
    </>
  )
}
