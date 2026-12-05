import { Boxes } from "lucide-react"
import { useTranslation } from "react-i18next"
import { useLibraryGroup } from "@/hooks/useLibraryGroups"
import { formatNumber } from "@/lib/format"
import { useSearchStore } from "@/stores"

/** 그룹 보기 위쪽 표시 — `▣ TV · 4,362개`. 그룹 보기가 아니면 그리지 않는다(그룹 안 구성 노드는 `StructBreadcrumb` 가 그린다). */
export function GroupBreadcrumb() {
  const view = useSearchStore((s) => s.view)
  if (view.kind !== "group") return null
  return <Crumb groupId={view.groupId} />
}

function Crumb({ groupId }: { groupId: number }) {
  const { t } = useTranslation()
  const group = useLibraryGroup(groupId)
  return (
    <nav aria-label={t("libraryGroups.breadcrumb")} className="flex items-center gap-1 border-b border-border px-4 py-2 text-sm">
      <Boxes aria-hidden="true" className="size-4 shrink-0 text-muted-foreground" />
      <span aria-current="page" className="min-w-0 truncate font-medium">
        {group?.name ?? ""}
      </span>
      {group !== undefined && <span className="ml-1 text-xs text-muted-foreground tabular-nums">· {t("struct.count", { count: formatNumber(group.assetCount) })}</span>}
    </nav>
  )
}
