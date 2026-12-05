import { ChevronRight, Info, Layers } from "lucide-react"
import { useTranslation } from "react-i18next"
import { Button } from "@/components/ui/button"
import { useStructNodePath, useStructTrees } from "@/hooks/useStruct"
import { formatNumber } from "@/lib/format"
import type { StructNodeSel } from "@/lib/ipc-contract-plugin"
import { useSearchStore } from "@/stores"

/** 구성 노드 보기 위쪽 경로 표시 — 구성 › 시리즈 › 시즌. 윗단 노드를 누르면 그 노드로 이동한다. 구성 노드 보기가 아니면 그리지 않는다. */
export function StructBreadcrumb() {
  const view = useSearchStore((s) => s.view)
  if (view.kind !== "structNode") return null
  return <Crumbs pluginId={view.pluginId} providerId={view.providerId} node={view.node} />
}

function Crumbs({ pluginId, providerId, node }: { pluginId: string; providerId: string; node: StructNodeSel }) {
  const { t } = useTranslation()
  const setView = useSearchStore((s) => s.setView)
  const trees = useStructTrees()
  const path = useStructNodePath(pluginId, providerId, typeof node === "number" ? node : null)
  const tree = trees.data?.find((x) => x.pluginId === pluginId && x.providerId === providerId)
  const entries = typeof node === "number" ? (path.data?.path ?? []) : []
  const count = typeof node === "number" ? path.data?.count : node === "review" ? tree?.review : tree?.unclassified
  const last = typeof node === "number" ? entries[entries.length - 1]?.title : t(`struct.${node}`)
  const excluded = node === "unclassified" ? (tree?.excludedBy ?? []) : []
  return (
    <>
      <nav aria-label={t("struct.breadcrumb")} className="flex items-center gap-1 border-b border-border px-4 py-2 text-sm">
        <Layers aria-hidden="true" className="size-4 shrink-0 text-muted-foreground" />
        <ol className="flex min-w-0 flex-wrap items-center gap-1">
          <li className="flex items-center gap-1 text-muted-foreground">{tree?.title ?? ""}</li>
          {entries.slice(0, -1).map((e) => (
            <li key={e.nodeId} className="flex items-center gap-1">
              <ChevronRight aria-hidden="true" className="size-3.5 text-muted-foreground" />
              <Button size="xs" variant="ghost" onClick={() => setView({ kind: "structNode", pluginId, providerId, node: e.nodeId })}>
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
